//! What the hands, the keyboard and the voice do with an open text (`sheet.rs`).
//!
//! The trigger on the writing area writes: a click puts the cursor there, a drag selects, two
//! clicks select a word, and a long press opens the menu for copying. On the lines above and below
//! it moves the sheet, like on any object.
//!
//! Selecting has to be easy with a hand in the air: a drag begins only beyond the hand's shake, but
//! then selects from where the press was; the shake is taken out of slow movements, and quick ones
//! are followed at once; a row is left only when the laser is clearly on another; and what the
//! finger does to the laser as it lets go of the trigger doesn't count.

use std::collections::VecDeque;
use std::hash::{DefaultHasher, Hash, Hasher};

use super::look::text::{self as face, ClipFace, Hears, On};
use super::name::{Shortcut, Typed};
use super::sheet::{Conflict, Sheet};
use super::text::{self, Go, Key, Pos};
use super::*;

/// A drag begins this far from where the press began, px: at least, and for each metre of the laser.
const REACH: [f32; 2] = [10.0, 14.0];
/// The finger has pulled the trigger by then, and the laser is calm: from there on this part of it is enough.
const CALM: (f64, f32) = (0.15, 0.55);
const LONG: f64 = 0.5;
const TWICE: f64 = 0.4;
/// How quickly the selection follows the laser, 1/s: at rest, and more for each px it is behind.
const FOLLOW: [f64; 2] = [10.0, 2.0];
/// So far into another row the laser has to be, rows.
const STAY: f32 = 0.22;
/// What happened so shortly before the trigger was let go is its doing, unless it was a real movement.
const TWITCH: f64 = 0.08;
/// The menu goes when no laser has been on it for so long.
const CLIP_IDLE: f64 = 8.0;
/// Past the edge: rows per second, how much faster for each px, and the most.
const EDGE_SPEED: [f32; 3] = [4.0, 1.0 / 8.0, 30.0];
/// What the desktop's clipboard takes, bytes.
const DESKTOP_MOST: usize = 65_536;
/// Asked only to see what the desktop has.
const LOOK: u32 = u32::MAX;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Does {
    /// Not yet clear what it will be. True: it began in the selection, which stays until then.
    Waits(bool),
    /// The menu came. A drag still selects. True: like above.
    Held(bool),
    /// With what is left of a row that is scrolled past the edge.
    Selects(f32),
    /// So far below the upper end of the thumb.
    Bar(f32),
    /// All that it was for is done.
    Over,
}

struct Press {
    object: u32,
    from: Vec2,
    /// Where the laser is, without its shake, and when that was.
    at: Vec2,
    then: f64,
    /// Where that was when the laser was calm.
    calm: Option<Vec2>,
    /// The row in view it is on.
    row: usize,
    /// Where the selection ended in the last moments.
    past: VecDeque<(f64, Vec2, Pos)>,
    reach: f32,
    since: f64,
    does: Does,
}

struct Clip {
    object: u32,
    at: Vec2,
    seen: f64,
}

/// What was copied in here last.
#[derive(Default)]
struct Own {
    text: String,
    /// It is not on the desktop's clipboard; this was there instead, if we know.
    apart: Option<Option<u64>>,
}

#[derive(Default)]
pub(super) struct Hands {
    /// Where the hands are in this frame.
    gaze: [Option<Pose>; 2],
    press: [Option<Press>; 2],
    click: Option<(u32, f64, Vec2)>,
    clip: Option<Clip>,
    own: Own,
    /// Objects that wait for the desktop's clipboard, with the sheet it is for.
    waits: Vec<(u32, u64)>,
    asks: VecDeque<u32>,
    /// It was said that other apps' text can't be pasted.
    told: bool,
    hears: Option<(u32, bool)>,
}

fn print(text: &str) -> u64 {
    let mut h = DefaultHasher::new();
    text.hash(&mut h);
    h.finish()
}

fn row_of(s: &Sheet, p: Vec2) -> usize {
    (face::plan(s.large()).cell(p).0.max(0.0) as usize).min(s.view() - 1)
}

