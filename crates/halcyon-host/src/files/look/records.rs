//! The face of the Tauon gizmo: what plays, with its cover and the controls, and below that what
//! summons records. Before Tauon answers it says what is missing.

use glam::Vec2;
use halcyon_proto::display::{Border, Fill, Image, Primitive, Radii, Rect, Rgba};

use super::super::record_player::Player;
use super::board::rounded;
use super::{EDGE, INK, LIT, LIVE, Look, PALE, SHEET_END, SHEET_TOP, WHITE, disc, plate, vertical};
use crate::records::tauon::Link;

const WIDTH: f32 = 340.0;
const PAD: f32 = 18.0;
const FAINT: Rgba = Rgba::new(145, 141, 153, 255);
const BUTTON: Rgba = Rgba::new(33, 32, 35, 255);
const TRACK: Rgba = Rgba::new(63, 61, 69, 255);
const COVER: Rect = Rect { x: PAD, y: 18.0, w: 102.0, h: 102.0 };
const BAR: Rect = Rect { x: PAD, y: 139.0, w: 304.0, h: 5.0 };

/// What a press on it does. Their numbers are those of the buttons.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Press {
    Back,
    Toggle,
    Next,
    Summon(usize),
    /// All go, or no more come.
    Clear,
    /// All go into rings around the user, or down again.
    Circle,
    Open,
    /// The list of playlists.
    Playlist,
    /// To this percent of the track.
    Seek(u8),
}

pub const SEEK: usize = 100;
const ALL: [Press; 11] = [Press::Back, Press::Toggle, Press::Next, Press::Summon(1), Press::Summon(5), Press::Summon(100), Press::Clear, Press::Open, Press::Playlist, Press::Summon(1000), Press::Circle];

impl Press {
    pub fn from_button(i: usize) -> Option<Self> {
        if let Some(p) = i.checked_sub(SEEK) { (p <= 100).then_some(Self::Seek(p as u8)) } else { ALL.get(i).copied() }
    }

    pub fn button(self) -> usize {
        if let Self::Seek(p) = self { SEEK + usize::from(p) } else { ALL.iter().position(|a| *a == self).unwrap_or(0) }
    }

    fn place(self) -> Rect {
        let round = |x: f32, r: f32| Rect::new(x - r, 103.0 - r, 2.0 * r, 2.0 * r);
        match self {
            Self::Back => round(153.0, 19.0),
            Self::Toggle => round(201.0, 23.0),
            Self::Next => round(249.0, 19.0),
            Self::Summon(1) => Rect::new(18.0, 252.0, 62.0, 32.0),
            Self::Summon(5) => Rect::new(88.0, 252.0, 62.0, 32.0),
            Self::Summon(100) => Rect::new(158.0, 252.0, 74.0, 32.0),
            Self::Summon(_) => Rect::new(240.0, 252.0, 82.0, 32.0),
            Self::Clear => Rect::new(256.0, 218.0, 66.0, 26.0),
            Self::Circle => Rect::new(190.0, 218.0, 60.0, 26.0),
            Self::Open => Rect::new(PAD, 100.0, 304.0, 34.0),
            Self::Playlist => Rect::new(PAD, 183.0, 304.0, 30.0),
            Self::Seek(_) => Rect::new(BAR.x, 131.0, BAR.w, 21.0),
        }
    }
}

pub(super) fn time(s: f32) -> String {
    let s = s.max(0.0) as u32;
    if s >= 3600 { format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60) } else { format!("{}:{:02}", s / 60, s % 60) }
}

fn records(n: usize) -> String {
    format!("{n} {}", if n == 1 { "record" } else { "records" })
}

impl Player {
    pub fn size(&self) -> Vec2 {
        Vec2::new(WIDTH, match &self.shown.link {
            Link::Here(_) => 302.0,
            Link::Looking => 74.0,
            Link::Silent(Some(_)) => 152.0,
            Link::Silent(None) | Link::Missing => 104.0,
        })
    }

    /// Something can still come, or something is there.
    fn clears(&self) -> bool {
        self.stops() || self.shown.there > 0
    }

    pub fn stops(&self) -> bool {
        self.shown.waiting > 0 || self.shown.drawing
    }

