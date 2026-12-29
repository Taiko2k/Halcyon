//! The hex viewer: the bytes of a file as numbers and as text, also of one far larger than the
//! memory. Only the part around what is seen is ever read ([`source`]), on a thread for each gizmo;
//! until that has come the rows before it stay, while the mark on the bar already follows the hand.
//! The bar goes through the whole file. The further a hand pulls away from it, the finer it goes, to
//! single rows at last. [`super::look`] draws it, in two sizes. The file is never changed.

pub mod source;

use std::collections::HashMap;
use std::fs::File;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};

use glam::{Vec2, Vec3};

use super::gizmo::{Ask, Design, InputDesign, Maker, Say, Takes, Value};
use super::look::{HexFace, hex_layout as layout};
use super::{Feel, Files, PROBLEM_S, Part, Pointed, Pose};
use source::{Kind, Piece, Stamp};

pub const HEX: &str = "halcyon.hex";
const FILE: &str = "file";
/// This close to the end of what was read, more is read ahead, bytes.
const AHEAD: u64 = 8 << 10;
/// The overview is shown this often while it is made.
const TELL: Duration = Duration::from_millis(80);
/// The stick: a pause after the first row, s, then rows per second, how much faster each second,
/// and the most.
const HOLD: f32 = 0.3;
const SPEED: f32 = 14.0;
const FASTER: f32 = 2.6;
const FASTEST: f32 = 400.0;
/// Px beside the bar where the next finer pace begins, and what the finest is, rows per px.
const PACES: [f32; 3] = [22.0, 70.0, 125.0];
const FINEST: f64 = 0.2;

/// What the thread says about its file.
#[derive(Clone, Debug, PartialEq)]
pub enum Told {
    /// `again`: the same file, which has changed.
    File { number: u64, name: String, size: u64, piece: Piece, again: bool },
    /// What was asked for `at`.
    Piece { number: u64, at: u64, piece: Piece },
    Map { number: u64, map: Arc<[Kind]> },
    Problem { number: u64, at: u64, text: String },
    Closed,
}

/// What a hex viewer with a file shows.
#[derive(Clone, Debug, PartialEq)]
pub struct Hex {
    number: u64,
    pub name: String,
    pub size: u64,
    /// The large one, with offsets and 16 bytes in a row.
    pub wide: bool,
    /// The first byte of the first row: where the user has gone, and what the rows show.
    pub top: u64,
    pub shown: u64,
    pub piece: Piece,
    pub map: Arc<[Kind]>,
    /// The byte that was pointed at last.
    pub spot: Option<u64>,
    /// What the thread is reading, and what it could not.
    asked: Option<u64>,
    failed: Option<u64>,
    /// The stick: its way now, how long it has been held, and parts of a row.
    drive: f32,
    held: f32,
    rest: f32,
}

impl Hex {
    fn new(number: u64, name: String, size: u64, piece: Piece) -> Self {
        Self { number, name, size, wide: false, top: 0, shown: 0, piece, map: Arc::new([]), spot: None, asked: None, failed: None, drive: 0.0, held: 0.0, rest: 0.0 }
    }

    pub fn columns(&self) -> u64 {
        layout::columns(self.wide)
    }

    /// The first row that can be the uppermost at most.
    pub fn last_row(&self) -> u64 {
        self.size.div_ceil(self.columns()).saturating_sub(layout::rows(self.wide))
    }

    fn go(&mut self, row: u64) {
        self.top = row.min(self.last_row()) * self.columns();
    }

    fn seen(&self, top: u64) -> (u64, u64) {
        (top, (top + self.columns() * layout::rows(self.wide)).min(self.size))
    }

    fn has(&self, top: u64) -> bool {
        let (from, to) = self.seen(top);
        self.piece.covers(from, to, self.size)
    }

    fn widen(&mut self) {
        self.wide = !self.wide;
        self.go(self.top / self.columns());
        self.shown = self.shown / self.columns() * self.columns();
    }