fn place(s: &Sheet, p: Vec2) -> Pos {
    s.place_at(s.top() + row_of(s, p), face::plan(s.large()).cell(p).1)
}

impl Press {
    /// The laser is at `to` now.
    fn follow(&mut self, s: &Sheet, to: Vec2, now: f64) {
        let dt = now - std::mem::replace(&mut self.then, now);
        let away = to - self.at;
        let k = 1.0 - (-dt * (FOLLOW[0] + FOLLOW[1] * f64::from(away.length()))).exp();
        self.at += away * k as f32;
        let row = face::plan(s.large()).cell(self.at).0;
        if row < self.row as f32 - STAY || row >= self.row as f32 + 1.0 + STAY {
            self.row = row_of(s, self.at);
        }
    }

    /// The end of the selection.
    fn end(&self, s: &Sheet) -> Pos {
        s.place_at(s.top() + self.row, face::plan(s.large()).cell(self.at).1)
    }
}

impl Object {
    /// The text that can be seen and written on. One that is only in memory always can, large or small.
    pub(super) fn open_sheet(&self) -> Option<&Sheet> {
        self.sheet().filter(|_| self.expanded || matches!(self.stuff, Stuff::Text(_)))
    }

    /// The same while it is closed: one with unsaved edits is kept.
    pub(super) fn sheet(&self) -> Option<&Sheet> {
        match &self.stuff {
            Stuff::Text(s) => Some(s),
            _ => self.editor.as_deref(),
        }
    }

    pub(super) fn sheet_mut(&mut self) -> Option<&mut Sheet> {
        match &mut self.stuff {
            Stuff::Text(s) => Some(s),
            _ => self.editor.as_deref_mut(),
        }
    }

    /// Edits of a file that are not on the disk.
    pub(super) fn text_dirty(&self) -> bool {
        self.editor.as_ref().is_some_and(|s| s.editor().unsaved())
    }

    pub(super) fn sheet_face(&self) -> Option<SheetFace> {
        let facts = matches!(self.stuff, Stuff::Files).then_some(self.about.size.as_str());
        let mut f = SheetFace::new(self.open_sheet()?, &self.about.name, facts);
        f.saving = self.saving_text;
        Some(f)
    }
}

impl Files {
    /// The face with what the hands do to it.
    pub(super) fn live_face(&self, id: u32) -> Option<SheetFace> {
        let o = self.objects.get(&id)?;
        let mut f = o.sheet_face()?;
        self.enliven(id, o.open_sheet()?, &mut f);
        Some(f)
    }

    pub(super) fn enliven(&self, id: u32, s: &Sheet, f: &mut SheetFace) {
        let selected = s.editor().selection().is_some();
        f.keys = self.writing == Some(id);
        f.lit = self.on_part.iter().flatten().find_map(|p| if let (at, Part::Sheet(on)) = p { (*at == id).then_some(*on) } else { None });
        f.pulled = self.pen.press.iter().flatten().any(|p| p.object == id && matches!(p.does, Does::Bar(_)));
        f.clip = self.pen.clip.as_ref().filter(|c| c.object == id).map(|c| ClipFace { at: c.at, can: [selected, selected && s.can_edit(), s.can_edit()] });
        f.hears = self.pen.hears.filter(|h| h.0 == id).map(|h| if h.1 { Hears::Listening } else { Hears::Transcribing });
        f.flash = self.now < s.flash;
    }

    /// The object whose text is being said now or written down, and whether it is still being said.
    pub fn set_hears(&mut self, hears: Option<(u32, bool)>) {
        self.pen.hears = hears;
    }

    /// Where a laser meets the plane of an open text, px, and how far away.
    fn on_paper(&self, id: u32, at: Pose) -> Option<(f32, Vec2)> {
        let o = self.objects.get(&id)?;
        let (distance, on) = o.body.beside(at, Vec3::ZERO, Vec2::INFINITY, self.eye)?;
        on.is_finite().then_some((distance, face::plan(o.open_sheet()?.large()).px(on)))
    }