    fn has(&self, p: Press) -> bool {
        match (&self.shown.link, p) {
            (Link::Here(_), Press::Clear) => self.clears(),
            (Link::Here(_), Press::Circle) => self.shown.there > 0,
            (Link::Here(n), Press::Seek(_)) => n.length > 0.0 && (n.playing || n.paused),
            (Link::Here(_), p) => p != Press::Open,
            (Link::Silent(Some(_)), p) => p == Press::Open,
            _ => false,
        }
    }

    /// `p`: px from the upper left corner.
    pub fn button_at(&self, p: Vec2) -> Option<usize> {
        let part = ((p.x - BAR.x) / BAR.w * 100.0).round().clamp(0.0, 100.0) as u8;
        let on = |r: Rect| p.x >= r.x && p.x < r.right() && p.y >= r.y && p.y < r.bottom();
        ALL.into_iter().chain([Press::Seek(part)]).find(|b| self.has(*b) && on(b.place())).map(Press::button)
    }

    pub fn button_center(&self, i: usize) -> Option<Vec2> {
        let b = Press::from_button(i).filter(|b| self.has(*b))?;
        let r = b.place();
        let x = if let Press::Seek(p) = b { f32::from(p) / 100.0 } else { 0.5 };
        Some(Vec2::new(r.x + r.w * x, r.y + r.h * 0.5))
    }
}

fn icon(id: &str, x: f32, y: f32, size: f32, color: Rgba) -> Primitive {
    Primitive::Image(Image { id: id.into(), rect: Rect::new(x - size * 0.5, y - size * 0.5, size, size), tint: Some(color) })
}

