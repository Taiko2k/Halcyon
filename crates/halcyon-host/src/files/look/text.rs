//! The face of an open text (`sheet.rs`): a line with its name and buttons, the text, a bar to
//! scroll, and a line about it. The menu for copying lies over the text. The small size, for notes
//! and prompts, has only the text.

use glam::Vec2;
use halcyon_proto::display::{Border, Fill, Image, Primitive, Radii, Rect, Rgba, Shadow};

use super::super::object::EM;
use super::super::sheet::{Conflict, Sheet, cells};
use super::board::rounded;
use super::hex::Runs;
use super::{DARK, EDGE, INK, LIT, LIVE, Look, PALE, PX, SHEET_END, SHEET_TOP, WARN, WHITE, plate, vertical};

/// Where things are on a size of it, px.
pub struct Plan {
    pub size: Vec2,
    /// The first letter.
    grid: Vec2,
    cell: Vec2,
    letter: f32,
    /// Where a press writes: from, to.
    pub paper: [Vec2; 2],
    bar: Rect,
    /// How far beside the bar a press still takes it.
    near: f32,
}

const LARGE: Plan = Plan {
    size: Vec2::new(670.0, 470.0),
    grid: Vec2::new(22.0, 50.0),
    cell: Vec2::new(8.4, 21.0),
    letter: 14.0,
    paper: [Vec2::new(8.0, 46.0), Vec2::new(629.0, 430.0)],
    bar: Rect { x: 638.0, y: 50.0, w: 8.0, h: 378.0 },
    near: 9.0,
};
/// Its name is below the text, on the front sheet, like that of other objects.
const SMALL: Plan = Plan {
    size: Vec2::new(260.0, 210.0),
    grid: Vec2::new(13.0, 34.0),
    cell: Vec2::new(7.2, 16.0),
    letter: 12.0,
    paper: [Vec2::new(0.0, 30.0), Vec2::new(245.0, 179.0)],
    bar: Rect { x: 249.0, y: 34.0, w: 5.0, h: 122.0 },
    near: 4.0,
};

pub fn plan(large: bool) -> &'static Plan {
    if large { &LARGE } else { &SMALL }
}

const THUMB: f32 = 28.0;
const STRIP: Rect = Rect { x: 14.0, y: 431.0, w: 630.0, h: 34.0 };
const FOOT: f32 = 452.2;

impl Plan {
    /// From the centre in m, y up, to px from the upper left corner.
    pub fn px(&self, on: Vec2) -> Vec2 {
        Vec2::new(on.x, -on.y) / EM * PX + self.size * 0.5
    }

    /// The way back.
    #[cfg(test)]
    pub fn m(&self, px: Vec2) -> Vec2 {
        let p = px - self.size * 0.5;
        Vec2::new(p.x, -p.y) / PX * EM
    }

    /// The row in view and how far along it, cells.
    pub fn cell(&self, p: Vec2) -> (f32, f32) {
        ((p.y - self.grid.y) / self.cell.y, (p.x - self.grid.x) / self.cell.x)
    }

    /// The upper left corner of a cell.
    pub fn corner(&self, row: usize, column: usize) -> Vec2 {
        self.grid + Vec2::new(column as f32, row as f32) * self.cell
    }
}

/// The menu: with words on the large sheet, and only signs on the small one.
fn clip_size(large: bool) -> Vec2 {
    Vec2::new(if large { 342.0 } else { 8.0 + 4.0 * SIGN }, 38.0)
}

const SIGN: f32 = 42.0;

/// What of it a laser is on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum On {
    Paper,
    Bar,
    Undo,
    Redo,
    Save,
    Close,
    /// When something else has changed the file.
    Reload,
    Mine,
    Copy,
    Cut,
    Paste,
    All,
    /// Between those of the menu.
    Between,
}

const CLIPS: [(On, f32, &str, &str); 4] = [(On::Copy, 78.0, "file:copy", "Copy"), (On::Cut, 70.0, "file:cut", "Cut"), (On::Paste, 82.0, "file:paste", "Paste"), (On::All, 104.0, "file:select", "Select all")];