    /// The trigger went down on a part of it.
    pub(super) fn press_sheet(&mut self, hand: usize, id: u32, on: On) {
        let on_menu = matches!(on, On::Copy | On::Cut | On::Paste | On::All | On::Between);
        if !on_menu && self.pen.clip.take_if(|c| c.object == id).is_some() {
            // That press was for closing it, and for nothing else.
            return;
        }
        match on {
            On::Paper | On::Bar => self.take_paper(hand, id, on),
            On::Undo | On::Redo => {
                let key = if on == On::Undo { Key::Undo } else { Key::Redo };
                let done = self.edit(id, |s| s.key(&key));
                self.feel.push(if done { Feel::Click(hand) } else { Feel::Refuse(hand) });
            }
            On::Save => self.save_text(hand, id, false),
            On::Mine => self.save_text(hand, id, true),
            On::Reload => {
                self.read_text(id, false);
                self.feel.push(Feel::Click(hand));
            }
            On::Close => self.toggle_text(hand, id),
            On::Between => {}
            On::Copy => self.shortcut(hand, id, Shortcut::Copy),
            On::Cut => self.shortcut(hand, id, Shortcut::Cut),
            On::Paste => self.shortcut(hand, id, Shortcut::Paste),
            On::All => {
                self.edit(id, |s| s.key(&Key::SelectAll));
                if let Some(c) = &mut self.pen.clip {
                    c.seen = self.now;
                }
                self.feel.push(Feel::Click(hand));
            }
        }
    }

    fn take_paper(&mut self, hand: usize, id: u32, on: On) {
        // The first hand keeps it.
        if self.pen.press.iter().flatten().any(|p| p.object == id) {
            return;
        }
        let Some((distance, at)) = self.pen.gaze[hand].and_then(|g| self.on_paper(id, g)) else { return };
        let (now, reach) = (self.now, REACH[0].max(REACH[1] * distance));
        let Some(f) = self.objects.get(&id).and_then(Object::sheet_face) else { return };
        let Some(s) = self.objects.get_mut(&id).and_then(Object::sheet_mut) else { return };
        let does = if on == On::Bar {
            let (top, h) = f.thumb();
            // Beside the thumb: its middle goes there.
            let grab = if (top..top + h).contains(&at.y) { at.y - top } else { h * 0.5 };
            s.scroll_to(f.row_at(at.y - grab));
            Does::Bar(grab)
        } else {
            s.conflict = None;
            let to = place(s, at);
            let again = self.pen.click.take().is_some_and(|(object, t, was)| object == id && now - t <= TWICE && was.distance(at) <= reach);
            let inside = s.editor().selection().is_some_and(|(from, end)| from <= to && to < end);
            if again {
                s.select_word(to);
            } else if !inside {
                s.press(to, false);
            }
            if s.can_edit() {
                (self.writing, self.menu) = (Some(id), None);
            }
            if again { Does::Over } else { Does::Waits(inside) }
        };
        let row = row_of(s, at);
        self.pen.press[hand] = Some(Press { object: id, from: at, at, then: now, calm: None, row, past: VecDeque::new(), reach, since: now, does });
        self.feel.push(Feel::Click(hand));
    }