impl Look {
    pub(in crate::files) fn records(&mut self, p: &Player, lit: Option<usize>, origin: Vec2, out: &mut Vec<Primitive>) {
        let (ox, oy) = (origin.x, origin.y);
        let size = p.size();
        out.push(plate(Rect::new(ox, oy, size.x, size.y), vertical(&[(0.0, SHEET_TOP.with_alpha(0.97)), (1.0, SHEET_END.with_alpha(0.985))]), 1.0, LIVE.with_alpha(0.26)));
        let lit = lit.and_then(Press::from_button).filter(|b| p.has(*b));
        let now = match &p.shown.link {
            Link::Here(n) => n,
            other => return self.records_away(other, lit, origin, out),
        };

        // What plays.
        let cover = Rect::new(ox + COVER.x, oy + COVER.y, COVER.w, COVER.h);
        let there = now.playing || now.paused;
        out.push(rounded(cover, 8.0, SHEET_END, Some((1.0, EDGE.with_alpha(0.16)))));
        match &p.cover {
            Some(id) if there => out.push(Primitive::Image(Image { id: id.clone(), rect: cover, tint: None })),
            _ => out.push(icon("file:records-large", cover.x + 51.0, cover.y + 51.0, 48.0, FAINT)),
        }
        let (x, room) = (ox + 136.0, 186.0);
        if there {
            let title = if now.title.is_empty() { "Untitled" } else { &now.title };
            self.on_line(title, 16.5, 700, WHITE, x, oy + 35.0, room, out);
            self.on_line(&now.artist, 13.0, 500, PALE, x, oy + 54.0, room, out);
            self.on_line(&now.album, 13.0, 500, FAINT, x, oy + 71.0, room, out);
        } else {
            self.on_line("Nothing playing", 16.5, 700, WHITE, x, oy + 40.0, room, out);
            self.on_line("Play a record, or press play", 13.0, 500, PALE, x, oy + 60.0, room, out);
        }
        for (b, id, d) in [(Press::Back, "file:track-back", 24.0), (Press::Next, "file:track-next", 24.0)] {
            let r = b.place();
            let (cx, cy) = (ox + r.x + r.w * 0.5, oy + r.y + r.h * 0.5);
            if lit == Some(b) {
                out.push(disc(cx, cy, r.w * 0.5, LIT.with_alpha(0.13), Some(Border { width: 1.6, color: LIT }), None));
            }
            out.push(icon(id, cx, cy, d, if there { WHITE } else { FAINT }));
        }
        let r = Press::Toggle.place();
        let (cx, cy) = (ox + r.x + r.w * 0.5, oy + r.y + r.h * 0.5);
        out.push(disc(cx, cy, 21.0, LIVE, (lit == Some(Press::Toggle)).then_some(Border { width: 2.4, color: LIT }), None));
        out.push(icon(if now.playing { "file:pause" } else { "file:play" }, cx, cy, 22.0, INK));

        // Where in the track.
        let bar = Rect::new(ox + BAR.x, oy + BAR.y, BAR.w, BAR.h);
        out.push(rounded(bar, 2.5, TRACK, None));
        if there && now.length > 0.0 {
            let part = (now.at / now.length).clamp(0.0, 1.0);
            out.push(rounded(Rect::new(bar.x, bar.y, (bar.w * part).max(5.0), bar.h), 2.5, WHITE, None));
            let aimed = if let Some(Press::Seek(s)) = lit { Some(f32::from(s) / 100.0) } else { None };
            out.push(disc(bar.x + bar.w * part, bar.y + 2.5, 5.0, WHITE, None, None));
            if let Some(a) = aimed {
                out.push(disc(bar.x + bar.w * a, bar.y + 2.5, 7.0, LIT, None, None));
            }
            // Where a press would go, instead of where it is.
            let at = aimed.map_or(now.at, |a| a * now.length);
            self.on_line(&time(at), 12.0, 500, if aimed.is_some() { LIT } else { FAINT }, bar.x, oy + 162.0, 80.0, out);
            let end = time(now.length);
            let wide = self.width(&end, 12.0, 500);
            self.on_line(&end, 12.0, 500, FAINT, bar.x + bar.w - wide, oy + 162.0, 80.0, out);
        }

        // Where they come from: a click opens the list.
        let r = Press::Playlist.place();
        let r = Rect::new(ox + r.x, oy + r.y, r.w, r.h);
        let on = lit == Some(Press::Playlist);
        out.push(rounded(r, 8.0, if on { LIT.with_alpha(0.13) } else { SHEET_END }, Some(if on { (1.6, LIT) } else { (1.0, EDGE.with_alpha(0.20)) })));
        self.on_line("From", 12.5, 500, FAINT, r.x + 12.0, r.y + 19.5, 40.0, out);
        self.on_line(p.playlist.as_deref().unwrap_or("All playlists"), 13.0, 600, WHITE, r.x + 50.0, r.y + 19.5, 222.0, out);
        out.push(icon("file:more", r.right() - 17.0, r.y + 15.0, 14.0, PALE));

        // The records.
        out.push(Primitive::Rect { rect: Rect::new(ox + 1.0, oy + 173.0, WIDTH - 2.0, 1.0), radii: Radii::all(0.0), fill: Fill::Solid(EDGE.with_alpha(0.14)), border: None, shadow: None });
        let (line, color) = match &p.shown {
            s if s.problem.is_some() => (s.problem.clone().unwrap_or_default(), super::ERROR),
            s if s.waiting > 0 => (format!("Summoning, {} to go", s.waiting), LIVE),
            s if s.drawing => ("Choosing albums".into(), LIVE),
            s if s.there > 0 => (format!("{} here", records(s.there)), PALE),
            _ => ("Random albums, as records".into(), PALE),
        };
        self.on_line(&line, 13.5, 600, color, ox + PAD, oy + 236.0, if p.has(Press::Circle) { 166.0 } else if p.clears() { 228.0 } else { 304.0 }, out);
        if p.has(Press::Circle) {
            self.record_button(Press::Circle, if p.shown.loose > 0 { "Circle" } else { "Drop" }, 12.5, 600, false, lit, origin, out);
        }
        if p.clears() {
            self.record_button(Press::Clear, if p.stops() { "Stop" } else { "Clear all" }, 12.5, 600, false, lit, origin, out);
        }
        for n in [1, 5, 100, 1000] {
            self.record_button(Press::Summon(n), &format!("Summon {n}"), 10.5, 700, false, lit, origin, out);
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn record_button(&mut self, b: Press, label: &str, size: f32, weight: u16, main: bool, lit: Option<Press>, origin: Vec2, out: &mut Vec<Primitive>) {
        let r = b.place();
        let r = Rect::new(origin.x + r.x, origin.y + r.y, r.w, r.h);
        let on = lit == Some(b);
        let edge = if on { (1.6, LIT) } else { (1.0, EDGE.with_alpha(if main { 0.0 } else { 0.20 })) };
        out.push(rounded(r, if size < 13.0 { 8.0 } else { 10.0 }, if main { LIVE } else { BUTTON }, Some(edge)));
        if on && !main {
            out.push(rounded(r, if size < 13.0 { 8.0 } else { 10.0 }, LIT.with_alpha(0.13), None));
        }
        self.centered(label, size, weight, if main { INK } else { WHITE }, r.x, r.y + (r.h - size * 1.3) * 0.5, r.w, out);
    }

    fn records_away(&mut self, link: &Link, lit: Option<Press>, origin: Vec2, out: &mut Vec<Primitive>) {
        let (ox, oy) = (origin.x, origin.y);
        let looking = *link == Link::Looking;
        out.push(icon("file:records", ox + 32.0, oy + if looking { 37.0 } else { 32.0 }, 28.0, if looking { LIVE } else { PALE }));
        let (title, text) = match link {
            Link::Missing => ("Tauon isn’t installed", ["Install Tauon Music Box on this computer.", "It will be found by itself."]),
            Link::Silent(_) => ("Can’t reach Tauon", ["It isn’t running, or “Enable remote control”", "is off in its settings."]),
            _ => {
                self.on_line("Connecting to Tauon", 16.0, 700, WHITE, ox + 60.0, oy + 36.0, 262.0, out);
                out.push(rounded(Rect::new(ox + 60.0, oy + 50.0, 262.0, 3.0), 1.5, TRACK, None));
                return out.push(rounded(Rect::new(ox + 164.0, oy + 50.0, 54.0, 3.0), 1.5, LIVE, None));
            }
        };
        self.on_line(title, 16.0, 700, WHITE, ox + 60.0, oy + 38.0, 262.0, out);
        for (i, line) in text.iter().enumerate() {
            self.on_line(line, 13.0, 500, PALE, ox + PAD, oy + 66.0 + i as f32 * 18.0, 304.0, out);
        }
        if matches!(link, Link::Silent(Some(_))) {
            self.record_button(Press::Open, "Open Tauon", 13.5, 700, true, lit, origin, out);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::records::{Shown, tauon::Now};

    fn player(link: Link) -> Player {
        Player { shown: Shown { link, ..Default::default() }, cover: None, playlist: None, spot: false }
    }

    #[test]
    fn each_button_is_where_it_shows() {
        let mut p = player(Link::Here(Now { playing: true, length: 200.0, ..Default::default() }));
        p.shown.there = 3;
        for b in ALL.into_iter().filter(|b| *b != Press::Open).chain([Press::Seek(0), Press::Seek(42), Press::Seek(99)]) {
            assert_eq!(p.button_at(p.button_center(b.button()).unwrap()), Some(b.button()), "{b:?}");
        }
        assert_eq!(p.button_center(Press::Open.button()), None);
        assert_eq!(p.button_at(Vec2::new(330.0, 5.0)), None);
        p.shown.there = 0;
        assert_eq!(p.button_center(Press::Clear.button()), None);
        assert_eq!(p.button_center(Press::Circle.button()), None);
        // Nothing to play or to open without Tauon.
        assert!((0..300).all(|i| player(Link::Missing).button_center(i).is_none()));
        let open = player(Link::Silent(Some("x.desktop".into())));
        assert_eq!(open.button_at(open.button_center(Press::Open.button()).unwrap()), Some(Press::Open.button()));
    }

    #[test]
    fn the_summon_buttons_have_room_for_their_words() {
        let mut look = Look::new();
        let mut end = 0.0;
        for n in [1, 5, 100, 1000] {
            let r = Press::Summon(n).place();
            let wide = look.width(&format!("Summon {n}"), 10.5, 700);
            assert!(wide + 6.0 < r.w && r.x > end, "{n}: {wide} of {}", r.w);
            end = r.right();
        }
    }

    #[test]
    fn what_is_told_fits_beside_the_buttons() {
        let mut look = Look::new();
        for line in ["Summoning, 1000 to go", "Choosing albums", "1000 records here", "No more albums to come", "1000 is the most", "Tauon didn't do that"] {
            assert!(look.width(line, 13.5, 600) < 166.0, "{line}: {}", look.width(line, 13.5, 600));
        }
    }

    #[test]
    fn times_read_as_on_a_clock() {
        assert_eq!([0.0, 71.0, 3600.0 + 62.0].map(time), ["0:00", "1:11", "1:01:02"]);
    }
}