    /// For each frame: shows what there is, and says what is to be read now.
    fn next(&mut self) -> Option<u64> {
        if self.has(self.top) {
            self.shown = self.top;
            let (from, to) = self.seen(self.top);
            let near = self.piece.start > 0 && from - self.piece.start < AHEAD || self.piece.end() < self.size && self.piece.end() - to < AHEAD;
            if !near {
                return None;
            }
        }
        if self.asked.is_some() || self.failed == Some(self.top) {
            return None;
        }
        self.asked = Some(self.top);
        self.asked
    }

    fn came(&mut self, at: u64, piece: Piece) {
        (self.asked, self.failed, self.piece) = (None, None, piece);
        // While the hand is far ahead one still sees where it has been.
        let at = at / self.columns() * self.columns();
        if !self.has(self.top) {
            if self.has(at) { self.shown = at } else { self.failed = Some(self.top) }
        }
    }

    /// One frame of scrolling. True: the stick was pushed just now, and moved it.
    fn step(&mut self, dt: f32) -> bool {
        let drive = std::mem::take(&mut self.drive);
        let before = self.top;
        if drive == 0.0 {
            (self.held, self.rest) = (0.0, 0.0);
            return false;
        }
        let begins = self.held == 0.0;
        if begins {
            self.rest = 1.0;
        } else if self.held > HOLD {
            self.rest += (SPEED * FASTER.powf(self.held - HOLD)).min(FASTEST) * dt;
        }
        self.held += dt.max(1e-4);
        let rows = self.rest.floor();
        self.rest -= rows;
        let row = self.top / self.columns();
        self.go(if drive > 0.0 { row.saturating_add(rows as u64) } else { row.saturating_sub(rows as u64) });
        begins && self.top != before
    }
}

/// How many rows a px of the bar is, this far beside it: which pace that is, too.
fn pace(away: f32, coarse: f64) -> (u8, f64) {
    let k = PACES.iter().filter(|p| away > **p).count() as u8;
    // A short file has only one.
    if coarse <= FINEST { (0, coarse) } else { (k, coarse * (FINEST / coarse).powf(f64::from(k) / 3.0)) }
}

/// The bar in a hand.
struct Scrub {
    object: u32,
    /// Along the bar, px, and the row there.
    at: f32,
    row: f64,
    pace: u8,
}

/// What the hands do with hex viewers.
#[derive(Default)]
pub(super) struct Hands {
    scrubs: [Option<Scrub>; 2],
    /// Where the lasers have been since the last frame.
    gaze: [Option<Pose>; 2],
}

// ---- the work

enum Work {
    Open { epoch: u64, path: PathBuf },
    Close,
    Read { number: u64, at: u64 },
}

struct Worker {
    work: mpsc::Sender<Work>,
    /// What belongs to a file from before its input was emptied is no longer wanted.
    epoch: u64,
    gone: Arc<AtomicBool>,
}

impl Drop for Worker {
    fn drop(&mut self) {
        self.gone.store(true, Ordering::Relaxed);
    }
}

/// Makes hex viewers work.
pub struct Reader {
    tx: mpsc::Sender<(u32, u64, Say)>,
    rx: mpsc::Receiver<(u32, u64, Say)>,
    objects: HashMap<u32, Worker>,
}

impl Reader {
    pub fn new() -> Self {
        let (tx, rx) = mpsc::channel();
        Self { tx, rx, objects: HashMap::new() }
    }
}

/// The file that a thread has.
struct Open {
    epoch: u64,
    number: u64,
    path: PathBuf,
    stamp: Stamp,
    size: u64,
    /// The overview so far, and the file until that is done.
    map: Vec<Kind>,
    done: usize,
    file: Option<File>,
    told: Instant,
}