    /// Before anything else that a hand could point at: what it has pressed stays with it, wherever
    /// the laser goes.
    pub(super) fn pull_text(&mut self, hand: usize, at: Pose) -> Option<Pointed> {
        self.pen.gaze[hand] = Some(at);
        let id = self.pen.press[hand].as_ref()?.object;
        let Some(s) = self.objects.get(&id).filter(|o| o.body.real() && !o.busy).and_then(Object::open_sheet) else {
            self.pen.press[hand] = None;
            return None;
        };
        let f = SheetFace::new(s, "", None);
        let met = self.on_paper(id, at);
        let press = self.pen.press[hand].as_mut().unwrap();
        self.over[hand] = Some(id);
        self.on_part[hand] = Some((id, Part::Sheet(if matches!(press.does, Does::Bar(_)) { On::Bar } else { On::Paper })));
        let Some((distance, on)) = met else {
            return Some(Pointed { distance: at.0.distance(self.objects[&id].body.pos) });
        };
        let s = self.objects.get_mut(&id).and_then(Object::sheet_mut).unwrap();
        let begins = match press.does {
            Does::Waits(_) => {
                press.follow(s, on, self.now);
                if press.calm.is_none() && self.now - press.since >= CALM.0 {
                    press.calm = Some(press.at);
                }
                on.distance(press.from) > press.reach || press.calm.is_some_and(|c| press.at.distance(c) > press.reach * CALM.1)
            }
            Does::Held(_) => on.distance(press.from) > press.reach,
            _ => false,
        };
        if let (true, Does::Waits(inside) | Does::Held(inside)) = (begins, press.does) {
            if press.does == Does::Held(inside) {
                self.pen.clip = None;
            }
            if inside {
                s.press(place(s, press.from), false);
            }
            press.does = Does::Selects(0.0);
        }
        match press.does {
            Does::Selects(_) => {
                if !begins {
                    press.follow(s, on, self.now);
                }
                let end = press.end(s);
                if end != s.editor().cursor() {
                    s.press(end, true);
                }
                press.past.push_back((self.now, on, end));
                while press.past.get(1).is_some_and(|p| self.now - p.0 >= TWITCH) {
                    press.past.pop_front();
                }
            }
            Does::Bar(grab) => s.scroll_to(f.row_at(on.y - grab)),
            _ => {}
        }
        Some(Pointed { distance })
    }

    /// The trigger of this hand went up.
    pub(super) fn drop_text(&mut self, hand: usize) {
        let Some(p) = self.pen.press[hand].take() else { return };
        let sheet = self.objects.get_mut(&p.object).and_then(Object::sheet_mut);
        if let (Does::Selects(_), Some(s), Some((_, was, end)), Some(last)) = (p.does, sheet, p.past.front(), p.past.back())
            && was.distance(last.1) <= p.reach
        {
            s.press(*end, true);
        }
        let Does::Waits(inside) = p.does else { return };
        self.pen.click = Some((p.object, p.since, p.from));
        if inside && let Some(s) = self.objects.get_mut(&p.object).and_then(Object::sheet_mut) {
            s.press(place(s, p.from), false);
        }
    }

    /// Nothing is pressed any more, and the menu is closed.
    pub(super) fn drop_pen(&mut self) {
        (self.pen.press, self.pen.clip, self.pen.click) = (Default::default(), None, None);
    }

    /// It takes no more keys, and nothing is pressed on it.
    pub(super) fn pen_down(&mut self, id: u32) {
        if self.writing.take_if(|w| *w == id).is_some() {
            self.drop_pen();
        }
    }

    /// Once per frame, before the lasers' last finds are forgotten.
    pub(super) fn tend_texts(&mut self, dt: f32) {
        self.pen.gaze = [None; 2];
        let now = self.now;
        for hand in 0..2 {
            let Some(p) = &mut self.pen.press[hand] else { continue };
            let Some(s) = self.objects.get_mut(&p.object).and_then(Object::sheet_mut) else { continue };
            match &mut p.does {
                &mut Does::Waits(inside) if now - p.since >= LONG => {
                    p.does = Does::Held(inside);
                    let (top, view) = (s.top(), s.view());
                    let selected = s.editor().selection().and_then(|(from, to)| {
                        let (from, to) = (s.cell_of(from).0, s.cell_of(to).0);
                        (to >= top && from < top + view).then(|| (from.max(top) - top, to.min(top + view - 1) - top))
                    });
                    self.pen.clip = Some(Clip { object: p.object, at: face::clip_place(s.large(), p.from, selected), seen: now });
                    self.feel.push(Feel::Click(hand));
                }
                Does::Selects(rest) => {
                    let [top, end] = face::plan(s.large()).paper.map(|p| p.y);
                    let beyond = if p.at.y < top { p.at.y - top } else { (p.at.y - end).max(0.0) };
                    if beyond == 0.0 {
                        *rest = 0.0;
                        continue;
                    }
                    *rest += (EDGE_SPEED[0] + beyond.abs() * EDGE_SPEED[1]).min(EDGE_SPEED[2]) * dt;
                    let rows = rest.floor();
                    *rest -= rows;
                    if rows > 0.0 {
                        s.scroll_by((rows * beyond.signum()) as isize);
                        // The one before is not meant any more.
                        p.past.clear();
                        let end = s.place_at(s.top() + p.row, face::plan(s.large()).cell(p.at).1);
                        s.press(end, true);
                    }
                }
                _ => {}
            }
        }
        for (id, o) in &mut self.objects {
            let scroller = o.scroller;
            let Some(moved) = o.sheet_mut().and_then(|s| s.step(dt)) else { continue };
            if moved {
                self.feel.push(Feel::Hover(scroller));
            }
            self.pen.clip.take_if(|c| c.object == *id);
        }
        let on_menu = |id: u32| self.on_part.iter().flatten().any(|p| p.0 == id && matches!(p.1, Part::Sheet(On::Copy | On::Cut | On::Paste | On::All | On::Between)));
        if let Some(c) = &mut self.pen.clip
            && on_menu(c.object)
        {
            c.seen = now;
        }
        let objects = &self.objects;
        self.pen.clip.take_if(|c| now - c.seen > CLIP_IDLE || !objects.get(&c.object).is_some_and(|o| o.body.real() && o.open_sheet().is_some()));
    }

