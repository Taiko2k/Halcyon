//! Icons that are read from files and rasterized on a thread of their own: a page full of them
//! takes a few hundred ms, which no frame can wait for. The renderer draws a plain tile (or the
//! icon in another size) until they are there. Finished icons stay in memory, so that they need
//! not be rasterized again after the atlas was full.

use super::{ImageSource, icons};
use std::collections::{HashMap, HashSet};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, channel};

/// Finished icons are forgotten beyond this; the ones on show are in the atlas anyway.
const MAX_BYTES: usize = 64 << 20;

type Key = (String, u32);

pub struct Raster {
    pub w: u32,
    pub h: u32,
    pub rgba: Vec<u8>,
    pub mono: bool,
}

pub enum State {
    Ready(Arc<Raster>),
    /// There is no such icon.
    Missing,
    Loading,
}

pub struct Loader {
    ask: Sender<Key>,
    done: Receiver<(Key, Option<Raster>)>,
    asked: HashSet<Key>,
    ready: HashMap<Key, Option<Arc<Raster>>>,
    bytes: usize,
    arrivals: u64,
}

/// The size to rasterize for `px` output px: one of few, so that a panel whose scale changes a
/// little keeps its icons. At most a quarter larger than asked for, except for tiny ones.
pub fn size_step(px: u32) -> u32 {
    let step = (px.next_power_of_two() / 8).max(4);
    px.div_ceil(step) * step
}

impl Loader {
    pub fn new(mut source: Box<dyn ImageSource + Send>) -> std::io::Result<Loader> {
        let (ask, asked) = channel::<Key>();
        let (tx, done) = channel();
        std::thread::Builder::new().name("icons".into()).spawn(move || {
            for key in asked {
                // A broken file must not end the thread: the rest would never come.
                let raster = catch_unwind(AssertUnwindSafe(|| {
                    let (w, h, rgba) = icons::rasterize(source.load(&key.0)?, key.1)?;
                    Some(Raster { mono: icons::is_monochrome(&rgba), w, h, rgba })
                }));
                if tx.send((key, raster.unwrap_or(None))).is_err() {
                    return;
                }
            }
        })?;
        Ok(Loader { ask, done, asked: HashSet::new(), ready: HashMap::new(), bytes: 0, arrivals: 0 })
    }

    /// Takes in what is finished. The number of icons so far.
    pub fn poll(&mut self) -> u64 {
        for (key, raster) in self.done.try_iter() {
            let bytes = raster.as_ref().map_or(0, |r| r.rgba.len());
            if self.bytes + bytes > MAX_BYTES {
                self.ready.clear();
                self.bytes = 0;
            }
            self.bytes += bytes;
            self.asked.remove(&key);
            self.ready.insert(key, raster.map(Arc::new));
            self.arrivals += 1;
        }
        self.arrivals
    }

    pub fn get(&mut self, id: &str, px: u32) -> State {
        let key = (id.to_string(), px);
        match self.ready.get(&key) {
            Some(Some(r)) => State::Ready(r.clone()),
            Some(None) => State::Missing,
            None => {
                if self.asked.insert(key.clone()) && self.ask.send(key).is_err() {
                    return State::Missing;
                }
                State::Loading
            }
        }
    }

    /// Looks again for the icons that were not there.
    pub fn forget_missing(&mut self) {
        self.ready.retain(|_, r| r.is_some());
    }

    pub fn forget(&mut self) {
        self.ready.clear();
        self.bytes = 0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::render::ImageData;
    use std::time::{Duration, Instant};

    struct Source;

    impl ImageSource for Source {
        fn load(&mut self, id: &str) -> Option<ImageData> {
            match id {
                "app:good" => Some(ImageData::Svg(icons::builtin("icon:close").unwrap().into_bytes())),
                "app:broken" => panic!("a broken file"),
                _ => None,
            }
        }
    }

    fn wait(l: &mut Loader, n: u64) {
        let start = Instant::now();
        while l.poll() < n {
            assert!(start.elapsed() < Duration::from_secs(10), "the icons never came");
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    #[test]
    fn icons_come_later_and_stay() {
        let mut l = Loader::new(Box::new(Source)).unwrap();
        for id in ["app:broken", "app:none", "app:good", "app:good"] {
            assert!(matches!(l.get(id, 48), State::Loading), "{id}");
        }
        wait(&mut l, 3);
        assert!(matches!(l.get("app:broken", 48), State::Missing));
        assert!(matches!(l.get("app:none", 48), State::Missing));
        let State::Ready(r) = l.get("app:good", 48) else { panic!("not there") };
        assert!((r.w, r.h, r.mono) == (48, 48, true));
        l.forget_missing();
        assert!(matches!(l.get("app:good", 48), State::Ready(_)));
        assert!(matches!(l.get("app:none", 48), State::Loading), "looked for again");
    }

    #[test]
    fn few_sizes() {
        for px in 1..=1024 {
            let step = size_step(px);
            assert!(step >= px && (step <= px + px / 4 || step - px < 4), "{px} -> {step}");
        }
        // The scales the app page really had.
        assert_eq!(size_step(81), size_step(91));
    }
}