/// The upper left corner of the menu, for a press at `at`, with the selection from one row in view to another.
pub fn clip_place(large: bool, at: Vec2, selected: Option<(usize, usize)>) -> Vec2 {
    let (p, size) = (plan(large), clip_size(large));
    let x = (at.x - size.x * 0.5).clamp(p.paper[0].x + 6.0, p.paper[1].x - size.x);
    let row = p.cell(at).0.max(0.0) as usize;
    let above = |row: usize| Some(p.corner(row, 0).y - 8.0 - size.y).filter(|y| *y >= p.paper[0].y);
    let below = |row: usize| Some(p.corner(row + 1, 0).y + 8.0).filter(|y| *y + size.y <= p.paper[1].y);
    let y = selected.and_then(|(from, to)| above(from).or_else(|| below(to))).or_else(|| above(row)).or_else(|| below(row));
    Vec2::new(x, y.unwrap_or(p.paper[0].y))
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct RowFace {
    text: String,
    /// From and to a cell, and whether the end of the line is in it.
    selected: Option<(usize, usize, bool)>,
}

/// The menu that lies over the text.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ClipFace {
    pub at: Vec2,
    /// Copy, Cut and Paste do something.
    pub can: [bool; 3],
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hears {
    Listening,
    Transcribing,
}

#[derive(Clone, Debug, PartialEq)]
pub struct SheetFace {
    pub large: bool,
    columns: usize,
    view: usize,
    name: String,
    facts: String,
    /// It is a file, not only in memory.
    file: bool,
    unsaved: bool,
    can_edit: bool,
    why: Option<&'static str>,
    undo: bool,
    redo: bool,
    rows: Vec<RowFace>,
    /// Row in view and column.
    cursor: Option<(usize, usize)>,
    empty: bool,
    line: (usize, usize),
    /// The first row in view, and the last that can be.
    scroll: (usize, usize),
    conflict: Option<Conflict>,
    // From here on it is up to the hands.
    pub saving: bool,
    pub keys: bool,
    pub lit: Option<On>,
    /// A hand has the bar.
    pub pulled: bool,
    pub clip: Option<ClipFace>,
    pub hears: Option<Hears>,
    pub flash: bool,
}

impl SheetFace {
    pub fn new(s: &Sheet, name: &str, facts: Option<&str>) -> Self {
        let e = s.editor();
        let (row, column) = s.cell_of(e.cursor());
        let rows = (s.top()..s.top() + s.view()).map_while(|r| s.row(r)).map(|r| RowFace { text: s.row_text(r).into(), selected: s.selected_in(r) }).collect();
        Self {
            large: s.large(),
            columns: s.columns(),
            view: s.view(),
            name: name.into(),
            facts: facts.unwrap_or("Only in memory").into(),
            file: facts.is_some(),
            unsaved: facts.is_some() && e.unsaved(),
            can_edit: s.can_edit(),
            why: e.view_only().map(|v| v.why()),
            undo: e.can_undo(),
            redo: e.can_redo(),
            rows,
            cursor: row.checked_sub(s.top()).filter(|r| s.can_edit() && *r < s.view()).map(|r| (r, column.min(s.columns()))),
            empty: e.is_empty(),
            line: (e.cursor().line + 1, e.lines()),
            scroll: (s.top(), s.last_top()),
            conflict: s.conflict,
            saving: false,
            keys: false,
            lit: None,
            pulled: false,
            clip: None,
            hears: None,
            flash: false,
        }
    }

    fn tools(&self) -> impl Iterator<Item = (On, Rect)> + '_ {
        let edit = [(On::Undo, Rect::new(494.0, 9.0, 26.0, 26.0)), (On::Redo, Rect::new(528.0, 9.0, 26.0, 26.0))];
        let save = (On::Save, Rect::new(562.0, 9.0, 60.0, 26.0));
        let all = edit.into_iter().filter(|_| self.can_edit).chain(Some(save).filter(|_| self.unsaved)).chain([(On::Close, Rect::new(632.0, 9.0, 26.0, 26.0))]);
        all.filter(|_| self.large)
    }

    fn answers(&self) -> impl Iterator<Item = (On, Rect)> + '_ {
        let all = [(On::Reload, Rect::new(480.0, 435.0, 68.0, 26.0)), (On::Mine, Rect::new(554.0, 435.0, 86.0, 26.0))];
        all.into_iter().filter(|a| self.large && (self.conflict == Some(Conflict::Changed) || a.0 == On::Mine && self.conflict.is_some()))
    }

    fn clips(&self, at: Vec2) -> impl Iterator<Item = (usize, Rect)> + use<> {
        let large = self.large;
        let mut x = at.x + 4.0;
        (0..CLIPS.len()).map(move |i| {
            let r = Rect::new(x, at.y + 4.0, if large { CLIPS[i].1 } else { SIGN }, 30.0);
            x += r.w;
            (i, r)
        })
    }

    pub fn hit(&self, p: Vec2) -> Option<On> {
        let (plan, clip) = (plan(self.large), clip_size(self.large));
        let within = |r: Rect, more: f32| p.x >= r.x - more && p.x < r.right() + more && p.y >= r.y - more && p.y < r.bottom() + more;
        if let Some(c) = &self.clip
            && within(Rect::new(c.at.x, c.at.y, clip.x, clip.y), 0.0)
        {
            return Some(self.clips(c.at).find(|(_, r)| within(*r, 0.0)).map_or(On::Between, |(i, _)| CLIPS[i].0));
        }
        if let Some((on, _)) = self.tools().chain(self.answers()).find(|(_, r)| within(*r, 4.0)) {
            return Some(on);
        }
        if self.scroll.1 > 0 && within(plan.bar, plan.near) && p.y < plan.paper[1].y {
            return Some(On::Bar);
        }
        (p.cmpge(plan.paper[0]).all() && p.cmplt(plan.paper[1]).all()).then_some(On::Paper)
    }

    /// The middle of something on it.
    #[cfg(test)]
    pub fn center(&self, on: On) -> Option<Vec2> {
        let clip = self.clip.iter().flat_map(|c| self.clips(c.at)).map(|(i, r)| (CLIPS[i].0, r));
        let (_, r) = self.tools().chain(self.answers()).chain(clip).find(|(o, _)| *o == on)?;
        Some(Vec2::new(r.x + r.w * 0.5, r.y + r.h * 0.5))
    }

    /// The thumb of the bar: its upper end and length, px.
    pub fn thumb(&self) -> (f32, f32) {
        let (top, last) = self.scroll;
        let bar = plan(self.large).bar;
        let h = (bar.h * self.view as f32 / (last + self.view) as f32).max(THUMB);
        (bar.y + (bar.h - h) * top as f32 / last.max(1) as f32, h)
    }

    /// The first row in view with the upper end of the thumb there.
    pub fn row_at(&self, y: f32) -> usize {
        let bar = plan(self.large).bar;
        let room = bar.h - self.thumb().1;
        ((f64::from(((y - bar.y) / room).clamp(0.0, 1.0)) * self.scroll.1 as f64).round()) as usize
    }
}