struct Thread<T: Fn(u64, Say)> {
    object: u32,
    gone: Arc<AtomicBool>,
    tell: T,
    open: Option<Open>,
    count: u64,
}

impl<T: Fn(u64, Say)> Thread<T> {
    fn run(mut self, asked: &mpsc::Receiver<Work>) {
        loop {
            // The overview is made in between: whoever scrolls doesn't wait for it.
            let work = if self.open.as_ref().is_some_and(|o| o.file.is_some()) {
                match asked.try_recv() {
                    Ok(w) => Some(w),
                    Err(mpsc::TryRecvError::Empty) => None,
                    Err(mpsc::TryRecvError::Disconnected) => return,
                }
            } else {
                let Ok(w) = asked.recv() else { return };
                Some(w)
            };
            if self.gone.load(Ordering::Relaxed) {
                return;
            }
            match work {
                Some(Work::Open { epoch, path }) => self.open(epoch, path),
                Some(Work::Close) => self.open = None,
                Some(Work::Read { number, at }) => self.read(number, at),
                None => self.look_on(),
            }
        }
    }

    fn say(&self, epoch: u64, told: Told) {
        (self.tell)(epoch, Say::Hex { object: self.object, told });
    }

    fn open(&mut self, epoch: u64, path: PathBuf) {
        if let Err(text) = self.load(epoch, path, 0, false) {
            // What was there stays.
            let object = self.object;
            let value = self.open.as_ref().filter(|o| o.epoch == epoch).map_or(Value::None, |o| Value::Files(vec![o.path.clone()]));
            (self.tell)(epoch, Say::Set { object, input: FILE.into(), value });
            (self.tell)(epoch, Say::Failed { job: None, object, text, inputs: vec![FILE.into()] });
        }
    }

    fn load(&mut self, epoch: u64, path: PathBuf, at: u64, again: bool) -> Result<(), String> {
        let (file, stamp) = source::open(&path).map_err(|e| source::why(&e))?;
        let start = source::piece_for(at.min(stamp.size));
        let bytes = source::read(&file, start, source::PIECE).map_err(|e| source::why(&e))?;
        // Some files of the system say another size than they have.
        let end = start + bytes.len() as u64;
        let size = if bytes.len() < source::PIECE { end } else { stamp.size.max(end) };
        self.count += 1;
        let name = path.file_name().unwrap_or(path.as_os_str()).to_string_lossy().into_owned();
        let number = self.count;
        self.open = Some(Open { epoch, number, path, stamp, size, map: vec![Kind::Unknown; source::parts(size)], done: 0, file: Some(file), told: Instant::now() });
        self.say(epoch, Told::File { number, name, size, piece: Piece::new(start, bytes), again });
        Ok(())
    }

    fn read(&mut self, number: u64, at: u64) {
        let Some(o) = self.open.as_ref().filter(|o| o.number == number) else { return };
        let (epoch, path) = (o.epoch, o.path.clone());
        let start = source::piece_for(at);
        let done = match source::open(&path) {
            Ok((_, stamp)) if stamp != o.stamp => self.load(epoch, path, at, true),
            Ok((file, _)) => source::read(&file, start, source::PIECE).map(|bytes| self.say(epoch, Told::Piece { number, at, piece: Piece::new(start, bytes) })).map_err(|e| source::why(&e)),
            Err(e) => Err(source::why(&e)),
        };
        if let Err(text) = done {
            self.say(epoch, Told::Problem { number, at, text });
        }
    }

    /// One more part of the overview.
    fn look_on(&mut self) {
        let Some(o) = &mut self.open else { return };
        let Some(file) = &o.file else { return };
        if let Some(kind) = o.map.get_mut(o.done) {
            // Where it can't be read it stays unknown.
            *kind = source::look_at(file, o.size, o.done).unwrap_or_default();
            o.done += 1;
        }
        let all = o.done >= o.map.len();
        if all {
            o.file = None;
        }
        if all || o.told.elapsed() >= TELL {
            o.told = Instant::now();
            let (epoch, told) = (o.epoch, Told::Map { number: o.number, map: o.map.clone().into() });
            self.say(epoch, told);
        }
    }
}