    /// The stick of an empty hand that points at one: it scrolls. False: it doesn't.
    pub(super) fn scroll_text(&mut self, hand: usize, id: u32, way: f32) -> bool {
        let Some(o) = self.objects.get_mut(&id).filter(|o| o.open_sheet().is_some_and(|s| s.last_top() > 0)) else { return false };
        o.sheet_mut().unwrap().drive = way;
        if way != 0.0 {
            o.scroller = hand;
        }
        true
    }

    /// B closes the menu, if it is open. True: it was.
    pub fn close_clip(&mut self) -> bool {
        self.pen.clip.take().is_some()
    }

    // ---- changing it

    fn edit(&mut self, id: u32, act: impl FnOnce(&mut Sheet) -> bool) -> bool {
        let done = self.objects.get_mut(&id).filter(|o| !o.busy).and_then(Object::sheet_mut).is_some_and(act);
        // Its words are counted on the small one.
        if self.objects.get(&id).is_some_and(|o| matches!(o.stuff, Stuff::Text(_))) {
            self.reshape(id);
        }
        done
    }

    /// The open text that has the keyboard.
    pub(super) fn written_on(&self) -> Option<u32> {
        let id = self.writing.filter(|_| self.menu.as_ref().is_none_or(|m| m.1.text.is_none()))?;
        self.objects.get(&id).filter(|o| !o.busy && o.open_sheet().is_some_and(Sheet::can_edit)).map(|_| id)
    }

    /// A text sheet has the keyboard: it wants shortcuts, too.
    pub fn on_sheet(&self) -> bool {
        self.written_on().is_some()
    }

    pub(super) fn typed_on(&mut self, id: u32, key: &Typed) {
        let had_menu = self.close_clip();
        let key = match key {
            Typed::Escape => {
                if !had_menu {
                    self.writing = None;
                }
                return;
            }
            Typed::Do(what) => return self.shortcut(self.clicked, id, *what),
            Typed::Edit(k) => k.clone(),
            Typed::Text(t) => Key::Text(t.clone()),
            Typed::Enter => Key::Enter,
            Typed::Backspace => Key::Backspace,
            Typed::Delete => Key::Delete,
            Typed::Left => Key::Go(Go::Left, false),
            Typed::Right => Key::Go(Go::Right, false),
        };
        self.edit(id, |s| s.key(&key));
    }

