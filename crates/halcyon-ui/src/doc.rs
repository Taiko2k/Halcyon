//! A document to read: formatted (from Markdown) or plain text in letters that are all equally wide.
//! It is laid out from the top as far as it is looked at, so that a long one costs nothing at first.

use crate::display::*;
use crate::text::{Fonts, MONO, rich};
use crate::theme::TextStyle;
use serde::{Deserialize, Serialize};

/// Words that look the same.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Span {
    pub text: String,
    #[serde(default)]
    pub bold: bool,
    #[serde(default)]
    pub emphasis: bool,
    #[serde(default)]
    pub struck: bool,
    #[serde(default)]
    pub link: bool,
    #[serde(default)]
    pub code: bool,
}

impl Span {
    pub fn like(&self, other: &Self) -> bool {
        let look = |s: &Self| (s.bold, s.emphasis, s.struck, s.link, s.code);
        look(self) == look(other)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub enum Marker {
    Bullet,
    Number(u64),
    Task(bool),
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Kind {
    /// Of a level from 1.
    Heading(u8, Vec<Span>),
    Text(Vec<Span>),
    Code(String),
    Rule,
    /// Rows of cells; the first row is the head.
    Table(Vec<Vec<Vec<Span>>>),
    /// One line of a plain text.
    Line(String),
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Block {
    pub kind: Kind,
    /// So many lists it is in, and quotes.
    #[serde(default)]
    pub depth: u8,
    #[serde(default)]
    pub quote: u8,
    #[serde(default)]
    pub marker: Option<Marker>,
}

/// The lines of a plain text.
pub fn plain(text: &str) -> Vec<Block> {
    text.lines().map(|l| Block { kind: Kind::Line(l.replace('\t', "    ")), depth: 0, quote: 0, marker: None }).collect()
}

/// Sizes, px, and colours.
#[derive(Clone, Debug, PartialEq)]
pub struct Style {
    pub size: f32,
    pub line: f32,
    /// Size and height of a line for each level of heading.
    pub heads: [(f32, f32); 4],
    pub code: f32,
    pub code_line: f32,
    /// Between blocks, and between the items of a list.
    pub gap: f32,
    pub item_gap: f32,
    pub indent: f32,
    pub ink: Rgba,
    pub strong: Rgba,
    pub quiet: Rgba,
    /// Emphasis: there are no slanted letters.
    pub accent: Rgba,
    /// Links, and what is done.
    pub link: Rgba,
    /// Behind code, and lines.
    pub plate: Rgba,
    pub rule: Rgba,
}

/// So many quotes and lists in each other still move the text to the right.
const DEEPEST: u8 = 6;
/// A line of a plain text shows so many letters at most, and a paragraph.
const LONGEST: usize = 4000;

struct Laid {
    top: f32,
    bottom: f32,
    prims: Vec<Primitive>,
}

/// A document in a column of a width.
pub struct Doc {
    blocks: Vec<Block>,
    style: Style,
    width: f32,
    laid: Vec<Laid>,
}

fn cut(text: &str) -> &str {
    text.char_indices().nth(LONGEST).map_or(text, |(i, _)| &text[..i])
}

fn rect(rect: Rect, radius: f32, fill: Rgba) -> Primitive {
    Primitive::Rect { rect, radii: Radii::all(radius), fill: Fill::Solid(fill), border: None, shadow: None }
}

fn moved(p: &Primitive, dx: f32, dy: f32) -> Primitive {
    let to = |r: &Rect| Rect::new(r.x + dx, r.y + dy, r.w, r.h);
    match p {
        Primitive::Text(run) => Primitive::Text(GlyphRun { origin: [run.origin[0] + dx, run.origin[1] + dy], ..run.clone() }),
        Primitive::Rect { rect, radii, fill, border, shadow } => Primitive::Rect { rect: to(rect), radii: *radii, fill: fill.clone(), border: *border, shadow: *shadow },
        Primitive::Image(i) => Primitive::Image(Image { rect: to(&i.rect), ..i.clone() }),
        Primitive::Line { from, to, width, color } => Primitive::Line { from: [from[0] + dx, from[1] + dy], to: [to[0] + dx, to[1] + dy], width: *width, color: *color },
        other => other.clone(),
    }
}

impl Doc {
    pub fn new(blocks: Vec<Block>, style: Style, width: f32) -> Self {
        Self { blocks, style, width, laid: Vec::new() }
    }

    /// What comes after what is there already.
    pub fn extend(&mut self, blocks: impl IntoIterator<Item = Block>) {
        self.blocks.extend(blocks);
    }

    /// As far as it is laid out.
    pub fn height(&self) -> f32 {
        self.laid.last().map_or(0.0, |l| l.bottom)
    }

    pub fn whole(&self) -> bool {
        self.laid.len() == self.blocks.len()
    }

    /// How far down it goes in all: guessed from what is known, as long as that isn't everything.
    pub fn about(&self) -> f32 {
        self.height() * self.blocks.len() as f32 / self.laid.len().max(1) as f32
    }

    /// Lays out what is above `y`.
    pub fn reach(&mut self, fonts: &mut Fonts, y: f32) {
        while self.height() < y && self.laid.len() < self.blocks.len() {
            let i = self.laid.len();
            let top = self.height() + if i == 0 { 0.0 } else { self.space(i) };
            let mut prims = Vec::new();
            let h = self.block(fonts, i, &mut prims);
            self.laid.push(Laid { top, bottom: top + h, prims });
        }
    }

    /// What is between `from` and `from + height`, with `from` at `at`.
    pub fn draw(&self, at: [f32; 2], from: f32, height: f32, out: &mut Vec<Primitive>) {
        let first = self.laid.partition_point(|l| l.bottom < from);
        for l in self.laid[first..].iter().take_while(|l| l.top <= from + height) {
            out.extend(l.prims.iter().map(|p| moved(p, at[0], at[1] + l.top - from)));
        }
    }

    /// Above a block.
    fn space(&self, i: usize) -> f32 {
        let s = &self.style;
        let (was, now) = (&self.blocks[i - 1], &self.blocks[i]);
        match (&was.kind, &now.kind) {
            (Kind::Line(_), Kind::Line(_)) => 0.0,
            (_, Kind::Heading(1 | 2, _)) => s.gap * 1.8,
            (_, Kind::Heading(..)) => s.gap * 1.4,
            (Kind::Heading(..), _) => s.gap * 0.7,
            _ if now.marker.is_some() && was.depth > 0 => s.item_gap,
            _ => s.gap,
        }
    }

    fn block(&self, fonts: &mut Fonts, i: usize, out: &mut Vec<Primitive>) -> f32 {
        let (b, s) = (&self.blocks[i], &self.style);
        let (quote, depth) = (f32::from(b.quote.min(DEEPEST)), f32::from(b.depth.min(DEEPEST)));
        let x = quote * s.indent * 0.75 + depth * s.indent;
        let width = (self.width - x).max(s.indent * 3.0);
        let h = match &b.kind {
            Kind::Heading(n, spans) => {
                let (size, line) = s.heads[usize::from(n.clamp(&1, &4) - 1)];
                self.words(fonts, spans, (size, line, 700), s.strong, [x, 0.0], width, out)
            }
            Kind::Text(spans) => {
                let ink = if b.quote > 0 || b.marker == Some(Marker::Task(true)) { s.quiet } else { s.ink };
                self.words(fonts, spans, (s.size, s.line, 400), ink, [x, 0.0], width, out).max(s.line)
            }
            Kind::Code(code) => {
                let pad = s.code_line * 0.55;
                let at = out.len();
                let mut y = pad;
                for l in code.lines() {
                    y += self.mono(fonts, &l.replace('\t', "    "), [x + pad, y], width - 2.0 * pad, out);
                }
                out.insert(at, rect(Rect::new(x, 0.0, width, y + pad), 8.0, s.plate));
                y + pad
            }
            Kind::Line(l) => self.mono(fonts, l, [x, 0.0], width, out),
            Kind::Rule => {
                out.push(rect(Rect::new(x, s.gap * 0.4, width, 1.0), 0.0, s.rule));
                s.gap * 0.8 + 1.0
            }
            Kind::Table(rows) => self.table(fonts, rows, x, width, out),
        };
        if let Some(m) = b.marker {
            self.mark(fonts, m, x, b.depth, out);
        }
        for q in 0..b.quote.min(DEEPEST) {
            // It goes on through the space between two blocks of the same quote.
            let up = if i > 0 && self.blocks[i - 1].quote > q { self.space(i) } else { 0.0 };
            out.push(rect(Rect::new(f32::from(q) * s.indent * 0.75, -up, 3.0, h + up), 1.5, s.link.with_alpha(0.6)));
        }
        h
    }

    fn mark(&self, fonts: &mut Fonts, m: Marker, x: f32, depth: u8, out: &mut Vec<Primitive>) {
        let (s, middle) = (&self.style, self.style.line * 0.5);
        let r = s.size * 0.14;
        match m {
            Marker::Bullet => {
                let (cx, cy) = (x - s.indent * 0.5, middle);
                let ring = Rect::new(cx - r, cy - r, 2.0 * r, 2.0 * r);
                out.push(if depth % 2 == 1 {
                    rect(ring, r, s.quiet)
                } else {
                    Primitive::Rect { rect: ring, radii: Radii::all(r), fill: Fill::None, border: Some(Border { width: 1.4, color: s.quiet }), shadow: None }
                });
            }
            Marker::Number(n) => {
                let text = format!("{n}.");
                let style = self.face(s.size, 500, s.quiet);
                let r = rich(fonts, &[(&text, style)], 1e4, s.line);
                let left = x - s.size * 0.4 - r.size[0];
                out.extend(r.runs.iter().map(|g| moved(&Primitive::Text(g.clone()), left, 0.0)));
            }
            Marker::Task(done) => {
                let side = s.size * 0.86;
                let b = Rect::new(x - s.size * 0.42 - side, middle - side * 0.5, side, side);
                let fill = if done { Fill::Solid(s.link) } else { Fill::None };
                out.push(Primitive::Rect { rect: b, radii: Radii::all(3.0), fill, border: Some(Border { width: 1.4, color: if done { s.link } else { s.quiet } }), shadow: None });
                if done {
                    let at = |px: f32, py: f32| [b.x + b.w * px, b.y + b.h * py];
                    let color = Rgba::new(10, 10, 11, 255);
                    out.push(Primitive::Line { from: at(0.22, 0.52), to: at(0.42, 0.72), width: 2.0, color });
                    out.push(Primitive::Line { from: at(0.42, 0.72), to: at(0.78, 0.3), width: 2.0, color });
                }
            }
        }
    }

    fn face(&self, size: f32, weight: u16, color: Rgba) -> TextStyle {
        TextStyle { family: None, size, weight, color, tabular: false, line_height: 1.3 }
    }

    #[allow(clippy::too_many_arguments)]
    fn words(&self, fonts: &mut Fonts, spans: &[Span], (size, line, weight): (f32, f32, u16), ink: Rgba, [x, y]: [f32; 2], width: f32, out: &mut Vec<Primitive>) -> f32 {
        let s = &self.style;
        let parts: Vec<(&str, TextStyle)> = spans
            .iter()
            .map(|p| {
                let color = if p.link { s.link } else if p.emphasis { s.accent } else if p.bold { s.strong } else if p.struck { s.quiet } else { ink };
                let weight = if p.bold { 700 } else if p.emphasis { weight.max(500) } else { weight };
                let mut style = self.face(size, weight, color);
                if p.code {
                    (style.family, style.size, style.weight) = (Some(MONO.into()), size * 0.92, 400);
                }
                (cut(&p.text), style)
            })
            .collect();
        if parts.is_empty() {
            return 0.0;
        }
        let r = rich(fonts, &parts, width, line);
        for (i, b) in &r.boxes {
            if spans[*i].code {
                out.push(rect(Rect::new(x + b.x - 3.0, y + b.y + line * 0.12, b.w + 6.0, line * 0.78), 4.0, s.plate));
            }
        }
        out.extend(r.runs.iter().map(|g| moved(&Primitive::Text(g.clone()), x, y)));
        for (i, b) in &r.boxes {
            let color = parts[*i].1.color;
            if spans[*i].link {
                out.push(rect(Rect::new(x + b.x, y + b.y + line * 0.5 + size * 0.5, b.w, 1.0), 0.0, color.with_alpha(0.6)));
            }
            if spans[*i].struck {
                out.push(rect(Rect::new(x + b.x, y + b.y + line * 0.5 + size * 0.04, b.w, 1.4), 0.0, color));
            }
        }
        r.size[1]
    }

    fn mono(&self, fonts: &mut Fonts, text: &str, [x, y]: [f32; 2], width: f32, out: &mut Vec<Primitive>) -> f32 {
        let s = &self.style;
        if text.trim().is_empty() {
            return s.code_line;
        }
        let style = TextStyle { family: Some(MONO.into()), ..self.face(s.code, 400, s.ink) };
        let r = rich(fonts, &[(cut(text), style)], width, s.code_line);
        out.extend(r.runs.iter().map(|g| moved(&Primitive::Text(g.clone()), x, y)));
        r.size[1].max(s.code_line)
    }

    /// Columns as wide as what is in them, if there is room; else the widest give some.
    fn table(&self, fonts: &mut Fonts, rows: &[Vec<Vec<Span>>], x: f32, width: f32, out: &mut Vec<Primitive>) -> f32 {
        let s = &self.style;
        let pad = s.size * 0.6;
        let columns = rows.iter().map(Vec::len).max().unwrap_or(0).max(1);
        let room = width / columns as f32;
        let mut wide = vec![0.0f32; columns];
        for (c, w) in wide.iter_mut().enumerate() {
            for cell in rows.iter().filter_map(|r| r.get(c)) {
                let letters: usize = cell.iter().map(|p| p.text.chars().count()).sum();
                *w = w.max(letters as f32 * s.size * 0.62 + 2.0 * pad);
            }
        }
        if wide.iter().sum::<f32>() > width {
            let (fit, over): (Vec<usize>, Vec<usize>) = (0..columns).partition(|c| wide[*c] <= room);
            let left = width - fit.iter().map(|c| wide[*c]).sum::<f32>();
            let all: f32 = over.iter().map(|c| wide[*c]).sum();
            for c in over {
                wide[c] *= left / all;
            }
        }
        let full: f32 = wide.iter().sum();
        let mut y = 0.0;
        for (n, row) in rows.iter().enumerate() {
            let (mut cx, mut h, at) = (x, s.line, out.len());
            for (c, w) in wide.iter().enumerate() {
                if let Some(cell) = row.get(c) {
                    let (weight, ink) = if n == 0 { (700, s.strong) } else { (400, s.ink) };
                    h = h.max(self.words(fonts, cell, (s.size * 0.94, s.line, weight), ink, [cx + pad, y + pad * 0.5], w - 2.0 * pad, out));
                }
                cx += w;
            }
            h += pad;
            if n == 0 {
                out.insert(at, rect(Rect::new(x, y, full, h), 6.0, s.plate));
            } else {
                out.push(rect(Rect::new(x, y + h, full, 1.0), 0.0, s.rule));
            }
            y += h;
        }
        y + 1.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn style() -> Style {
        let c = |r| Rgba::new(r, r, r, 255);
        Style { size: 16.0, line: 24.0, heads: [(28.0, 36.0), (23.0, 30.0), (19.0, 26.0), (17.0, 24.0)], code: 14.0, code_line: 20.0, gap: 12.0, item_gap: 5.0, indent: 24.0, ink: c(230), strong: c(250), quiet: c(180), accent: c(200), link: c(190), plate: c(30), rule: c(60) }
    }

    fn text(t: &str) -> Block {
        Block { kind: Kind::Text(vec![Span { text: t.into(), ..Default::default() }]), depth: 0, quote: 0, marker: None }
    }

    #[test]
    fn it_is_laid_out_only_as_far_as_it_is_seen() {
        let mut fonts = Fonts::embedded();
        let mut d = Doc::new(plain(&"one line\n".repeat(5000)), style(), 400.0);
        d.reach(&mut fonts, 200.0);
        assert!(!d.whole() && d.height() >= 200.0 && d.height() < 240.0);
        assert!((d.about() - 100_000.0).abs() < 1.0);
        let mut out = Vec::new();
        d.draw([10.0, 5.0], 100.0, 40.0, &mut out);
        assert!((2..=4).contains(&out.len()), "{}", out.len());
    }

    #[test]
    fn everything_stays_in_its_column() {
        let mut fonts = Fonts::embedded();
        let long = "a very long word: ".repeat(9) + &"x".repeat(300);
        let row = |t: &str| vec![vec![Span { text: t.into(), ..Default::default() }], vec![Span { text: long.clone(), code: true, ..Default::default() }]];
        let blocks = vec![
            text(&long),
            Block { depth: 3, marker: Some(Marker::Number(1234)), quote: 2, ..text(&long) },
            Block { depth: 200, quote: 200, ..text("deep") },
            Block { kind: Kind::Code(long.clone()), ..text("") },
            Block { kind: Kind::Table(vec![row("a"), row("b"), Vec::new()]), ..text("") },
            Block { kind: Kind::Table(Vec::new()), ..text("") },
            Block { kind: Kind::Heading(9, vec![]), ..text("") },
        ];
        let mut d = Doc::new(blocks, style(), 400.0);
        d.reach(&mut fonts, f32::INFINITY);
        assert!(d.whole());
        let mut out = Vec::new();
        d.draw([0.0, 0.0], 0.0, d.height(), &mut out);
        for p in &out {
            let right = match p {
                Primitive::Rect { rect, .. } => rect.right(),
                Primitive::Text(t) => t.origin[0] + t.glyphs.last().map_or(0.0, |g| g.x),
                _ => 0.0,
            };
            assert!(right <= 405.0, "{right}: {p:?}");
        }
    }
}
