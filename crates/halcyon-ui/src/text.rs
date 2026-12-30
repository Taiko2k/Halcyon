//! Text shaping and measuring (cosmic-text) producing glyph runs for the display list.
//! Shaping uses an explicit ordered font set shared by the module and renderer.

use crate::display::*;
use crate::theme::TextStyle;
use cosmic_text::{
    Attrs, Buffer, Family, FeatureTag, FontFeatures, FontSystem, Metrics, Shaping, Weight, Wrap,
    fontdb,
};
use std::sync::Arc;

pub const FONT_PATH_ADWAITA_SANS: &str = "/usr/share/fonts/Adwaita/AdwaitaSans-Regular.ttf";

#[cfg(feature = "embed-font")]
use std::sync::LazyLock;

#[cfg(feature = "embed-font")]
pub static EMBEDDED_ADWAITA_SANS: &[u8] = include_bytes!("../fonts/AdwaitaSans-Regular.ttf");

/// The family of the embedded font whose letters are all equally wide, for numbers in columns.
pub const MONO: &str = "Adwaita Mono";

#[cfg(feature = "embed-font")]
static EMBEDDED_MONO: &[u8] = include_bytes!("../fonts/AdwaitaMono-Regular.ttf");

#[cfg(feature = "embed-font")]
static EMBEDDED_CJK: &[u8] = include_bytes!("../fonts/NotoSansCJKjp-Regular.otf");

// Used where they are in the program: a copy of the Japanese font alone would take 16 MB, in the
// host and in every module.
#[cfg(feature = "embed-font")]
static EMBEDDED: LazyLock<FontTable> =
    LazyLock::new(|| FontTable::new(vec![Arc::new(EMBEDDED_ADWAITA_SANS), Arc::new(EMBEDDED_CJK), Arc::new(EMBEDDED_MONO)]));

/// The bytes of a font file: read from somewhere, or part of the program.
pub type FontBlob = Arc<dyn AsRef<[u8]> + Send + Sync>;

/// Immutable font data and face IDs, shared by every UI in a host or Wasm instance.
struct FontTable {
    db: fontdb::Database,
    ids: Vec<Option<fontdb::ID>>,
    blobs: Vec<FontBlob>,
    info: FontTableInfo,
}

impl FontTable {
    fn new(blobs: Vec<FontBlob>) -> Self {
        let mut db = fontdb::Database::new();
        let mut ids = Vec::new();
        for b in &blobs {
            let faces = db.load_font_source(fontdb::Source::Binary(b.clone()));
            ids.push(faces.first().copied());
            for &face in faces.iter().skip(1) {
                db.remove_face(face);
            }
        }
        let family = ids
            .first()
            .copied()
            .flatten()
            .and_then(|id| db.face(id))
            .and_then(|f| f.families.first().map(|(n, _)| n.clone()))
            .unwrap_or_else(|| "sans-serif".into());
        db.set_sans_serif_family(family.clone());
        let info = FontTableInfo {
            family,
            hash: font_table_hash(blobs.iter().map(|b| (**b).as_ref())),
        };
        Self { db, ids, blobs, info }
    }
}

pub struct Fonts {
    pub(crate) sys: FontSystem,
    /// Fontdb ID of each entry, indexed by the display list's FontId.
    ids: Vec<Option<fontdb::ID>>,
    blobs: Vec<FontBlob>,
    table: FontTableInfo,
}

impl Fonts {
    /// First face of each blob, in fallback order. Index zero is the default UI font.
    pub fn new(blobs: Vec<Vec<u8>>) -> Self {
        Self::from_table(&FontTable::new(blobs.into_iter().map(|b| Arc::new(b) as FontBlob).collect()))
    }

    fn from_table(table: &FontTable) -> Self {
        Self {
            sys: FontSystem::new_with_locale_and_db("en-US".into(), table.db.clone()),
            ids: table.ids.clone(),
            blobs: table.blobs.clone(),
            table: table.info.clone(),
        }
    }

    #[cfg(feature = "embed-font")]
    pub fn embedded() -> Self {
        Self::from_table(&EMBEDDED)
    }

    pub fn blobs(&self) -> &[FontBlob] {
        &self.blobs
    }

    pub fn table_info(&self) -> &FontTableInfo {
        &self.table
    }

    pub(crate) fn font_index(&self, id: fontdb::ID) -> Option<FontId> {
        self.ids
            .iter()
            .position(|i| *i == Some(id))
            .map(|i| FontId(i as u32))
    }
}

/// A shaped, measured piece of text with its own cosmic-text buffer.
pub struct TextLayout {
    buffer: Buffer,
    key: (String, Option<String>, u32, u16, bool, u32),
    wrap_w: Option<f32>,
    pub size: [f32; 2],
    line_h: f32,
}

impl TextLayout {
    pub fn new(fonts: &mut Fonts) -> Self {
        TextLayout {
            buffer: Buffer::new(&mut fonts.sys, Metrics::new(16.0, 20.0)),
            key: Default::default(),
            wrap_w: None,
            size: [0.0; 2],
            line_h: 20.0,
        }
    }