fn icon(id: &str, x: f32, y: f32, size: f32, tint: Rgba) -> Primitive {
    Primitive::Image(Image { id: id.into(), rect: Rect::new(x, y, size, size), tint: Some(tint) })
}

impl Look {
    /// A row of letters that are all equally wide.
    #[allow(clippy::too_many_arguments)]
    fn letters(&mut self, text: &str, size: f32, step: f32, at: Vec2, columns: usize, runs: &mut Runs, out: &mut Vec<Primitive>) {
        for c in cells(text).take_while(|c| c.column < columns) {
            let (x, room) = (at.x + c.column as f32 * step, c.width as f32 * step);
            let mut letters = c.text.chars();
            match (letters.next(), letters.next()) {
                (Some(l), None) => drop(self.put(l, size, WHITE, x, at.y, room, runs)),
                // Made up of several.
                _ => drop(self.text(c.text, size, 400, WHITE, x, at.y, room + step, out)),
            }
        }
    }

    pub(super) fn open_text(&mut self, f: &SheetFace, sheet: Rect, out: &mut Vec<Primitive>) {
        let (x, y) = (sheet.x, sheet.y);
        let place = |r: Rect| Rect::new(x + r.x, y + r.y, r.w, r.h);
        let p = plan(f.large);
        out.push(plate(sheet, vertical(&[(0.0, SHEET_TOP.with_alpha(0.97)), (1.0, SHEET_END.with_alpha(0.98))]), 1.0, EDGE.with_alpha(0.18)));
        if f.large {
            self.head(f, x, y, out);
        }

        // The selection is behind the letters.
        for (i, row) in f.rows.iter().enumerate() {
            let Some((from, to, end)) = row.selected else { continue };
            let (a, b) = (p.corner(i, from.min(f.columns)), p.corner(i, to.min(f.columns)));
            out.push(rounded(Rect::new(x + a.x, y + a.y, b.x - a.x + if end { 6.0 } else { 0.0 }, p.cell.y), 2.0, LIT.with_alpha(0.3), None));
        }
        let mut runs = Runs::default();
        for (i, row) in f.rows.iter().enumerate() {
            let at = p.corner(i, 0) + Vec2::new(x, y + (p.cell.y - p.letter * 1.3) * 0.5);
            self.letters(&row.text, p.letter, p.cell.x, at, f.columns, &mut runs, out);
        }
        runs.draw(p.letter, out);
        if let Some((row, column)) = f.cursor {
            let at = p.corner(row, column);
            let color = if f.hears == Some(Hears::Listening) { WARN } else if f.keys { LIT } else { PALE.with_alpha(0.6) };
            out.push(rounded(Rect::new(x + at.x - 1.0, y + at.y + 1.0, 2.0, p.cell.y - 2.0), 1.0, color, None));
            if f.empty {
                let mut runs = Runs::default();
                let hint = "Type, or hold B and speak";
                for (k, c) in hint.chars().enumerate() {
                    self.put(c, p.letter, PALE.with_alpha(0.75), x + at.x + 8.0 + k as f32 * p.cell.x, y + at.y + (p.cell.y - p.letter * 1.3) * 0.5, p.cell.x, &mut runs);
                }
                runs.draw(p.letter, out);
            }
        }
        if f.scroll.1 > 0 {
            out.push(rounded(place(p.bar), p.bar.w * 0.5, WHITE.with_alpha(0.06), None));
            let (top, h) = f.thumb();
            let color = if f.pulled { LIT } else if f.lit == Some(On::Bar) { WHITE } else { WHITE.with_alpha(0.38) };
            out.push(rounded(place(Rect::new(p.bar.x, top, p.bar.w, h)), p.bar.w * 0.5, color, None));
        }
        if f.large {
            self.foot(f, x, y, out);
        }
        if let Some(c) = &f.clip {
            self.clip(f, c, x, y, out);
        }
    }