impl Maker for Reader {
    fn designs(&self) -> Vec<Design> {
        let file = InputDesign { id: FILE.into(), label: "File".into(), takes: Takes::File, kinds: Vec::new(), extensions: Vec::new(), empty: None, moves: false };
        vec![Design { id: HEX.into(), label: "Hex viewer".into(), icon: "file:hex".into(), inputs: vec![file], output: false, run: None, menu: Vec::new() }]
    }

    fn ask(&mut self, ask: Ask) {
        match ask {
            Ask::Taken { object, .. } => {
                let ((work, asked), tx, gone) = (mpsc::channel(), self.tx.clone(), Arc::<AtomicBool>::default());
                let tell = move |epoch, say| drop(tx.send((object, epoch, say)));
                let thread = Thread { object, gone: gone.clone(), tell, open: None, count: 0 };
                if let Err(e) = std::thread::Builder::new().name("hex".into()).spawn(move || thread.run(&asked)) {
                    log::warn!("[files] no thread: {e}");
                }
                self.objects.insert(object, Worker { work, epoch: 0, gone });
            }
            Ask::Gone { object } => drop(self.objects.remove(&object)),
            Ask::Input { object, value, .. } => {
                let Some(w) = self.objects.get_mut(&object) else { return };
                if let Value::Files(files) = value && let [path] = &files[..] {
                    let _ = w.work.send(Work::Open { epoch: w.epoch, path: path.clone() });
                } else {
                    w.epoch += 1;
                    let _ = w.work.send(Work::Close);
                    let _ = self.tx.send((object, w.epoch, Say::Hex { object, told: Told::Closed }));
                }
            }
            Ask::Bytes { object, number, at } => {
                if let Some(w) = self.objects.get(&object) {
                    let _ = w.work.send(Work::Read { number, at });
                }
            }
            Ask::Choose { .. } | Ask::Run { .. } | Ask::Action { .. } | Ask::Menu { .. } | Ask::Spoken { .. } | Ask::Offers { .. } | Ask::Item { .. } | Ask::Task { .. } | Ask::Crop { .. } | Ask::Live { .. } => {}
        }
    }

    fn poll(&mut self) -> Option<Say> {
        loop {
            let (object, epoch, say) = self.rx.try_recv().ok()?;
            if self.objects.get(&object).is_some_and(|w| w.epoch == epoch) {
                return Some(say);
            }
        }
    }
}

// ---- among the objects

impl Files {
    fn hex(&mut self, id: u32) -> Option<&mut Hex> {
        self.gizmo(id)?.hex.as_deref_mut()
    }

    pub(super) fn hex_said(&mut self, id: u32, told: Told) {
        let now = self.now;
        let Some(g) = self.gizmo(id) else { return };
        match told {
            Told::Closed => {
                g.hex = None;
                self.reshape(id);
            }
            Told::File { number, name, size, piece, again } => {
                let mut new = Hex::new(number, name, size, piece);
                if let Some(old) = &g.hex {
                    new.wide = old.wide;
                    if again {
                        (new.shown, new.spot) = (old.shown, old.spot);
                        new.go(old.top / old.columns());
                        // Until the new overview is there.
                        new.map = old.map.clone();
                    }
                }
                g.hex = Some(Box::new(new));
                if !again {
                    self.reshape(id);
                    self.keep_by_itself(id);
                }
            }
            Told::Piece { number, at, piece } => {
                if let Some(h) = g.hex.as_mut().filter(|h| h.number == number) {
                    h.came(at, piece);
                }
            }
            Told::Map { number, map } => {
                if let Some(h) = g.hex.as_mut().filter(|h| h.number == number) {
                    h.map = map;
                }
            }
            Told::Problem { number, at, text } => {
                let Some(h) = g.hex.as_mut().filter(|h| h.number == number) else { return };
                let new = h.failed.is_none();
                (h.asked, h.failed) = (None, Some(at));
                if new {
                    self.objects.get_mut(&id).unwrap().tell(&text, true, now, PROBLEM_S);
                }
            }
        }
    }

