//! The face of the hex viewer. Small: 8 bytes in a row and a bar below them. Wide: 16, with their
//! offsets, what is known about the byte that is pointed at, and the bar at the right. The bar is a
//! map of the file, too: where there is text, other data, or nothing.
//!
//! Hundreds of letters change with each row that is scrolled: they are not laid out as texts, but
//! put together from single ones, in one run for each colour.

use std::collections::BTreeMap;

use glam::Vec2;
use halcyon_proto::display::{Border, Fill, FontId, Glyph, GlyphRun, Image, Primitive, Radii, Rect, Rgba};
use halcyon_ui::text::TextLayout;
use halcyon_ui::theme::TextStyle;

use super::super::gizmo::Gizmo;
use super::super::hex::source::{Kind, Letter, Piece};
use super::super::preview::human;
use super::board::rounded;
use super::{DARK, INK, LIT, LIVE, Look, PALE, SHEET_END, SHEET_TOP, WHITE, plate, vertical};

pub mod layout {
    use super::*;
    use crate::files::object::EM;

    const SMALL: Vec2 = Vec2::new(300.0, 286.0);
    const WIDE: Vec2 = Vec2::new(646.0, 440.0);
    /// So far beside the mark on the bar a press still takes that, px.
    pub const MARK: f32 = 9.0;

    pub fn size(wide: bool) -> Vec2 {
        if wide { WIDE } else { SMALL }
    }

    pub fn columns(wide: bool) -> u64 {
        if wide { 16 } else { 8 }
    }

    pub fn rows(wide: bool) -> u64 {
        if wide { 16 } else { 9 }
    }

    /// From the centre in m, y up, to px from the upper left corner.
    pub fn px(on: Vec2, wide: bool) -> Vec2 {
        Vec2::new(on.x, -on.y) / EM * super::super::PX + size(wide) * 0.5
    }

    /// What is drawn of the bar.
    pub fn bar(wide: bool) -> Rect {
        if wide { Rect::new(609.0, 54.0, 10.0, 320.0) } else { Rect::new(18.0, 239.0, 258.0, 8.0) }
    }

    pub fn bar_length(wide: bool) -> f32 {
        let b = bar(wide);
        if wide { b.h } else { b.w }
    }

    pub(super) struct Grid {
        pub offsets: Option<f32>,
        pub bytes: f32,
        pub byte: f32,
        /// More room in the middle of a row.
        pub gap: f32,
        pub letters: f32,
        pub letter: f32,
        pub top: f32,
        pub row: f32,
    }

    pub(super) fn grid(wide: bool) -> Grid {
        if wide {
            Grid { offsets: Some(20.0), bytes: 101.0, byte: 20.4, gap: 8.0, letters: 446.0, letter: 9.2, top: 50.0, row: 20.6 }
        } else {
            Grid { offsets: None, bytes: 14.0, byte: 21.6, gap: 0.0, letters: 200.0, letter: 9.8, top: 43.0, row: 20.6 }
        }
    }

    /// The button for the other size.
    pub fn button(wide: bool) -> Rect {
        Rect::new(size(wide).x - 38.0, 9.0, 26.0, 26.0)
    }
}

use layout::{bar, button, grid};

const BYTE: f32 = 12.2;
const GRAY: Rgba = Rgba::new(145, 141, 153, 255);
/// A byte that is no text.
const LILAC: Rgba = Rgba::new(203, 181, 251, 255);
const PACES: [&str; 4] = ["Whole file", "Fine", "Finer", "Row by row"];

#[derive(Clone, Debug, PartialEq)]
pub struct HexFace {
    name: String,
    size: u64,
    top: u64,
    shown: u64,
    last_row: u64,
    pub wide: bool,
    spot: Option<u64>,
    piece: Piece,
    map: std::sync::Arc<[Kind]>,
    /// A hand has the bar, at this pace.
    pub pace: Option<u8>,
    /// Its laser is on it.
    pub bar_lit: bool,
}

impl HexFace {
    pub fn new(g: &Gizmo) -> Option<Self> {
        let h = g.hex.as_ref()?;
        Some(Self { name: h.name.clone(), size: h.size, top: h.top, shown: h.shown, last_row: h.last_row(), wide: h.wide, spot: h.spot, piece: h.piece.clone(), map: h.map.clone(), pace: None, bar_lit: false })
    }