    fn head(&mut self, f: &SheetFace, x: f32, y: f32, out: &mut Vec<Primitive>) {
        let first = f.tools().map(|t| t.1.x).fold(LARGE.size.x, f32::min);
        let facts = self.width(&f.facts, 11.0, 500);
        let more = facts + 9.0 + if f.unsaved { 70.0 } else { 0.0 };
        let mut at = x + 22.0;
        at += self.text(&f.name, 14.5, 700, WHITE, at, y + 13.5, first - 22.0 - 16.0 - more, out) + 9.0;
        self.text(&f.facts, 11.0, 500, PALE, at, y + 16.8, facts + 2.0, out);
        if f.unsaved {
            at += facts + 12.0;
            out.push(rounded(Rect::new(at, y + 21.5, 6.0, 6.0), 3.0, LIVE, None));
            self.text("Unsaved", 11.0, 600, LILAC, at + 11.0, y + 16.8, 60.0, out);
        }
        for (on, r) in f.tools() {
            let lit = f.lit == Some(on);
            let r = Rect::new(x + r.x, y + r.y, r.w, r.h);
            if on == On::Save {
                let k = if f.saving { 0.5 } else { 1.0 };
                out.push(rounded(r, 8.0, if lit { LIT } else { LIVE }.with_alpha(k), None));
                self.centered("Save", 12.5, 700, INK, r.x, r.y + 4.8, r.w, out);
                continue;
            }
            let (id, works) = match on {
                On::Undo => ("file:turn-left", f.undo),
                On::Redo => ("file:turn-right", f.redo),
                _ => ("file:shrink", true),
            };
            if lit && works {
                out.push(rounded(r, 7.0, LIT.with_alpha(0.2), None));
            }
            out.push(icon(id, r.x + 5.0, r.y + 5.0, 16.0, if !works { PALE.with_alpha(0.24) } else if lit { LIT } else { PALE }));
        }
        out.push(rounded(Rect::new(x + 22.0, y + 43.0, LARGE.size.x - 44.0, 1.0), 0.0, WHITE.with_alpha(0.08), None));
    }

