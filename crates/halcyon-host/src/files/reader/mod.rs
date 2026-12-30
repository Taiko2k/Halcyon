//! PDF, EPUB and CBZ files in the large preview: page by page, as pictures. Each open one has a
//! thread of its own, so that a file that takes long, or never ends, holds up nothing else. Files are
//! only read, nothing in them is run or fetched, and what is in them is never logged.

mod book;
mod css;
mod markup;
mod pdf;
#[cfg(test)]
pub mod tests;

use std::collections::BTreeMap;
use std::io::Read;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::Path;
use std::sync::{Arc, Condvar, Mutex, mpsc};
use std::time::{Duration, Instant};

use halcyon_ui::render::Picture;

use super::preview::extension;
use crate::gfx::icons::Icons;

/// The longer side of a page, px.
const LONG: usize = 1536;
/// Larger files are not opened.
const MOST_BYTES: u64 = 1 << 30;
/// The number of pages is told this often while it is being found out.
const TELL: Duration = Duration::from_millis(150);

const DAMAGED: &str = "This file can't be read";
const LOCKED: &str = "This file is locked";

/// A file that this can show, by its name.
pub fn reads(file: &Path) -> bool {
    matches!(&extension(file)[..], "pdf" | "epub" | "cbz")
}

/// Upright RGBA8, opaque.
type Pixels = (usize, usize, Vec<u8>);

trait Document {
    /// How many pages are known, and whether that is all of them.
    fn pages(&self) -> (usize, bool);
    /// Looks for more of them, for a short time.
    fn more(&mut self) {}
    /// It is read from right to left.
    fn leftwards(&self) -> bool {
        false
    }
    /// Only for a page that is known.
    fn draw(&mut self, page: usize) -> Pixels;
}

enum News {
    Pages { known: usize, all: bool, leftwards: bool },
    Page(usize, Picture, (u32, u32)),
    Trouble(&'static str),
}

/// What the thread is to do: these pages, in this order. None: to end.
type Wanted = (Mutex<Option<Vec<usize>>>, Condvar);

struct Desk {
    wanted: Arc<Wanted>,
    tx: mpsc::Sender<News>,
}

impl Desk {
    /// Until nobody wants the file any more.
    fn serve(&self, doc: &mut dyn Document) {
        let mut told = None;
        let mut at = Instant::now();
        loop {
            let (known, all) = doc.pages();
            if told != Some((known, all)) && (told.is_none() || all || at.elapsed() >= TELL) {
                (told, at) = (Some((known, all)), Instant::now());
                if self.tx.send(News::Pages { known, all, leftwards: doc.leftwards() }).is_err() {
                    return;
                }
            }
            let next = {
                let mut wanted = self.wanted.0.lock().unwrap();
                loop {
                    let Some(list) = wanted.as_mut() else { return };
                    // One that is not known yet waits until it is.
                    if let Some(i) = list.iter().position(|n| *n < known) {
                        break Some(list.remove(i));
                    }
                    if !all {
                        break None;
                    }
                    list.clear();
                    wanted = self.wanted.1.wait(wanted).unwrap();
                }
            };
            let Some(n) = next else {
                doc.more();
                continue;
            };
            // A page that can't be drawn is an empty one, and the others can still be read.
            let (w, h, px) = catch_unwind(AssertUnwindSafe(|| doc.draw(n)))
                .ok()
                .filter(|(_, _, px)| !px.is_empty())
                .unwrap_or_else(|| (1086, LONG, vec![255; 1086 * LONG * 4]));
            if let Some(picture) = Picture::new(w, h, px)
                && self.tx.send(News::Page(n, picture, (w as u32, h as u32))).is_err()
            {
                return;
            }
        }
    }
}

fn open(file: &Path, desk: &Desk) -> Result<(), &'static str> {
    // A pipe that nobody writes to must not hold it up.
    let (mut from, about) = super::hex::source::open(file).map_err(|_| DAMAGED)?;
    if about.size > MOST_BYTES {
        return Err("This file is too large to show");
    }
    if extension(file) == "cbz" {
        desk.serve(&mut book::Comic::open(from)?);
        return Ok(());
    }
    if extension(file) == "epub" {
        let mut book = book::Book::open(from)?;
        desk.serve(&mut book);
        return Ok(());
    }
    let mut bytes = Vec::new();
    from.read_to_end(&mut bytes).map_err(|_| DAMAGED)?;
    pdf::with(bytes, |doc| desk.serve(doc))
}

type Shot = (String, (u32, u32));

/// One page, or two side by side.
type Spread = (usize, Option<usize>);

/// An open document, and the page that is shown.
pub struct Reader {
    wanted: Arc<Wanted>,
    rx: mpsc::Receiver<News>,
    pages: BTreeMap<usize, Shot>,
    asked: Vec<usize>,
    known: usize,
    all: bool,
    trouble: Option<&'static str>,
    /// It is read from right to left.
    leftwards: bool,
    /// Two pages at a time.
    two: bool,
    /// The page the user is on, and what is seen until that is there.
    at: usize,
    seen: Spread,
}