    pub fn sheet_px(&self) -> Vec2 {
        layout::size(self.wide)
    }

    pub fn button_at(&self, p: Vec2) -> bool {
        let b = button(self.wide);
        // With room around it.
        p.x >= b.x - 5.0 && p.x < b.right() + 5.0 && p.y >= b.y - 5.0 && p.y < b.bottom() + 5.0
    }

    pub fn button_center(&self) -> Vec2 {
        let b = button(self.wide);
        Vec2::new(b.x + b.w * 0.5, b.y + b.h * 0.5)
    }

    /// A press there takes the bar. A file that is all in view has none.
    pub fn bar_at(&self, p: Vec2) -> bool {
        let b = bar(self.wide);
        let (x, y) = if self.wide { (9.0, 8.0) } else { (8.0, 11.0) };
        self.last_row > 0 && p.x >= b.x - x && p.x < b.right() + x && p.y >= b.y - y && p.y < b.bottom() + y
    }

    /// How far along the bar a point is, px.
    pub fn along(&self, p: Vec2) -> f32 {
        let b = bar(self.wide);
        if self.wide { p.y - b.y } else { p.x - b.x }
    }

    /// How far beside it, px.
    pub fn beside(&self, p: Vec2) -> f32 {
        let b = bar(self.wide);
        if self.wide { (b.x - p.x).max(p.x - b.right()) } else { (b.y - p.y).max(p.y - b.bottom()) }
    }

    fn part(&self) -> f32 {
        if self.last_row == 0 { 0.0 } else { ((self.top / layout::columns(self.wide)) as f64 / self.last_row as f64) as f32 }
    }

    /// Where the mark is along the bar, px.
    pub fn mark(&self) -> f32 {
        self.part() * layout::bar_length(self.wide)
    }

    /// The place on the bar at so many percent.
    pub fn bar_center(&self, percent: usize) -> Vec2 {
        let (b, k) = (bar(self.wide), percent.min(100) as f32 / 100.0);
        if self.wide { Vec2::new(b.x + b.w * 0.5, b.y + b.h * k) } else { Vec2::new(b.x + b.w * k, b.y + b.h * 0.5) }
    }

    /// The left edge of a column of bytes.
    fn byte_x(&self, column: u64) -> f32 {
        let g = grid(self.wide);
        g.bytes + column as f32 * g.byte + if column >= layout::columns(self.wide) / 2 { g.gap } else { 0.0 }
    }

    /// The byte that a point is on, as a number or as text.
    pub fn byte_at(&self, p: Vec2) -> Option<u64> {
        let (g, columns) = (grid(self.wide), layout::columns(self.wide));
        let row = ((p.y - g.top) / g.row).floor();
        if row < 0.0 || row >= layout::rows(self.wide) as f32 {
            return None;
        }
        let letter = ((p.x - g.letters) / g.letter).floor();
        let column = if letter >= 0.0 && letter < columns as f32 {
            letter as u64
        } else {
            (0..columns).find(|c| (0.0..g.byte).contains(&(p.x - self.byte_x(*c))))?
        };
        let at = self.shown + row as u64 * columns + column;
        (at < self.size).then_some(at)
    }

    /// The middle of the `k`th byte in view.
    pub fn byte_center_px(&self, k: usize) -> Option<Vec2> {
        let (g, columns) = (grid(self.wide), layout::columns(self.wide));
        let (row, column) = (k as u64 / columns, k as u64 % columns);
        (row < layout::rows(self.wide) && self.shown + (k as u64) < self.size).then(|| Vec2::new(self.byte_x(column) + g.byte * 0.5, g.top + (row as f32 + 0.5) * g.row))
    }

    pub fn byte_center(&self, k: usize) -> Option<Vec2> {
        let p = self.byte_center_px(k)? - self.sheet_px() * 0.5;
        Some(Vec2::new(p.x, -p.y) / super::PX * crate::files::object::EM)
    }
}

/// A single letter of the font for numbers: the font it is in, its glyph, how wide it is, and its base
/// line below the upper edge.
pub type One = Option<(FontId, u16, f32, f32)>;

/// Letters by font and colour.
#[derive(Default)]
pub(super) struct Runs(BTreeMap<(u32, [u8; 4]), Vec<Glyph>>);

