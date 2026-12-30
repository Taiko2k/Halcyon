//! PDF files, drawn by hayro.

use hayro::hayro_interpret::InterpreterSettings;
use hayro::hayro_syntax::{LoadPdfError, Pdf};
use hayro::vello_cpu::color::palette::css::WHITE;
use hayro::{PixmapSettings, RenderCache, RenderSettings, render};

use super::{DAMAGED, Document, LOCKED, LONG, Pixels};

struct Pages<'a> {
    pdf: &'a Pdf,
    cache: RenderCache<'a>,
    /// Pages drawn with it: it only ever grows.
    drawn: usize,
}

/// The letter shapes of so many pages are kept.
const KEPT: usize = 40;

pub fn with(bytes: Vec<u8>, serve: impl FnOnce(&mut dyn Document)) -> Result<(), &'static str> {
    let pdf = Pdf::new(bytes).map_err(|e| if matches!(e, LoadPdfError::Decryption(_)) { LOCKED } else { DAMAGED })?;
    if pdf.pages().is_empty() {
        return Err(DAMAGED);
    }
    serve(&mut Pages { pdf: &pdf, cache: RenderCache::new(), drawn: 0 });
    Ok(())
}

impl Document for Pages<'_> {
    fn pages(&self) -> (usize, bool) {
        (self.pdf.pages().len(), true)
    }

    fn draw(&mut self, page: usize) -> Pixels {
        if self.drawn >= KEPT {
            (self.cache, self.drawn) = (RenderCache::new(), 0);
        }
        self.drawn += 1;
        let page = &self.pdf.pages()[page];
        let (w, h) = page.render_dimensions();
        let scale = LONG as f32 / w.max(h).max(1.0);
        // Very long ones still have a width.
        let settings = PixmapSettings { x_scale: scale.max(1.0 / w.max(0.01)), y_scale: scale.max(1.0 / h.max(0.01)), bg_color: WHITE };
        let map = render(page, &self.cache, &InterpreterSettings::default(), &RenderSettings::default(), &settings);
        // On white nothing is left to shine through, so premultiplied or not is the same.
        (usize::from(map.width()), usize::from(map.height()), map.data_as_u8_slice().to_vec())
    }
}