    /// (Re)shape if the text or style changed; `max_w = Some(w)` wraps at w.
    pub fn layout(
        &mut self,
        fonts: &mut Fonts,
        text: &str,
        st: &TextStyle,
        max_w: Option<f32>,
    ) -> [f32; 2] {
        let style_changed = self.key.0 != text
            || self.key.1 != st.family
            || self.key.2 != st.size.to_bits()
            || self.key.3 != st.weight
            || self.key.4 != st.tabular
            || self.key.5 != st.line_height.to_bits();
        if style_changed {
            let lh = (st.size * st.line_height).round().max(1.0);
            self.buffer.set_metrics(Metrics::new(st.size, lh));
            self.line_h = lh;
            let mut feats = FontFeatures::new();
            if st.tabular {
                feats.enable(FeatureTag::new(b"tnum"));
            }
            let attrs = Attrs::new()
                .family(st.family.as_deref().map_or(Family::SansSerif, Family::Name))
                .weight(Weight(st.weight))
                .font_features(feats);
            self.buffer.set_text(text, &attrs, Shaping::Advanced, None);
            self.key = (
                text.to_owned(),
                st.family.clone(),
                st.size.to_bits(),
                st.weight,
                st.tabular,
                st.line_height.to_bits(),
            );
        }
        let want = max_w.map(|w| w.ceil());
        if self.wrap_w != want || style_changed {
            self.buffer.set_wrap(if want.is_some() {
                Wrap::WordOrGlyph
            } else {
                Wrap::None
            });
            self.buffer.set_size(want, None);
            self.wrap_w = want;
        }
        self.buffer.shape_until_scroll(&mut fonts.sys, false);
        let mut w = 0f32;
        let mut lines = 0;
        for run in self.buffer.layout_runs() {
            w = w.max(run.line_w);
            lines += 1;
        }
        self.size = [w.ceil(), lines.max(1) as f32 * self.line_h];
        self.size
    }

    /// Glyph run for the text placed with its top-left at `(x, y)` inside a box of `box_w`
    /// (used for horizontal alignment: 0 left, 0.5 centre, 1 right).
    pub fn glyph_runs(
        &self,
        fonts: &Fonts,
        x: f32,
        y: f32,
        box_w: f32,
        align: f32,
        st: &TextStyle,
    ) -> Vec<GlyphRun> {
        let mut out: Vec<GlyphRun> = Vec::new();
        for run in self.buffer.layout_runs() {
            let ox = x + (box_w - run.line_w) * align;
            let base = y + run.line_y;
            let mut cur: Option<GlyphRun> = None;
            for g in run.glyphs {
                let Some(font) = fonts.font_index(g.font_id) else {
                    continue;
                };
                let gx = g.x + g.x_offset * g.font_size;
                let gy = g.y - g.y_offset * g.font_size;
                if cur.as_ref().is_none_or(|c| {
                    c.font != font || c.size != g.font_size || c.weight != g.font_weight.0
                }) {
                    if let Some(c) = cur.take() {
                        out.push(c);
                    }
                    cur = Some(GlyphRun {
                        font,
                        size: g.font_size,
                        weight: g.font_weight.0,
                        origin: [ox, base],
                        color: st.color,
                        glyphs: vec![],
                    });
                }
                cur.as_mut().unwrap().glyphs.push(Glyph {
                    id: g.glyph_id,
                    x: gx,
                    y: gy,
                });
            }
            out.extend(cur);
        }
        out
    }
}

/// Text in several styles, laid out in one paragraph.
pub struct Rich {
    pub size: [f32; 2],
    pub runs: Vec<GlyphRun>,
    /// Where each part is, line by line, by its place in the list: for what is behind or below it.
    pub boxes: Vec<(usize, Rect)>,
}

/// Wraps at `width`. All lines are `line` px high, whatever is in them.
pub fn rich(fonts: &mut Fonts, parts: &[(&str, TextStyle)], width: f32, line: f32) -> Rich {
    let size = parts.first().map_or(16.0, |p| p.1.size);
    let mut buffer = Buffer::new(&mut fonts.sys, Metrics::new(size, line));
    fn attrs(st: &TextStyle, part: usize, line: f32) -> Attrs<'_> {
        Attrs::new()
            .family(st.family.as_deref().map_or(Family::SansSerif, Family::Name))
            .weight(Weight(st.weight))
            .metrics(Metrics::new(st.size, line))
            .metadata(part)
    }
    let spans = parts.iter().enumerate().map(|(i, (text, st))| (*text, attrs(st, i, line)));
    buffer.set_rich_text(spans, &Attrs::new().family(Family::SansSerif), Shaping::Advanced, None);
    buffer.set_wrap(Wrap::WordOrGlyph);
    buffer.set_size(Some(width.max(1.0)), None);
    buffer.shape_until_scroll(&mut fonts.sys, false);
    let mut out = Rich { size: [0.0, 0.0], runs: Vec::new(), boxes: Vec::new() };
    for (n, run) in buffer.layout_runs().enumerate() {
        out.size = [out.size[0].max(run.line_w), (n + 1) as f32 * line];
        let mut last = None;
        for g in run.glyphs {
            let Some(st) = parts.get(g.metadata).map(|p| &p.1) else { continue };
            match out.boxes.last_mut().filter(|_| last == Some(g.metadata)) {
                Some((_, r)) => r.w = r.w.max(g.x + g.w - r.x),
                None => out.boxes.push((g.metadata, Rect::new(g.x, run.line_top, g.w, line))),
            }
            let Some(font) = fonts.font_index(g.font_id) else { continue };
            let same = |r: &GlyphRun| last == Some(g.metadata) && r.font == font && r.size == g.font_size && r.weight == g.font_weight.0;
            if !out.runs.last().is_some_and(same) {
                out.runs.push(GlyphRun { font, size: g.font_size, weight: g.font_weight.0, origin: [0.0, run.line_y], color: st.color, glyphs: Vec::new() });
            }
            last = Some(g.metadata);
            let (x, y) = (g.x + g.x_offset * g.font_size, g.y - g.y_offset * g.font_size);
            out.runs.last_mut().unwrap().glyphs.push(Glyph { id: g.glyph_id, x, y });
        }
    }
    out
}