    fn hex_face(&self, id: u32) -> Option<HexFace> {
        self.objects.get(&id).filter(|o| o.body.real())?.face(self.now, &|_| super::look::Glow::Idle, None)?.hex
    }

    /// Where a hand's laser meets the plane of the gizmo, px from its upper left corner, and how far away.
    fn on_hex(&self, id: u32, at: Pose, wide: bool) -> Option<(f32, Vec2)> {
        let (distance, on) = self.objects[&id].body.beside(at, Vec3::ZERO, Vec2::INFINITY, self.eye)?;
        on.is_finite().then(|| (distance, layout::px(on, wide)))
    }

    /// Once per frame, before the lasers' last finds are forgotten.
    pub(super) fn tend_hexes(&mut self, dt: f32) {
        let gaze = std::mem::take(&mut self.hexes.gaze);
        for hand in 0..2 {
            let (Some(at), Some(id)) = (gaze[hand], self.over[hand]) else { continue };
            if self.hexes.scrubs[hand].is_some() || self.on_part[hand].is_some() {
                continue;
            }
            let Some(face) = self.hex_face(id) else { continue };
            if let Some(byte) = self.on_hex(id, at, face.wide).and_then(|(_, on)| face.byte_at(on)) {
                self.hex(id).unwrap().spot = Some(byte);
            }
        }
        let (mut asks, mut moved) = (Vec::new(), Vec::new());
        for (&id, o) in &mut self.objects {
            let scroller = o.scroller;
            let super::Stuff::Gizmo(g) = &mut o.stuff else { continue };
            let Some(h) = g.hex.as_deref_mut() else { continue };
            if h.step(dt) {
                moved.push(Feel::Hover(scroller));
            }
            if let Some(at) = h.next() {
                asks.push((g.maker, Ask::Bytes { object: id, number: h.number, at }));
            }
            let (from, to) = h.seen(h.shown);
            h.spot = h.spot.filter(|s| (from..to).contains(s));
        }
        self.feel.extend(moved);
        asks.into_iter().for_each(|(maker, ask)| self.makers[maker].ask(ask));
    }

    /// The stick of an empty hand that points at one: it scrolls. False: it doesn't.
    pub(super) fn scroll_hex(&mut self, hand: usize, id: u32, way: f32) -> bool {
        let Some(h) = self.hex(id).filter(|h| h.last_row() > 0) else { return false };
        h.drive = way;
        if way != 0.0 {
            self.objects.get_mut(&id).unwrap().scroller = hand;
        }
        true
    }

    /// The other size. False: it is no hex viewer.
    pub(super) fn widen_hex(&mut self, hand: usize, id: u32) -> bool {
        if self.gizmo(id).is_none_or(|g| g.design.id != HEX) {
            return false;
        }
        for s in &mut self.hexes.scrubs {
            s.take_if(|s| s.object == id);
        }
        let Some(h) = self.hex(id) else {
            // There is nothing to see yet.
            let until = self.now + super::gizmo::FLASH_S;
            if let Some(i) = self.gizmo(id).and_then(|g| g.inputs.first_mut()) {
                i.flash = until;
            }
            self.feel.push(Feel::Refuse(hand));
            return true;
        };
        h.widen();
        let wide = h.wide;
        self.reshape(id);
        self.feel.push(Feel::Click(hand));
        log::info!("[files] object {id} is {}", if wide { "wide" } else { "small" });
        true
    }