impl Reader {
    /// At this page, or the last one if there are fewer.
    pub fn open(file: &Path, at: usize, two: bool) -> Self {
        let wanted: Arc<Wanted> = Arc::new((Mutex::new(Some(Vec::new())), Condvar::new()));
        let (tx, rx) = mpsc::channel();
        let (desk, file) = (Desk { wanted: wanted.clone(), tx }, file.to_path_buf());
        // PDF files can be nested deeply.
        let _ = std::thread::Builder::new().name("file-reader".into()).stack_size(32 << 20).spawn(move || {
            let done = catch_unwind(AssertUnwindSafe(|| open(&file, &desk))).unwrap_or(Err(DAMAGED));
            if let Err(why) = done {
                let _ = desk.tx.send(News::Trouble(why));
            }
        });
        Self { wanted, rx, pages: BTreeMap::new(), asked: Vec::new(), known: 0, all: false, trouble: None, leftwards: false, two, at, seen: (at, None) }
    }

    /// What is seen together with this page. The first one is alone, as the cover is, and so is one
    /// that is wider than high: that is two pages already.
    fn spread(&self, n: usize) -> Spread {
        if !self.two || n == 0 {
            return (n, None);
        }
        let first = n - (n + 1) % 2;
        let wide = |n: usize| self.pages.get(&n).is_some_and(|p| p.1.0 > p.1.1);
        if wide(first) || wide(first + 1) {
            return (n, None);
        }
        (first, Some(first + 1).filter(|s| !self.all || *s < self.known))
    }

    /// Once per frame. True: something else is to be shown. `old`: for the images that are not
    /// needed any more.
    pub fn frame(&mut self, icons: &Icons, old: &mut Vec<String>) -> bool {
        let mut new = false;
        for news in self.rx.try_iter() {
            new = true;
            match news {
                News::Pages { known, all, leftwards } => (self.known, self.all, self.leftwards) = (known, all, leftwards),
                News::Page(n, picture, size) => {
                    old.extend(self.pages.insert(n, (icons.add_picture(picture), size)).map(|p| p.0));
                }
                News::Trouble(why) => self.trouble = Some(why),
            }
        }
        if self.all && self.at >= self.known {
            (self.at, new) = (self.known.saturating_sub(1), true);
        }
        let now = self.spread(self.at);
        let there = |n: usize| self.pages.contains_key(&n);
        if self.seen != now && there(now.0) && now.1.is_none_or(there) {
            (self.seen, new) = (now, true);
        }
        // Those beside it are there before they are turned to.
        let last = now.1.unwrap_or(now.0);
        let ahead = if self.two { 2 } else { 1 };
        let near = (now.0..=last + ahead).chain((now.0.saturating_sub(ahead)..now.0).rev());
        let ask: Vec<usize> = near.filter(|n| !there(*n) && !(self.all && *n >= self.known)).collect();
        let seen = self.seen;
        self.pages.retain(|n, page| {
            let keep = (now.0.saturating_sub(ahead + 1)..=last + ahead + 1).contains(n) || *n == seen.0 || Some(*n) == seen.1;
            if !keep {
                old.push(std::mem::take(&mut page.0));
            }
            keep
        });
        if ask != self.asked {
            if let Some(list) = self.wanted.0.lock().unwrap().as_mut() {
                // What it is drawing now is no longer in the list.
                list.retain(|n| ask.contains(n));
                list.extend(ask.iter().filter(|n| !self.asked.contains(n)));
                list.sort_by_key(|n| ask.iter().position(|a| a == n));
            }
            self.wanted.1.notify_one();
            self.asked = ask;
        }
        new
    }

    /// On, or back. False: there is nothing.
    pub fn turn(&mut self, on: bool) -> bool {
        let (first, second) = self.spread(self.at);
        let to = if on { second.unwrap_or(first) + 1 } else { first.wrapping_sub(1) };
        let there = to < self.known;
        if there {
            self.at = to;
        }
        there
    }

    pub fn set_two(&mut self, two: bool) {
        self.two = two;
    }

    /// Whether two pages are shown at a time. None: there is no choice.
    pub fn two(&self) -> Option<bool> {
        (self.trouble.is_none() && self.known > 1).then_some(self.two)
    }

    /// The page the user is on, from 0.
    pub fn at(&self) -> usize {
        self.at
    }

    /// The images of the pages that are seen, from left to right.
    pub fn shown(&self) -> Vec<Shot> {
        let mut shown: Vec<Shot> = [Some(self.seen.0), self.seen.1].into_iter().flatten().filter_map(|n| self.pages.get(&n).cloned()).collect();
        if self.leftwards {
            shown.reverse();
        }
        shown
    }

    pub fn ready(&self) -> bool {
        self.trouble.is_some() || self.pages.contains_key(&self.seen.0)
    }

    /// "Page 3 of 120", or why nothing is shown.
    pub fn says(&self) -> String {
        match (self.trouble, self.known) {
            (Some(why), _) => why.into(),
            (None, 0) => String::new(),
            (None, n) => {
                let of = if self.all { format!(" of {n}") } else { String::new() };
                match self.spread(self.at) {
                    (a, Some(b)) => format!("Pages {}–{}{of}", a + 1, b + 1),
                    (a, None) => format!("Page {}{of}", a + 1),
                }
            }
        }
    }

    /// How far into it the user is, 0 to 1, once that can be known.
    pub fn part(&self) -> f32 {
        if self.all && self.known > 1 { { let (a, b) = self.spread(self.at); b.unwrap_or(a) as f32 / (self.known - 1) as f32 } } else { 0.0 }
    }

    /// Its images, when it is closed.
    pub fn images(&self) -> impl Iterator<Item = String> + '_ {
        self.pages.values().map(|p| p.0.clone())
    }
}

impl Drop for Reader {
    fn drop(&mut self) {
        *self.wanted.0.lock().unwrap() = None;
        self.wanted.1.notify_one();
    }
}