impl Runs {
    pub(super) fn draw(self, size: f32, out: &mut Vec<Primitive>) {
        out.extend(self.0.into_iter().map(|((font, color), glyphs)| Primitive::Text(GlyphRun { font: FontId(font), size, weight: 400, origin: [0.0, 0.0], color: Rgba(color), glyphs })));
    }
}

impl Look {
    /// None: no font has it, or it can't be seen.
    fn one(&mut self, c: char, size: f32) -> One {
        // As many as fit on a few pages of Chinese.
        if self.letters.len() > 4000 {
            self.letters.clear();
        }
        let fonts = &mut self.fonts;
        *self.letters.entry((c, size.to_bits())).or_insert_with(|| {
            let style = TextStyle { family: Some(halcyon_ui::text::MONO.into()), size, weight: 400, color: WHITE, tabular: false, line_height: 1.3 };
            let mut layout = TextLayout::new(fonts);
            let width = layout.layout(fonts, c.encode_utf8(&mut [0; 4]), &style, None)[0];
            let runs = layout.glyph_runs(fonts, 0.0, 0.0, width, 0.0, &style);
            let [GlyphRun { font, glyphs, origin, .. }] = &runs[..] else { return None };
            let [g] = &glyphs[..] else { return None };
            // The first glyph of a font stands for all that it hasn't.
            (g.id != 0 && width > 0.0).then_some((*font, g.id, width, origin[1] + g.y))
        })
    }