    /// The trigger went down on the bar: the file goes there, unless that is on the mark already.
    pub(super) fn take_scrub(&mut self, hand: usize, id: u32) {
        // The first hand keeps it.
        if self.hexes.scrubs.iter().flatten().any(|s| s.object == id) {
            return;
        }
        let (Some(at), Some(face)) = (self.hexes.gaze[hand], self.hex_face(id)) else { return };
        let Some((_, on)) = self.on_hex(id, at, face.wide) else { return };
        let along = face.along(on);
        let Some(h) = self.hex(id) else { return };
        let mut row = (h.top / h.columns()) as f64;
        if (along - face.mark()).abs() > layout::MARK {
            row = f64::from((along / layout::bar_length(face.wide)).clamp(0.0, 1.0)) * h.last_row() as f64;
            h.go(row.round() as u64);
        }
        self.hexes.scrubs[hand] = Some(Scrub { object: id, at: along, row, pace: 0 });
        self.feel.push(Feel::Click(hand));
    }

    /// Before anything else that a hand could point at: the bar that it has. It stays in the hand,
    /// wherever the laser goes.
    pub(super) fn pull_scrub(&mut self, hand: usize, at: Pose) -> Option<Pointed> {
        self.hexes.gaze[hand] = Some(at);
        let id = self.hexes.scrubs[hand].as_ref()?.object;
        let Some(face) = self.hex_face(id) else {
            self.hexes.scrubs[hand] = None;
            return None;
        };
        (self.on_part[hand], self.over[hand]) = (Some((id, Part::Scrub)), Some(id));
        let Some((distance, on)) = self.on_hex(id, at, face.wide) else {
            return Some(Pointed { distance: at.0.distance(self.objects[&id].body.pos) });
        };
        let last = self.hex(id).unwrap().last_row() as f64;
        let s = self.hexes.scrubs[hand].as_mut().unwrap();
        let along = face.along(on);
        let (pace, rows) = pace(face.beside(on), last / f64::from(layout::bar_length(face.wide)));
        let felt = pace != s.pace;
        s.row = (s.row + f64::from(along - s.at) * rows).clamp(0.0, last);
        (s.at, s.pace) = (along, pace);
        let row = s.row.round() as u64;
        self.hex(id).unwrap().go(row);
        if felt {
            self.feel.push(Feel::Hover(hand));
        }
        Some(Pointed { distance })
    }

    /// The trigger of this hand went up.
    pub(super) fn drop_scrub(&mut self, hand: usize) {
        self.hexes.scrubs[hand] = None;
    }

    /// The pace of the hand that has the bar of this one.
    pub(super) fn scrub_pace(&self, id: u32) -> Option<u8> {
        self.hexes.scrubs.iter().flatten().find(|s| s.object == id).map(|s| s.pace)
    }

    /// A byte in the rows of the `n`th object, a hex viewer (`halcyonctl aim`).
    pub fn aim_byte(&self, n: usize, k: usize) -> Option<Vec3> {
        let (id, o) = self.objects.iter().filter(|(_, o)| o.body.real()).nth(n)?;
        let at = self.hex_face(*id)?.byte_center(k)?;
        Some(o.body.place(at.extend(0.0), self.eye))
    }
}

/// For the tests.
#[cfg(test)]
impl Files {
    fn seen_hex(&self, id: u32) -> Option<&Hex> {
        if let super::Stuff::Gizmo(g) = &self.objects.get(&id)?.stuff { g.hex.as_deref() } else { None }
    }

    /// With the whole overview.
    pub(super) fn hex_ready(&self, id: u32) -> bool {
        self.seen_hex(id).is_some_and(|h| !h.map.is_empty() && !h.map.contains(&Kind::Unknown) && h.shown == h.top)
    }

    pub(super) fn go_hex(&mut self, id: u32, at: u64) {
        let h = self.hex(id).unwrap();
        h.go(at / h.columns());
    }
}

#[cfg(test)]
mod tests;