    fn shortcut(&mut self, hand: usize, id: u32, what: Shortcut) {
        let now = self.now;
        let Some(o) = self.objects.get_mut(&id).filter(|o| !o.busy) else { return };
        let file = matches!(o.stuff, Stuff::Files);
        let Some(s) = o.sheet_mut() else { return };
        let done = match what {
            Shortcut::Save if file => return self.save_text(hand, id, false),
            Shortcut::Save => {
                s.flash = now + 1.0;
                if !s.large() {
                    o.tell("To save it, drag a ring below to a folder", false, now, NOTE_S);
                }
                true
            }
            Shortcut::Copy | Shortcut::Cut => {
                let text = s.editor().selected();
                if text.is_empty() || what == Shortcut::Cut && !s.can_edit() {
                    false
                } else {
                    if what == Shortcut::Cut {
                        self.edit(id, |s| s.key(&Key::Delete));
                    }
                    self.copy_text(id, text);
                    true
                }
            }
            Shortcut::Paste if s.can_edit() => {
                let sheet = s.id;
                self.pen.waits.retain(|w| w.0 != id);
                self.pen.waits.push((id, sheet));
                self.pen.asks.push_back(id);
                true
            }
            Shortcut::Paste => false,
        };
        if done {
            self.pen.clip = None;
        }
        self.feel.push(if done { Feel::Click(hand) } else { Feel::Refuse(hand) });
    }

    // ---- the clipboard. What is on it is written into no log.

    fn copy_text(&mut self, id: u32, text: String) {
        let long = text.len() > DESKTOP_MOST;
        self.pen.own = Own { text: text.clone(), apart: long.then_some(None) };
        if long {
            self.pen.asks.push_back(LOOK);
            self.objects.get_mut(&id).unwrap().tell("Too long for other apps. You can still paste it in Halcyon", false, self.now, NOTE_S * 2.0);
        } else {
            self.copies = Some((id, text));
        }
    }

    /// Whether the desktop has taken it.
    pub(super) fn text_copied(&mut self, id: u32, ok: bool) {
        if ok {
            return;
        }
        self.pen.own.apart = Some(None);
        self.pen.asks.push_back(LOOK);
        if let Some(o) = self.objects.get_mut(&id) {
            o.tell("Only copied within Halcyon", false, self.now, NOTE_S);
        }
    }

    /// Somebody wants to know what the desktop has on its clipboard: to be answered with [`Self::pasted`].
    pub fn take_ask(&mut self) -> Option<u32> {
        self.pen.asks.pop_front()
    }

    /// The desktop's clipboard, or why there is none.
    pub fn pasted(&mut self, id: u32, found: Result<String, String>) {
        if id == LOOK {
            if let Some(apart) = &mut self.pen.own.apart {
                *apart = found.ok().map(|t| print(&t));
            }
            return;
        }
        let Some(i) = self.pen.waits.iter().position(|w| w.0 == id) else { return };
        let (_, sheet) = self.pen.waits.remove(i);
        let now = self.now;
        let Some(o) = self.objects.get_mut(&id).filter(|o| !o.busy && o.open_sheet().is_some_and(|s| s.id == sheet)) else { return };
        let own = &self.pen.own;
        let (text, note) = match found {
            // Ours is newer than what is there.
            Ok(t) if matches!(own.apart, Some(was) if was.is_none_or(|w| w == print(&t))) => (own.text.clone(), None),
            Ok(t) => (t, None),
            Err(e) if e.contains("TooLong") || e.contains("too long") => return o.tell("The clipboard is too long to paste (over 2 MB)", true, now, PROBLEM_S),
            Err(_) => {
                let first = !std::mem::replace(&mut self.pen.told, true);
                (own.text.clone(), first.then_some("Pasted the last text copied in Halcyon. Log out and in to paste from other apps"))
            }
        };
        let s = o.sheet_mut().unwrap();
        if text.is_empty() {
            return o.tell("Nothing to paste", false, now, NOTE_S);
        }
        if s.too_long(&text) {
            return o.tell("This would make the text longer than 2 MB", true, now, PROBLEM_S);
        }
        if let Some(note) = note {
            o.tell(note, false, now, PROBLEM_S);
        }
        self.edit(id, |s| s.paste(&text));
    }

    // ---- opening, closing and saving