    /// In the middle of its room. False: there is nothing to show.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn put(&mut self, c: char, size: f32, color: Rgba, x: f32, y: f32, room: f32, runs: &mut Runs) -> bool {
        let Some((font, id, width, base)) = self.one(c, size) else { return false };
        let glyph = Glyph { id, x: x + (room - width) * 0.5, y: y + base };
        runs.0.entry((font.0, color.0)).or_default().push(glyph);
        true
    }

    /// A number or name in that font, from the left.
    #[allow(clippy::too_many_arguments)]
    fn number(&mut self, text: &str, size: f32, color: Rgba, x: f32, y: f32, runs: &mut Runs) {
        let step = size * 0.6;
        for (k, c) in text.chars().enumerate() {
            self.put(c, size, color, x + k as f32 * step, y, step, runs);
        }
    }

    pub(super) fn hex(&mut self, h: &HexFace, lit: bool, origin: Vec2, out: &mut Vec<Primitive>) {
        let size = h.sheet_px();
        let (x, y) = (origin.x, origin.y);
        let sheet = Rect::new(x, y, size.x, size.y);
        out.push(plate(sheet, vertical(&[(0.0, SHEET_TOP.with_alpha(0.83)), (1.0, SHEET_END.with_alpha(0.93))]), 1.0, LIVE.with_alpha(0.3)));
        // Light catches the upper edge.
        out.push(Primitive::Line { from: [x + 16.0, y + 1.4], to: [x + size.x - 16.0, y + 1.4], width: 1.0, color: WHITE.with_alpha(0.16) });

        let pad = grid(h.wide).offsets.unwrap_or(18.0);
        let facts = human(h.size);
        let (b, wide) = (button(h.wide), self.width(&facts, 11.0, 500));
        let room = b.x - pad - wide - 16.0;
        let used = self.text(&h.name, 14.5, 700, WHITE, x + pad, y + 13.0, room, out);
        self.text(&facts, 11.0, 500, PALE, x + pad + used + 8.0, y + 16.0, wide + 2.0, out);
        if lit {
            out.push(rounded(Rect::new(x + b.x, y + b.y, b.w, b.h), 7.0, LIT.with_alpha(0.2), None));
        }
        let icon = if h.wide { "file:shrink" } else { "file:expand" };
        out.push(Primitive::Image(Image { id: icon.into(), rect: Rect::new(x + b.x + 5.0, y + b.y + 5.0, 16.0, 16.0), tint: Some(if lit { LIT } else { PALE }) }));

        if h.size == 0 {
            return self.centered("This file is empty", 13.0, 500, PALE, x, y + size.y * 0.44, size.x, out);
        }
        self.bytes(h, origin, out);
        self.about_byte(h, origin, out);
        if h.last_row > 0 {
            self.hex_bar(h, origin, out);
        }
    }

    fn bytes(&mut self, h: &HexFace, origin: Vec2, out: &mut Vec<Primitive>) {
        let (g, columns) = (grid(h.wide), layout::columns(h.wide));
        let (mut runs, mut small, mut dark) = (Runs::default(), Runs::default(), Runs::default());
        let chosen = h.spot.map(|s| (s, h.piece.letter(s)));
        let digits = (16 - (h.size.saturating_sub(1).leading_zeros() / 4) as usize).max(8);
        // The largest files have long offsets.
        let small_size = (72.0 / digits as f32 / 0.6).min(10.0);
        let hex = |n: u8| char::from(b"0123456789ABCDEF"[usize::from(n)]);
        for row in 0..layout::rows(h.wide) {
            let start = h.shown + row * columns;
            if start >= h.size {
                break;
            }
            let y = origin.y + g.top + row as f32 * g.row;
            // The letters stand in the middle of their row.
            let line = y + (g.row - BYTE * 1.3) * 0.5;
            if let Some(left) = g.offsets {
                self.number(&format!("{start:0digits$X}"), small_size, GRAY, origin.x + left, y + (g.row - small_size * 1.3) * 0.5, &mut small);
            }
            for column in 0..columns {
                let at = start + column;
                if at >= h.size {
                    break;
                }
                // It has not been read yet.
                let Some(byte) = h.piece.get(at) else { continue };
                let letter = h.piece.letter(at);
                let among = chosen.is_some_and(|(_, c)| at >= c.start && at < c.start + c.len);
                let it = chosen.is_some_and(|c| c.0 == at);
                let (bx, lx) = (origin.x + h.byte_x(column), origin.x + g.letters + column as f32 * g.letter);
                if among {
                    let fill = if it { LIT } else { LIT.with_alpha(0.13) };
                    out.push(rounded(Rect::new(bx + 0.6, y + 1.0, g.byte - 1.2, g.row - 2.0), 4.0, fill, None));
                    out.push(rounded(Rect::new(lx, y + 1.0, g.letter, g.row - 2.0), 0.0, LIT.with_alpha(0.13), None));
                }
                let color = if it { INK } else if among { LIT } else if byte == 0 { GRAY } else if letter.shown.is_some() { WHITE } else { LILAC };
                let to = if it { &mut dark } else { &mut runs };
                let half = BYTE * 0.6;
                let left = bx + g.byte * 0.5 - half;
                self.put(hex(byte >> 4), BYTE, color, left, line, half, to);
                self.put(hex(byte & 15), BYTE, color, left + half, line, half, to);
                self.letter(letter, at, among, start, (start + columns).min(h.size), lx, line, g.letter, &mut runs);
            }
        }
        small.draw(small_size, out);
        runs.draw(BYTE, out);
        dark.draw(BYTE, out);
    }

    /// The text of a byte. A longer character stands at the first of its bytes in the row, in the room of them all.
    #[allow(clippy::too_many_arguments)]
    fn letter(&mut self, l: Letter, at: u64, among: bool, from: u64, to: u64, x: f32, y: f32, room: f32, runs: &mut Runs) {
        // On two rows it is on the one where it begins.
        if at != l.start {
            return;
        }
        let long = (l.start + l.len).min(to) - l.start.max(from);
        let color = if among { LIT } else if l.shown.is_some() { WHITE } else { GRAY };
        let shown = l.shown.is_some_and(|c| c == ' ' || self.put(c, BYTE, color, x, y, room * long as f32, runs));
        if !shown {
            self.put('·', BYTE, color, x, y, room, runs);
        }
    }

    /// What is below the rows: the byte that is pointed at, or where the rows are.
    fn about_byte(&mut self, h: &HexFace, origin: Vec2, out: &mut Vec<Primitive>) {
        let size = h.sheet_px();
        let (x, y) = (origin.x, origin.y + size.y);
        let offset = |at: u64| format!("0x{at:08X}");
        let percent = format!("{:.1} %", h.part() * 100.0);
        if !h.wide {
            let mut runs = Runs::default();
            self.number(&offset(h.spot.filter(|_| h.pace.is_none()).unwrap_or(h.top)), 10.5, PALE, x + 18.0, y - 26.0, &mut runs);
            runs.draw(10.5, out);
            if h.last_row > 0 {
                let used = self.width(&percent, 10.5, 500);
                self.text(&percent, 10.5, 500, PALE, x + bar(false).right() - used, y - 26.0, used + 1.0, out);
            }
            return;
        }
        let y = y - 41.0;
        let Some(at) = h.spot else {
            self.text(&format!("{} from the start  ·  {percent}", human(h.top)), 11.0, 500, PALE, x + 20.0, y + 7.0, 400.0, out);
            return;
        };
        let letter = h.piece.letter(at);
        let first = letter.shown.and_then(|c| self.one(c, 18.0).map(|_| c)).unwrap_or('·');
        let mut runs = Runs::default();
        self.put(first, 18.0, LIT, x + 20.0, y, 22.0, &mut runs);
        runs.draw(18.0, out);
        let mut left = x + 52.0;
        let from = (letter.start - h.piece.start.min(letter.start)) as usize;
        let name = if letter.valid { h.piece.code(from, letter.len) } else { "no character".into() };
        let number = |n: usize| (0..n as u64).try_fold(0_u64, |sum, k| Some(sum | u64::from(h.piece.get(at + k)?) << (8 * k)));
        let mut facts = vec![(name, WHITE)];
        if letter.len > 1 {
            facts.push((format!("{} bytes", letter.len), PALE));
        }
        facts.push((offset(at), PALE));
        for (label, bytes) in [("u8", 1), ("u16", 2), ("u32", 4)] {
            facts.extend(number(bytes).filter(|_| at + bytes as u64 <= h.size).map(|n| (format!("{label} {n}"), PALE)));
        }
        for (text, color) in facts {
            left += self.text(&text, 11.0, if color == WHITE { 700 } else { 500 }, color, left, y + 7.0, x + size.x - 40.0 - left, out) + 15.0;
        }
    }

    fn hex_bar(&mut self, h: &HexFace, origin: Vec2, out: &mut Vec<Primitive>) {
        let b = bar(h.wide);
        let whole = Rect::new(origin.x + b.x, origin.y + b.y, b.w, b.h);
        let radii = Radii::all(b.w.min(b.h) * 0.5);
        out.push(Primitive::Rect { rect: whole, radii, fill: Fill::Solid(DARK.with_alpha(0.6)), border: None, shadow: None });
        out.push(Primitive::PushClip { rect: whole, radii });
        let long = layout::bar_length(h.wide) / h.map.len().max(1) as f32;
        let mut from = 0;
        for part in h.map.chunk_by(PartialEq::eq) {
            let color = match part[0] {
                Kind::Unknown => None,
                Kind::Empty => Some(LILAC.with_alpha(0.02)),
                Kind::Data => Some(LILAC.with_alpha(0.15)),
                Kind::Text => Some(WHITE.with_alpha(0.6)),
            };
            if let Some(color) = color {
                let (at, len) = (from as f32 * long, part.len() as f32 * long);
                let rect = if h.wide { Rect::new(whole.x, whole.y + at, whole.w, len) } else { Rect::new(whole.x + at, whole.y, len, whole.h) };
                out.push(rounded(rect, 0.0, color, None));
            }
            from += part.len();
        }
        out.push(Primitive::PopClip);
        let on = h.pace.is_some() || h.bar_lit;
        let at = h.mark();
        let mark = if h.wide { Rect::new(whole.x - 7.0, whole.y + at - 3.0, whole.w + 14.0, 6.0) } else { Rect::new(whole.x + at - 3.0, whole.y - 6.0, 6.0, whole.h + 12.0) };
        out.push(Primitive::Rect { rect: mark, radii: Radii::all(3.0), fill: Fill::Solid(if on { LIT } else { WHITE }), border: Some(Border { width: 1.2, color: DARK }), shadow: None });
        let Some(pace) = h.pace else { return };
        let text = format!("{:.1} %  ·  {}", h.part() * 100.0, PACES[usize::from(pace).min(3)]);
        let wide = self.width(&text, 11.0, 600) + 18.0;
        let to = if h.wide {
            Vec2::new(mark.x - wide - 8.0, mark.y + 3.0 - 12.0)
        } else {
            Vec2::new((whole.x + at - wide * 0.5).clamp(origin.x + 8.0, origin.x + h.sheet_px().x - wide - 8.0), mark.y - 30.0)
        };
        out.push(rounded(Rect::new(to.x, to.y, wide, 24.0), 7.0, DARK, Some((1.0, LIT))));
        self.text(&text, 11.0, 600, WHITE, to.x + 9.0, to.y + 4.5, wide, out);
    }
}
