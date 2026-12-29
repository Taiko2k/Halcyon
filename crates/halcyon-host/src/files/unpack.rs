//! "Extract": an archive is unpacked among the temporary files, by the launcher if that runs
//! ([`halcyon_jobs::link::Launcher::unpack`]). A strip beside it shows how far that is, with a cross
//! that ends it. When all is there, the strip folds up into an object for the new folder; else it
//! says why not. The archive itself stays as it is.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::mpsc;

use glam::Vec3;

use halcyon_jobs::convert::program::{Stop, Trouble};
use halcyon_jobs::convert::work::RESERVE;
use halcyon_jobs::unpack::{LOCKED, Step};

use super::look::unpack::{FOLDED, Strip};
use super::look::Kind;
use super::object::{self, REACH, State};
use super::{Feel, Files, Stuff, make, preview};

/// The strip folds up in this time, s.
const FOLDS: f64 = 0.35;
/// Between it and what it came out of, m.
const GAP: f32 = 0.05;

/// What the strip shows.
pub struct Unpacking {
    /// Of the archive.
    pub name: String,
    step: Option<Step>,
    trouble: Option<String>,
    /// The new folder, and since when it is there, s.
    done: Option<(PathBuf, f64)>,
    fold: u8,
}

impl Unpacking {
    pub fn strip(&self) -> Strip {
        let share = if self.done.is_some() { Some(1.0) } else { self.step.and_then(|s| s.part) };
        Strip { percent: share.map(|p| (p * 100.0) as u8), trouble: self.trouble.as_ref().map(|t| t == LOCKED), fold: self.fold }
    }

    /// Below the name.
    pub fn line(&self) -> String {
        match (&self.trouble, self.step) {
            (Some(why), _) => why.clone(),
            (_, None) => "Opening".into(),
            (_, Some(Step { files: 0, of: None, .. })) => "Extracting".into(),
            (_, Some(Step { of: Some(1), .. })) => "1 file".into(),
            (_, Some(Step { files, of: Some(of), .. })) => format!("{files} of {of} files"),
            (_, Some(Step { files, .. })) => format!("{files} {}", if files == 1 { "file" } else { "files" }),
        }
    }
}

enum News {
    Step(Step),
    End(Result<PathBuf, Trouble>),
}

/// Those that go on, by the number of their object.
pub struct Work {
    tx: mpsc::Sender<(u32, News)>,
    rx: mpsc::Receiver<(u32, News)>,
    stops: HashMap<u32, Stop>,
}

impl Default for Work {
    fn default() -> Self {
        let (tx, rx) = mpsc::channel();
        Self { tx, rx, stops: HashMap::new() }
    }
}

impl Files {
    pub(super) fn extract(&mut self, id: u32) {
        let Some(o) = self.objects.get(&id) else { return };
        let [path] = &o.files[..] else { return };
        let path = path.clone();
        self.temp.used(&o.files);
        // Towards the middle of the body, as results do.
        let (from, half, hand) = (o.body.pos, o.body.half.x, o.body.holder());
        let right = Vec3::Y.cross((self.eye - from) * Vec3::new(1.0, 0.0, 1.0)).normalize_or(Vec3::X);
        let strip = Unpacking { name: make::shown(&path), step: None, trouble: None, done: None, fold: 0 };
        let new = self.bring(Stuff::Unpacking(Box::new(strip)), from, None);
        let body = &mut self.objects.get_mut(&new).unwrap().body;
        let to = from + if hand != Some(1) { right } else { -right } * (half + GAP + body.half.x).min(REACH * 0.6);
        (body.state, body.rot) = (State::Arriving { to }, object::facing(to, self.eye));
        log::info!("[files] object {new} is there: unpacks object {id}");

        let (stop, tx) = (Stop::default(), self.unpacks.tx.clone());
        self.unpacks.stops.insert(new, stop.clone());
        let (launcher, temp) = (self.launcher.clone(), self.temp.clone());
        let work = move || {
            let end = launcher.unpack(&path, &temp, RESERVE, &stop, &mut |s| drop(tx.send((new, News::Step(s)))));
            let _ = tx.send((new, News::End(end)));
        };
        if std::thread::Builder::new().name("unpack".into()).spawn(work).is_err() {
            let _ = self.unpacks.tx.send((new, News::End(Err(Trouble::say("It can't be started")))));
        }
    }

    fn unpacking(&mut self, id: u32) -> Option<&mut Unpacking> {
        match &mut self.objects.get_mut(&id).filter(|o| o.body.real())?.stuff {
            Stuff::Unpacking(u) => Some(u),
            _ => None,
        }
    }

    /// Once per frame.
    pub(super) fn run_unpacks(&mut self) {
        let now = self.now;
        // Whatever took the object away, nobody wants the rest.
        let objects = &self.objects;
        self.unpacks.stops.retain(|id, stop| {
            let there = objects.get(id).is_some_and(|o| o.body.real());
            if !there {
                stop.now();
            }
            there
        });
        let news: Vec<_> = self.unpacks.rx.try_iter().collect();
        for (id, news) in news {
            if let News::End(end) = &news {
                self.unpacks.stops.remove(&id);
                log::info!("[files] unpacking for object {id} {}", if end.is_ok() { "done" } else { "ended without a result" });
            }
            let Some(u) = self.unpacking(id) else {
                if let News::End(Ok(folder)) = news {
                    self.temp.discard(folder);
                }
                continue;
            };
            match news {
                News::Step(s) => u.step = Some(s),
                News::End(Ok(folder)) => {
                    u.done = Some((folder.clone(), now));
                    self.temp.used(&[folder]);
                }
                News::End(Err(Trouble::Said(why))) => u.trouble = Some(why),
                // Stopped in the launcher's window.
                News::End(Err(Trouble::Stopped)) => u.trouble = Some(make::STOPPED.into()),
            }
            self.reshape(id);
        }
        let folding: Vec<u32> = self.objects.iter().filter(|(_, o)| o.body.real() && matches!(&o.stuff, Stuff::Unpacking(u) if u.done.is_some())).map(|(id, _)| *id).collect();
        folding.into_iter().for_each(|id| self.fold(id));
    }

    /// A little further, and at the end it is the folder.
    fn fold(&mut self, id: u32) {
        let now = self.now;
        let o = self.objects.get_mut(&id).unwrap();
        let Stuff::Unpacking(u) = &mut o.stuff else { return };
        let Some((folder, since)) = &u.done else { return };
        let t = ((now - since) / FOLDS).clamp(0.0, 1.0);
        let fold = (t * t * (3.0 - 2.0 * t) * f64::from(FOLDED)) as u8;
        if t < 1.0 && fold == u.fold {
            return;
        }
        let folder = folder.clone();
        u.fold = fold;
        let before = o.body.half.y;
        if t >= 1.0 {
            o.stuff = Stuff::Files;
            o.files = vec![folder];
            // The disk may take a moment to say so.
            o.about = preview::at_first(&o.files, None);
            (o.about.kind, o.about.label) = (Kind::Folder, "Folder".into());
        }
        o.reshape();
        // It hangs from its upper edge.
        let down = o.body.rot * Vec3::NEG_Y * (o.body.half.y - before);
        match &mut o.body.state {
            State::Resting => o.body.pos += down,
            State::Arriving { to } => *to += down,
            _ => {}
        }
        if t >= 1.0 {
            self.look_up(id);
            self.feel.extend(self.objects[&id].body.holder().map(Feel::Click));
        }
    }
}

#[cfg(test)]
mod tests;
