//! Pages of text as pictures, made on whatever thread that suits: for documents, whose letters would
//! crowd the renderer's atlas.

use std::collections::HashMap;

use cosmic_text::{Attrs, Buffer, Family, Metrics, Shaping, Weight, Wrap};

use crate::display::Rgba;
use crate::text::{Fonts, MONO};

const ITALIC: usize = 1;
const RAISED: usize = 2;
/// So many letter shapes are kept.
const MOST_SHAPES: usize = 4000;

/// A piece of text in one look. `\n` begins a new line.
#[derive(Clone, Debug, PartialEq)]
pub struct Span {
    pub text: String,
    pub size: f32,
    pub bold: bool,
    pub italic: bool,
    pub mono: bool,
    /// A little above the line, as the number of a note.
    pub raised: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Align {
    #[default]
    /// Left, or right for scripts that are written from there.
    Start,
    Center,
    Right,
}

#[derive(Clone, Copy, Debug)]
struct Letter {
    font: usize,
    glyph: u16,
    size: f32,
    weight: u16,
    italic: bool,
    x: f32,
    y: f32,
}

/// A line that has been set.
#[derive(Clone, Debug, Default)]
pub struct Line {
    letters: Vec<Letter>,
    pub height: f32,
    base: f32,
}

type Shape = (usize, u16, u32, u16, bool, u8);
struct Mask {
    left: i32,
    top: i32,
    w: usize,
    data: Vec<u8>,
}

/// Sets text and draws it.
pub struct Press {
    fonts: Fonts,
    buffer: Buffer,
    scale: swash::scale::ScaleContext,
    shapes: HashMap<Shape, Option<Mask>>,
}

impl Press {
    pub fn new(mut fonts: Fonts) -> Self {
        let buffer = Buffer::new(&mut fonts.sys, Metrics::new(16.0, 20.0));
        Self { fonts, buffer, scale: swash::scale::ScaleContext::new(), shapes: HashMap::new() }
    }

    /// Breaks the text into lines that are not wider than this. None: only where it says so.
    pub fn set(&mut self, spans: &[Span], width: Option<f32>, line_height: f32, align: Align) -> Vec<Line> {
        let size = spans.iter().map(|s| s.size).fold(1.0, f32::max);
        self.buffer.set_metrics(Metrics::new(size, line_height));
        self.buffer.set_wrap(if width.is_some() { Wrap::WordOrGlyph } else { Wrap::None });
        self.buffer.set_size(width, None);
        let look = |s: &Span| {
            Attrs::new()
                .family(if s.mono { Family::Name(MONO) } else { Family::SansSerif })
                .weight(Weight(if s.bold { 700 } else { 400 }))
                .metrics(Metrics::new(s.size, line_height))
                .metadata(if s.italic { ITALIC } else { 0 } | if s.raised { RAISED } else { 0 })
        };
        let align = match align {
            Align::Start => None,
            Align::Center => Some(cosmic_text::Align::Center),
            Align::Right => Some(cosmic_text::Align::Right),
        };
        self.buffer.set_rich_text(spans.iter().map(|s| (s.text.as_str(), look(s))), &Attrs::new(), Shaping::Advanced, align);
        self.buffer.shape_until_scroll(&mut self.fonts.sys, false);
        let fonts = &self.fonts;
        self.buffer
            .layout_runs()
            .map(|run| {
                let letters = run.glyphs.iter().filter_map(|g| {
                    let raised = if g.metadata & RAISED != 0 { g.font_size * 0.5 } else { 0.0 };
                    Some(Letter {
                        font: fonts.font_index(g.font_id)?.0 as usize,
                        glyph: g.glyph_id,
                        size: g.font_size,
                        weight: g.font_weight.0,
                        italic: g.metadata & ITALIC != 0,
                        x: g.x + g.x_offset * g.font_size,
                        y: g.y - g.y_offset * g.font_size - raised,
                    })
                });
                Line { letters: letters.collect(), height: run.line_height, base: run.line_y - run.line_top }
            })
            .collect()
    }