    /// Opens the text of a file on a sheet of its own, or closes it; one that is only in memory gets large or small. That never asks: what isn't saved stays with the object.
    pub(super) fn toggle_text(&mut self, hand: usize, id: u32) {
        let Some(o) = self.objects.get_mut(&id).filter(|o| !o.busy) else { return };
        o.expanded = !o.expanded;
        (o.loading_text, o.note) = (None, None);
        let (open, memory) = (o.expanded, matches!(o.stuff, Stuff::Text(_)));
        if memory {
            if let Some(s) = o.sheet_mut() {
                s.resize(open);
            }
            self.drop_pen();
            if open {
                (self.writing, self.menu) = (Some(id), None);
            }
        } else if !open {
            if !o.text_dirty() && !o.saving_text {
                (o.editor, o.text_origin) = (None, None);
            }
            self.writing.take_if(|w| *w == id);
            self.drop_pen();
        } else if o.editor.is_none() {
            self.read_text(id, false);
        }
        self.reshape(id);
        self.feel.push(Feel::Click(hand));
        log::info!("[files] the text of object {id} is {}", if open { "open" } else { "closed" });
    }

    /// `adopt`: what is on the sheet was just written there, and stays.
    pub(super) fn read_text(&mut self, id: u32, adopt: bool) {
        let Some(o) = self.objects.get_mut(&id) else { return };
        let [path] = &o.files[..] else { return };
        self.jobs += 1;
        let (path, job, named) = (path.clone(), self.jobs, o.named_text());
        o.loading_text = Some(job);
        self.desk.run(After::OpenText { object: id, path: path.clone(), job, adopt }, move || {
            Did::TextOpened(if named || adopt || preview::is_small_text(&path) { text::disk::load(&path) } else { Err("There is no text in this file to show".into()) })
        });
    }

    pub(super) fn text_read(&mut self, id: u32, path: &Path, job: u64, adopt: bool, loaded: Result<(text::Editor, text::disk::Origin), String>) {
        let now = self.now;
        let Some(o) = self.objects.get_mut(&id).filter(|o| (o.expanded || o.editor.is_some()) && o.files.first().is_some_and(|f| f == path) && o.loading_text == Some(job)) else { return };
        o.loading_text = None;
        match (loaded, &mut o.editor) {
            (Ok((editor, origin)), Some(s)) if adopt => {
                let copy = s.snapshot();
                if copy.text == editor.text() {
                    s.saved(&copy);
                }
                o.text_origin = Some(origin);
            }
            (Ok((editor, origin)), old) => {
                match old {
                    Some(s) => s.replace(editor),
                    None => o.editor = Some(Box::new(Sheet::new(editor, true))),
                }
                o.text_origin = Some(origin);
            }
            (Err(why), old) => {
                o.expanded &= old.is_some();
                o.tell(&why, true, now, PROBLEM_S);
            }
        }
        self.reshape(id);
    }

    pub(super) fn save_text(&mut self, hand: usize, id: u32, anyway: bool) {
        let Some(o) = self.objects.get_mut(&id).filter(|o| !o.busy && o.can_save() && !o.saving_text) else { return self.feel.push(Feel::Refuse(hand)) };
        let (Some(origin), Some(s)) = (o.text_origin.clone(), o.editor.as_mut()) else { return };
        let copy = s.snapshot();
        o.saving_text = true;
        self.desk.run(After::SaveText { object: id }, move || {
            let result = text::disk::save(&origin, &copy.text, anyway);
            Did::TextSaved(copy, result)
        });
        self.feel.push(Feel::Click(hand));
    }

    pub(super) fn text_saved(&mut self, id: u32, copy: &text::Snapshot, result: Result<text::disk::Origin, text::disk::NotSaved>) {
        use text::disk::NotSaved;
        let now = self.now;
        let Some(o) = self.objects.get_mut(&id) else { return };
        o.saving_text = false;
        let Some(s) = o.editor.as_mut() else { return };
        match result {
            Ok(origin) => {
                s.saved(copy);
                o.text_origin = Some(origin);
                if !o.expanded && !o.text_dirty() {
                    (o.editor, o.text_origin) = (None, None);
                }
                self.look_up(id);
            }
            Err(why @ (NotSaved::Changed | NotSaved::Gone)) => {
                // What to do about it is asked on the sheet.
                s.conflict = Some(if why == NotSaved::Gone { Conflict::Gone } else { Conflict::Changed });
                o.expanded = true;
            }
            Err(why) => o.tell(&why.to_string(), true, now, PROBLEM_S),
        }
        self.reshape(id);
    }
}

#[cfg(test)]
mod tests;
