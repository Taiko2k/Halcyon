//! What is on a record that is held: the leaf of smoked glass that opens at the sleeve's right
//! edge, with a row for each track.

use std::sync::Arc;

use glam::Vec2;
use halcyon_proto::display::{DisplayList, Fill, GlyphRun, Image, Primitive, Radii, Rect, Rgba, Stop};

use super::board::rounded;
use super::records::time;
use super::{EDGE, EM, ERROR, LIT, LIT_PALE, LIVE, Look, PALE, PX, RADIUS, WHITE, disc, vertical};

const WIDTH: f32 = 312.0;
/// The album's title and artist.
const HEAD: f32 = 50.0;
const ROW: f32 = 28.0;
/// Above and below the rows, if there are more: a laser on it scrolls them.
const STRIP: f32 = 20.0;
/// So many rows are all shown; of more, so many.
const ALL: usize = 11;
pub const SHOWN: usize = 10;
/// While there are no rows.
const EMPTY: f32 = 202.0;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Line {
    Song {
        number: String,
        title: String,
        /// If it isn't the album's.
        artist: Option<String>,
        /// s; 0 if it isn't known.
        length: u32,
        track: i64,
    },
    Disc(u32),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Songs {
    Waiting,
    Failed,
    Here(Arc<Vec<Line>>),
}

/// What of it a laser is on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum On {
    Line(usize),
    /// The strip that scrolls, and that down.
    Strip(bool),
    Blank,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Tracks {
    pub title: String,
    pub artist: String,
    pub songs: Songs,
    /// The first row in view.
    pub first: usize,
    pub on: Option<On>,
    /// The one that the laser is on was just pressed.
    pub pressed: bool,
    /// The track that Tauon has, and whether it plays or pauses.
    pub now: Option<(i64, bool)>,
    /// Asked for, and refused.
    pub waits: Option<i64>,
    pub refused: Option<i64>,
}

impl Songs {
    fn count(&self) -> usize {
        if let Self::Here(l) = self { l.len() } else { 0 }
    }

    /// Not all of them fit.
    pub fn scrolls(&self) -> bool {
        self.count() > ALL
    }

    /// The last row that can be the first in view.
    pub fn last_first(&self) -> usize {
        if self.scrolls() { self.count() - SHOWN } else { 0 }
    }

    pub fn size(&self) -> Vec2 {
        Vec2::new(WIDTH, match self {
            Self::Here(_) if self.scrolls() => HEAD + 2.0 * STRIP + SHOWN as f32 * ROW,
            Self::Here(l) => HEAD + 12.0 + l.len() as f32 * ROW,
            _ => EMPTY,
        })
    }

    pub fn size_m(&self) -> Vec2 {
        self.size() / PX * EM
    }

    fn top(&self) -> f32 {
        HEAD + if self.scrolls() { STRIP } else { 5.0 }
    }

    /// What is at a point, given from the centre in m, y up. None: it is beside it.
    pub fn at(&self, first: usize, at: Vec2) -> Option<On> {
        let size = self.size();
        let p = Vec2::new(at.x, -at.y) / EM * PX + size * 0.5;
        if p.cmplt(Vec2::ZERO).any() || p.cmpgt(size).any() {
            return None;
        }
        let Self::Here(lines) = self else { return Some(On::Blank) };
        let row = (p.y - self.top()) / ROW;
        if self.scrolls() && p.y >= HEAD && !(0.0..SHOWN as f32).contains(&row) {
            return Some(On::Strip(row > 0.0));
        }
        let i = first + row.max(0.0) as usize;
        Some(if row >= 0.0 && matches!(lines.get(i), Some(Line::Song { .. })) { On::Line(i) } else { On::Blank })
    }

    /// The middle of a row or a strip, like the point of [`Self::at`].
    #[cfg(test)]
    pub fn center(&self, first: usize, on: On) -> Vec2 {
        let y = match on {
            On::Line(i) => self.top() + ((i - first) as f32 + 0.5) * ROW,
            On::Strip(down) => if down { self.size().y - STRIP * 0.5 } else { HEAD + STRIP * 0.5 },
            On::Blank => HEAD * 0.5,
        };
        Vec2::new(0.0, self.size().y * 0.5 - y) / PX * EM
    }
}

fn icon(id: &str, x: f32, y: f32, color: Rgba) -> Primitive {
    Primitive::Image(Image { id: id.into(), rect: Rect::new(x - 6.5, y - 6.5, 13.0, 13.0), tint: Some(color) })
}

fn across(stops: &[(f32, f32)], to: [f32; 2]) -> Fill {
    Fill::Linear { from: [0.0, 0.0], to, stops: stops.iter().map(|&(at, a)| Stop { at, color: WHITE.with_alpha(a) }).collect() }
}

impl Look {
    /// Digits that are all as wide, up to a right edge. How wide it is.
    fn digits_to(&mut self, text: &str, color: Rgba, right: f32, y: f32, out: &mut Vec<Primitive>) -> f32 {
        const SIZE: f32 = 11.5;
        let (runs, width) = self.lay_out(text, SIZE, 500, 90.0, true);
        let (x, y) = (right - *width, y - 1.014 * SIZE);
        out.extend(runs.iter().map(|run| Primitive::Text(GlyphRun { origin: [run.origin[0] + x, run.origin[1] + y], color, ..run.clone() })));
        *width
    }

    fn warning(&mut self, x: f32, y: f32, r: f32, out: &mut Vec<Primitive>) {
        out.push(super::board::rounded(Rect::new(x - r, y - r, 2.0 * r, 2.0 * r), r, ERROR.with_alpha(0.08), Some((r * 0.16, ERROR))));
        out.push(rounded(Rect::new(x - r * 0.1, y - r * 0.5, r * 0.2, r * 0.58), r * 0.1, ERROR, None));
        out.push(disc(x, y + r * 0.42, r * 0.13, ERROR, None, None));
    }

    pub fn tracks(&mut self, t: &Tracks) -> DisplayList {
        let size = t.songs.size();
        let mut list = DisplayList::new([size.x, size.y], 2.0);
        let out = &mut list.prims;
        // The pane: only a little of what is behind shows. The light is cut off along a diagonal.
        let (all, r) = (Rect::new(0.0, 0.0, size.x, size.y), Radii::all(RADIUS * PX));
        let glass = vertical(&[(0.0, Rgba::new(35, 35, 39, 255).with_alpha(0.95)), (0.3, Rgba::new(20, 20, 22, 255).with_alpha(0.955)), (1.0, Rgba::new(10, 10, 11, 255).with_alpha(0.96))]);
        out.push(Primitive::Rect { rect: all, radii: r, fill: glass, border: None, shadow: None });
        let sheen = across(&[(0.0, 0.07), (0.42, 0.03), (0.425, 0.008), (1.0, 0.0)], [0.62, if size.y <= 200.0 { 1.0 } else { 0.5 }]);
        let edge = halcyon_proto::display::Border { width: 1.0, color: EDGE.with_alpha(0.34) };
        out.push(Primitive::Rect { rect: all, radii: r, fill: sheen, border: Some(edge), shadow: None });
        let bright = across(&[(0.0, 0.85), (0.5, 0.40), (1.0, 0.08)], [1.0, 0.0]);
        out.push(Primitive::Rect { rect: Rect::new(14.0, 0.2, 284.0, 1.2), radii: Radii::all(0.6), fill: bright, border: None, shadow: None });

        self.on_line(&t.title, 14.5, 700, WHITE, 14.0, 22.5, 284.0, out);
        let note = match &t.songs {
            Songs::Here(l) => {
                let lengths: Vec<u32> = l.iter().filter_map(|l| if let Line::Song { length, .. } = l { Some(*length) } else { None }).collect();
                if t.songs.scrolls() { format!("{} tracks", lengths.len()) } else if lengths.contains(&0) { String::new() } else { time(lengths.iter().sum::<u32>() as f32) }
            }
            _ => String::new(),
        };
        let wide = self.digits_to(&note, EDGE, 298.0, 40.0, out);
        self.on_line(&t.artist, 12.0, 500, EDGE, 14.0, 40.0, 274.0 - wide, out);
        out.push(rounded(Rect::new(14.0, HEAD - 1.0, 284.0, 1.0), 0.0, EDGE.with_alpha(0.16), None));

        match &t.songs {
            Songs::Waiting => {
                for (k, (wide, a)) in [(150.0, 1.0), (96.0, 0.85), (188.0, 0.7), (120.0, 0.5), (166.0, 0.3)].into_iter().enumerate() {
                    let y = t.songs.top() + (k as f32 + 0.5) * ROW - 4.0;
                    for (x, w, white) in [(24.0, 9.0, 0.10), (44.0, wide, 0.13), (272.0, 24.0, 0.08)] {
                        out.push(rounded(Rect::new(x, y, w, 8.0), 4.0, WHITE.with_alpha(white * a), None));
                    }
                }
            }
            Songs::Failed => {
                self.warning(WIDTH * 0.5, 101.0, 11.0, out);
                self.centered("Tauon didn’t send the tracks", 13.0, 600, WHITE, 14.0, 136.0 - 13.2, 284.0, out);
                self.centered("Your trigger still plays the album", 11.5, 500, PALE, 14.0, 154.0 - 11.7, 284.0, out);
            }
            Songs::Here(lines) => {
                let shown = if t.songs.scrolls() { SHOWN } else { ALL };
                for (k, line) in lines.iter().skip(t.first).take(shown).enumerate() {
                    self.track(t, t.first + k, line, t.songs.top() + k as f32 * ROW, out);
                }
                if t.songs.scrolls() {
                    for (down, more) in [(false, t.first > 0), (true, t.first < t.songs.last_first())] {
                        let top = if down { size.y - STRIP } else { HEAD };
                        if t.on == Some(On::Strip(down)) {
                            out.push(rounded(Rect::new(7.0, top + 1.5, 298.0, 17.0), 7.0, LIT.with_alpha(0.09), None));
                        }
                        let (y, up) = (top + STRIP * 0.5, if down { -1.6 } else { 1.6 });
                        for side in [-5.0, 5.0] {
                            out.push(Primitive::Line { from: [156.0, y - up], to: [156.0 + side, y + up], width: 1.6, color: if more { LIT } else { EDGE.with_alpha(0.22) } });
                        }
                    }
                    let (top, high) = (HEAD + STRIP, SHOWN as f32 * ROW);
                    let part = high / lines.len() as f32;
                    out.push(rounded(Rect::new(306.5, top, 2.5, high), 1.25, EDGE.with_alpha(0.14), None));
                    out.push(rounded(Rect::new(306.5, top + part * t.first as f32, 2.5, part * SHOWN as f32), 1.25, PALE.with_alpha(0.75), None));
                }
            }
        }
        list.font_table_hash = Some(self.fonts.table_info().hash);
        list
    }

    fn track(&mut self, t: &Tracks, i: usize, line: &Line, y: f32, out: &mut Vec<Primitive>) {
        let (middle, base) = (y + ROW * 0.5, y + 18.7);
        let (number, title, artist, length, track) = match line {
            Line::Song { number, title, artist, length, track } => (number, title, artist, *length, *track),
            Line::Disc(n) => {
                let used = self.on_line(&format!("Disc {n}"), 11.0, 700, PALE, 14.0, base, 60.0, out);
                let x = 14.0 + used + 10.0;
                return out.push(rounded(Rect::new(x, middle - 0.5, 296.0 - x, 1.0), 0.0, EDGE.with_alpha(0.16), None));
            }
        };
        let field = Rect::new(7.0, y + 1.0, 298.0, 26.0);
        if t.refused == Some(track) {
            out.push(rounded(field, 7.0, ERROR.with_alpha(0.10), Some((1.4, ERROR.with_alpha(0.8)))));
            self.warning(27.0, middle, 6.5, out);
            self.on_line("Tauon didn’t play it", 13.0, 600, ERROR, 44.0, base, 240.0, out);
            return;
        }
        let now = t.now.filter(|n| n.0 == track).map(|n| n.1);
        let lit = t.on == Some(On::Line(i));
        if let Some(playing) = now {
            out.push(rounded(field, 7.0, LIVE.with_alpha(if playing { 0.10 } else { 0.045 }), None));
        }
        if lit {
            let (fill, edge) = if t.pressed { (0.20, 2.0) } else { (0.09, 1.4) };
            out.push(rounded(field, 7.0, LIT.with_alpha(fill), Some((edge, LIT))));
        }
        match now {
            _ if t.waits == Some(track) => out.push(disc(27.0, middle, 5.5, LIVE.with_alpha(0.0), Some(halcyon_proto::display::Border { width: 1.8, color: LIVE }), None)),
            // What a press does.
            _ if lit => out.push(icon(if now == Some(true) { "file:pause" } else { "file:play" }, 27.0, middle, LIT)),
            Some(true) => {
                for (x, h) in [(21.0, 7.0), (25.4, 12.0), (29.8, 5.0)] {
                    out.push(rounded(Rect::new(x, middle + 6.0 - h, 3.0, h), 1.0, LIVE, None));
                }
            }
            Some(false) => out.push(icon("file:pause", 27.0, middle, LIVE)),
            None => drop(self.digits_to(number, PALE, 33.0, base, out)),
        }
        let used = if length > 0 { self.digits_to(&time(length as f32), if lit { LIT_PALE } else if now == Some(true) { EDGE } else { PALE }, 296.0, base, out) + 10.0 } else { 0.0 };
        let (room, weight) = (252.0 - used, if now.is_some() { 700 } else { 600 });
        let wide = self.width(title, 13.0, weight);
        let for_title = if artist.is_some() && wide + 58.0 > room { wide.min(room * 0.62) } else { room };
        let wide = self.on_line(title, 13.0, weight, if lit { LIT_PALE } else { WHITE }, 44.0, base, for_title, out);
        if let Some(a) = artist {
            self.on_line(a, 11.5, 500, PALE, 44.0 + wide + 8.0, base, room - wide - 8.0, out);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    pub fn songs(n: usize) -> Songs {
        Songs::Here(Arc::new((0..n).map(|i| Line::Song { number: (i + 1).to_string(), title: format!("A track with quite a long name, number {i}"), artist: (i % 3 == 1).then(|| "Somebody else with a long name".into()), length: if i == 2 { 0 } else { 187 + i as u32 }, track: i as i64 }).collect()))
    }

    #[test]
    fn rows_and_strips_are_where_they_show_and_texts_fit() {
        for (n, first, high) in [(1, 0, 90.0), (11, 0, 370.0), (12, 0, 370.0), (42, 32, 370.0)] {
            let s = songs(n);
            assert_eq!(s.size().y, high, "{n}");
            let strips = s.scrolls().then_some([On::Strip(false), On::Strip(true)]).into_iter().flatten();
            for on in (first..n.min(first + SHOWN)).map(On::Line).chain(strips).chain([On::Blank]) {
                assert_eq!(s.at(first, s.center(first, on)), Some(on));
            }
            assert_eq!(s.at(first, Vec2::new(0.2, 0.0)), None);
            let t = Tracks { title: "An album with a name that is far too long for this".into(), artist: "An artist with a name that is too long for it as well".into(), songs: s, first, on: Some(On::Line(first)), pressed: false, now: Some((first as i64 + 1, true)), waits: None, refused: Some(first as i64 + 3) };
            let list = Look::new().tracks(&t);
            crate::panels::module_panels::validate(&list, halcyon_ui::Fonts::embedded().table_info().hash).unwrap();
            for p in &list.prims {
                if let Primitive::Text(run) = p {
                    assert!(run.origin[0] + run.glyphs.last().map_or(0.0, |g| g.x) < 298.0, "{n}");
                }
            }
        }
        assert_eq!(Songs::Failed.at(0, Vec2::ZERO), Some(On::Blank));
    }
}