    /// With the line's upper left corner there.
    pub fn draw(&mut self, line: &Line, x: f32, y: f32, color: Rgba, on: &mut Canvas) {
        for l in &line.letters {
            let (x, y) = (x + l.x, (y + line.base + l.y).round() as i32);
            // Four places within a px are near enough.
            let quarters = (x * 4.0).round() as i32;
            let (px, part) = (quarters.div_euclid(4), quarters.rem_euclid(4) as u8);
            let key = (l.font, l.glyph, l.size.to_bits(), l.weight, l.italic, part);
            if self.shapes.len() >= MOST_SHAPES && !self.shapes.contains_key(&key) {
                self.shapes.clear();
            }
            let (fonts, scale) = (&self.fonts, &mut self.scale);
            if let Some(mask) = self.shapes.entry(key).or_insert_with(|| shape(fonts, scale, l, part)) {
                on.stamp(mask, px + mask.left, y - mask.top, color);
            }
        }
    }
}

fn shape(fonts: &Fonts, scale: &mut swash::scale::ScaleContext, l: &Letter, part: u8) -> Option<Mask> {
    use swash::scale::{Render, Source};
    use swash::zeno::{Angle, Format, Transform, Vector};
    let data = fonts.blobs().get(l.font)?.clone();
    let font = swash::FontRef::from_index((*data).as_ref(), 0)?;
    let mut scaler = scale.builder(font).size(l.size).hint(false).variations(&[("wght", f32::from(l.weight))]).build();
    // There is no italic font: the letters lean.
    let lean = l.italic.then(|| Transform::skew(Angle::from_degrees(12.0), Angle::from_degrees(0.0)));
    let image = Render::new(&[Source::Outline]).format(Format::Alpha).transform(lean).offset(Vector::new(f32::from(part) / 4.0, 0.0)).render(&mut scaler, l.glyph)?;
    let p = image.placement;
    (p.width > 0 && p.height > 0).then_some(Mask { left: p.left, top: p.top, w: p.width as usize, data: image.data })
}

/// An opaque sheet. RGBA8, straight sRGB.
pub struct Canvas {
    pub w: usize,
    pub h: usize,
    pub px: Vec<u8>,
}

impl Canvas {
    pub fn new(w: usize, h: usize, color: Rgba) -> Self {
        let [r, g, b, _] = color.0;
        Self { w, h, px: [r, g, b, 255].repeat(w * h) }
    }

    fn stamp(&mut self, mask: &Mask, x: i32, y: i32, color: Rgba) {
        for (row, line) in mask.data.chunks_exact(mask.w).enumerate() {
            let y = y + row as i32;
            if y < 0 || y >= self.h as i32 {
                continue;
            }
            for (i, &a) in line.iter().enumerate().filter(|a| *a.1 > 0) {
                let x = x + i as i32;
                if x >= 0 && x < self.w as i32 {
                    self.mix((y as usize * self.w + x as usize) * 4, color.0, u32::from(a));
                }
            }
        }
    }

    fn mix(&mut self, at: usize, color: [u8; 4], alpha: u32) {
        for (p, c) in self.px[at..at + 3].iter_mut().zip(color) {
            *p = ((u32::from(c) * alpha + u32::from(*p) * (255 - alpha) + 127) / 255) as u8;
        }
    }

    /// A filled box, cut off at the edges.
    pub fn fill(&mut self, x: usize, y: usize, w: usize, h: usize, color: Rgba) {
        for y in y..(y + h).min(self.h) {
            for x in x..(x + w).min(self.w) {
                self.mix((y * self.w + x) * 4, color.0, u32::from(color.0[3]));
            }
        }
    }

    /// A picture (RGBA8, straight sRGB), cut off at the edges.
    pub fn picture(&mut self, x: usize, y: usize, w: usize, px: &[u8]) {
        for (row, line) in px.chunks_exact(w.max(1) * 4).enumerate().take(self.h.saturating_sub(y)) {
            for (i, p) in line.chunks_exact(4).enumerate().take(self.w.saturating_sub(x)) {
                self.mix(((y + row) * self.w + x + i) * 4, [p[0], p[1], p[2], 255], u32::from(p[3]));
            }
        }
    }
}

#[cfg(all(test, feature = "embed-font"))]
mod tests {
    use super::*;

    fn span(text: &str) -> Span {
        Span { text: text.into(), size: 20.0, bold: false, italic: false, mono: false, raised: false }
    }

    #[test]
    fn text_is_broken_into_lines_and_drawn() {
        let mut press = Press::new(Fonts::embedded());
        let lines = press.set(&[span("one two three four five six seven eight nine ten")], Some(120.0), 28.0, Align::Start);
        assert!(lines.len() > 2 && lines.iter().all(|l| l.height == 28.0));
        assert_eq!(press.set(&[span("a\nb\n\nc")], None, 28.0, Align::Start).len(), 4);
        let dark = Rgba::new(0, 0, 0, 255);
        let mut inked = |s: Span, x: f32, align| {
            let line = press.set(&[s], Some(200.0), 28.0, align).remove(0);
            let mut c = Canvas::new(200, 28, dark);
            press.draw(&line, x, 0.0, Rgba::new(255, 255, 255, 255), &mut c);
            let columns: Vec<usize> = (0..200).filter(|x| (0..28).any(|y| c.px[(y * 200 + x) * 4] > 60)).collect();
            (columns.first().copied(), c.px.iter().step_by(4).map(|v| *v as usize).sum::<usize>())
        };
        let plain = inked(span("Hill"), 0.0, Align::Start);
        assert!(plain.0.unwrap() < 5);
        assert!(inked(Span { bold: true, ..span("Hill") }, 0.0, Align::Start).1 > plain.1 * 11 / 10);
        assert_ne!(inked(Span { italic: true, ..span("Hill") }, 0.0, Align::Start), plain);
        assert!((70..100).contains(&inked(span("Hill"), 0.0, Align::Center).0.unwrap()));
        assert!(inked(span("Hill"), -500.0, Align::Start).0.is_none(), "cut off");
    }
}