    fn foot(&mut self, f: &SheetFace, x: f32, y: f32, out: &mut Vec<Primitive>) {
        if let Some(c) = f.conflict {
            let r = Rect::new(x + STRIP.x, y + STRIP.y, STRIP.w, STRIP.h);
            out.push(rounded(r, 9.0, WARN.with_alpha(0.1), Some((1.0, WARN.with_alpha(0.55)))));
            out.push(icon("file:alert", x + 23.0, y + 440.0, 16.0, WARN));
            let says = if c == Conflict::Changed { "Something else changed this file. Reload drops your edits." } else { "This file isn't there any more" };
            self.text(says, 11.5, 600, WHITE, x + 47.0, y + 440.5, 420.0, out);
            for (on, r) in f.answers() {
                let (r, lit) = (Rect::new(x + r.x, y + r.y, r.w, r.h), f.lit == Some(on));
                let (label, ink) = match (on, c) {
                    (On::Reload, _) => ("Reload", WHITE),
                    (_, Conflict::Gone) => ("Save it again", INK),
                    _ => ("Save mine", INK),
                };
                let (fill, edge) = if on == On::Reload { (if lit { LIT.with_alpha(0.2) } else { WHITE.with_alpha(0.07) }, Some((1.0, EDGE.with_alpha(0.35)))) } else { (if lit { LIT } else { WARN }, None) };
                out.push(rounded(r, 8.0, fill, edge));
                self.centered(label, 11.5, 700, ink, r.x, r.y + 5.5, r.w, out);
            }
            return;
        }
        let (sign, says, color, weight) = match (f.hears, f.why) {
            (Some(Hears::Listening), _) => (Some("file:mic"), "Listening. It goes in at the cursor".into(), WARN, 600),
            (Some(Hears::Transcribing), _) => (Some("file:mic"), "Writing down what you said".into(), PALE, 600),
            (_, Some(why)) => (Some("file:lock"), why.into(), PALE, 500),
            _ if !f.file => (None, "To save it, drag a ring below to a folder".to_string(), if f.flash { LIT } else { PALE }, 500),
            _ => (None, format!("Line {} of {}", f.line.0, f.line.1), PALE, 500),
        };
        let size = if sign.is_some() { 11.5 } else { 11.0 };
        if let Some(id) = sign {
            out.push(icon(id, x + 21.0, y + 440.0, 16.0, color));
        }
        self.text(&says, size, weight, color, x + if sign.is_some() { 43.0 } else { 22.0 }, y + FOOT - size, 560.0, out);
    }

    fn clip(&mut self, f: &SheetFace, c: &ClipFace, x: f32, y: f32, out: &mut Vec<Primitive>) {
        let size = clip_size(f.large);
        let plate = Rect::new(x + c.at.x, y + c.at.y, size.x, size.y);
        out.push(Primitive::Rect {
            rect: plate,
            radii: Radii::all(10.0),
            fill: Fill::Solid(Rgba::new(35, 35, 39, 255)),
            border: Some(Border { width: 1.0, color: EDGE.with_alpha(0.47) }),
            shadow: Some(Shadow { offset: [0.0, 4.0], blur: 16.0, spread: 0.0, color: DARK.with_alpha(0.75) }),
        });
        for (i, r) in f.clips(c.at) {
            let (on, _, id, label) = CLIPS[i];
            let works = c.can.get(i).copied().unwrap_or(true);
            let lit = works && f.lit == Some(on);
            let r = Rect::new(x + r.x, y + r.y, r.w, r.h);
            if i > 0 {
                out.push(rounded(Rect::new(r.x - 0.5, r.y + 7.0, 1.0, 16.0), 0.0, WHITE.with_alpha(0.12), None));
            }
            if lit {
                out.push(rounded(r, 7.0, LIT.with_alpha(0.16), None));
            }
            let k = if works { 1.0 } else { 0.24 };
            let used = if f.large { self.width(label, 12.5, 600) } else { -7.0 };
            let left = r.x + (r.w - used - 23.0) * 0.5;
            out.push(icon(id, left, r.y + 7.0, 16.0, if lit { LIT } else { PALE.with_alpha(k) }));
            if f.large {
                self.text(label, 12.5, 600, WHITE.with_alpha(k), left + 23.0, r.y + 6.8, used + 2.0, out);
            }
        }
    }
}

const LILAC: Rgba = Rgba::new(203, 181, 251, 255);
