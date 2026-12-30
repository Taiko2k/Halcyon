//! EPUB books: a zip with chapters in XHTML (EPUB 3, https://www.w3.org/TR/epub-33/). They are put on
//! pages of our own. Chapters are read one by one, so that the first page is there at once; those
//! that were read last stay.

use std::collections::HashMap;
use std::fs::File;
use std::io::{BufReader, Cursor, Read};
use std::sync::Arc;

use halcyon_ui::Fonts;
use halcyon_ui::display::Rgba;
use halcyon_ui::render::paper::{Align, Canvas, Line, Press, Span};
use zip::ZipArchive;

use super::css::Sheet;
use super::markup::{self, Piece, SIZE, Text};
use super::{DAMAGED, Document, LOCKED, LONG, Pixels};

const PAGE: [usize; 2] = [1152, LONG];
const EDGE: [usize; 2] = [104, 110];
const WIDTH: f32 = (PAGE[0] - 2 * EDGE[0]) as f32;
const HEIGHT: f32 = (PAGE[1] - 2 * EDGE[1]) as f32;
const LEADING: f32 = 1.5;
/// Between paragraphs, and in lists.
const GAP: f32 = SIZE * 0.75;
const CLOSE: f32 = SIZE * 0.25;
const STEP: f32 = SIZE * 1.6;
const DEEPEST: usize = 5;

const PAPER: Rgba = Rgba::new(16, 15, 18, 255);
const INK: Rgba = Rgba::new(226, 222, 232, 255);
const BRIGHT: Rgba = Rgba::new(255, 255, 255, 255);
const QUIET: Rgba = Rgba::new(255, 255, 255, 60);

/// The most that is unpacked of one file in the book, bytes, and the largest side of a picture, px.
const MOST: u64 = 64 << 20;
const MOST_SIDE: u32 = 12_000;
/// Chapters whose pages stay.
const KEPT: usize = 3;

#[derive(Clone)]
enum What {
    Line { line: Line, x: f32, bright: bool },
    Picture { from: String, w: usize, h: usize },
    Rule,
}

type Page = Vec<(f32, What)>;

pub struct Book {
    zip: ZipArchive<BufReader<File>>,
    /// The files of the chapters, in the order of reading, and how many pages the first ones have.
    chapters: Vec<String>,
    counts: Vec<usize>,
    leftwards: bool,
    sheets: HashMap<String, String>,
    /// The last one was used last.
    kept: Vec<(usize, Arc<Vec<Page>>)>,
    press: Press,
}

impl Book {
    pub fn open(file: File) -> Result<Self, &'static str> {
        let mut zip = ZipArchive::new(BufReader::new(file)).map_err(|_| DAMAGED)?;
        let mut xml = |name: &str| bytes(&mut zip, name).map(|b| words(&b));
        // Fonts may be scrambled without the book being locked.
        if let Some(x) = xml("META-INF/encryption.xml")
            && let Ok(doc) = parse(&x)
            && doc.descendants().filter(|n| n.tag_name().name() == "CipherReference").filter_map(|n| n.attribute("URI")).any(|u| [".xhtml", ".html", ".htm", ".xml"].iter().any(|e| u.to_lowercase().ends_with(e)))
        {
            return Err(LOCKED);
        }
        let container = xml("META-INF/container.xml").ok_or(DAMAGED)?;
        let root = parse(&container).ok().and_then(|d| d.descendants().find_map(|n| n.attribute("full-path").map(str::to_string))).ok_or(DAMAGED)?;
        let package = xml(&root).ok_or(DAMAGED)?;
        let package = parse(&package).map_err(|_| DAMAGED)?;
        let files: HashMap<&str, &str> = package.descendants().filter(|n| n.tag_name().name() == "item").filter_map(|n| Some((n.attribute("id")?, n.attribute("href")?))).collect();
        let spine = package.descendants().filter(|n| n.tag_name().name() == "itemref").filter_map(|n| n.attribute("idref"));
        let chapters: Vec<String> = spine.filter_map(|id| files.get(id)).map(|href| beside(&root, href)).collect();
        if chapters.is_empty() {
            return Err(DAMAGED);
        }
        let leftwards = package.descendants().any(|n| n.tag_name().name() == "spine" && n.attribute("page-progression-direction") == Some("rtl"));
        Ok(Self { zip, leftwards, chapters, counts: Vec::new(), sheets: HashMap::new(), kept: Vec::new(), press: Press::new(Fonts::embedded()) })
    }

    fn chapter(&mut self, i: usize) -> Arc<Vec<Page>> {
        if let Some(at) = self.kept.iter().position(|k| k.0 == i) {
            let was = self.kept.remove(at);
            self.kept.push(was);
        } else {
            let pages = Arc::new(self.lay_out(i));
            if self.kept.len() >= KEPT {
                self.kept.remove(0);
            }
            self.kept.push((i, pages));
        }
        self.kept.last().unwrap().1.clone()
    }

    fn lay_out(&mut self, i: usize) -> Vec<Page> {
        let name = self.chapters[i].clone();
        // A picture can be a chapter.
        if picture_name(&name) {
            return self.put(&name, vec![Piece::Picture(format!("/{name}"))]);
        }
        let Some(html) = bytes(&mut self.zip, &name).map(|b| words(&b)) else { return Vec::new() };
        let mut sheet = Sheet::default();
        let (links, own) = markup::styles(&html);
        for link in links {
            let link = beside(&name, &link);
            if !self.sheets.contains_key(&link) {
                let css = bytes(&mut self.zip, &link).map(|b| words(&b)).unwrap_or_default();
                self.sheets.insert(link.clone(), css);
            }
            sheet.add(&self.sheets[&link]);
        }
        sheet.add(&own);
        self.put(&name, markup::read(&html, &sheet))
    }

    /// Puts the pieces on pages.
    fn put(&mut self, name: &str, pieces: Vec<Piece>) -> Vec<Page> {
        let alone = pieces.iter().filter(|p| !matches!(p, Piece::NewPage)).count() == 1;
        let mut pages: Vec<Page> = vec![Vec::new()];
        let mut y = 0.0;
        // Where the last heading began, if nothing has come after it yet.
        let mut heading: Option<usize> = None;
        fn next(pages: &mut Vec<Page>, y: &mut f32) {
            if !pages.last().unwrap().is_empty() {
                pages.push(Vec::new());
            }
            *y = 0.0;
        }
        for piece in pieces {
            match piece {
                Piece::NewPage => next(&mut pages, &mut y),
                Piece::Line => {
                    if y + SIZE * 2.0 > HEIGHT {
                        next(&mut pages, &mut y);
                    }
                    pages.last_mut().unwrap().push((y + SIZE, What::Rule));
                    y += SIZE * 2.0;
                }
                Piece::Picture(from) => {
                    let from = beside(name, &from);
                    let Some((w, h)) = self.size(&from) else { continue };
                    let (w, h) = (w as f32, h as f32);
                    // One that has the page to itself fills it.
                    let k = if alone { (PAGE[0] as f32 / w).min(PAGE[1] as f32 / h) } else { (WIDTH / w).min(HEIGHT / h).min(2.0) };
                    let (w, h) = ((w * k).max(1.0), (h * k).max(1.0));
                    if !alone && y + h > HEIGHT + 0.5 {
                        next(&mut pages, &mut y);
                    }
                    let top = if alone { (PAGE[1] as f32 - h) * 0.5 - EDGE[1] as f32 } else { y };
                    pages.last_mut().unwrap().push((top, What::Picture { from, w: w as usize, h: h as usize }));
                    y += h + GAP;
                    heading = None;
                }
                Piece::Text(t) => {
                    if t.close && y > 0.0 {
                        y -= GAP - CLOSE;
                    }
                    if t.heading && y > 0.0 {
                        y += GAP;
                    }
                    let inset = t.depth.min(DEEPEST) as f32 * STEP;
                    let lines = self.lines(&t, WIDTH - inset);
                    let first: f32 = lines.iter().take(2).map(|l| l.height).sum();
                    // At least two lines of it, and a heading not without what comes after it.
                    if y > 0.0 && y + first + if t.heading { SIZE * LEADING * 2.0 } else { 0.0 } > HEIGHT {
                        let with = heading.filter(|at| *at > 0).map(|at| pages.last_mut().unwrap().split_off(at));
                        next(&mut pages, &mut y);
                        if let Some(with) = with.filter(|w| !w.is_empty()) {
                            let top = with[0].0;
                            let end = with.iter().map(|(at, w)| at - top + if let What::Line { line, .. } = w { line.height } else { 0.0 }).fold(0.0, f32::max);
                            pages.last_mut().unwrap().extend(with.into_iter().map(|(at, w)| (at - top, w)));
                            y = end + GAP;
                        }
                        heading = None;
                    }
                    let (page, start) = (pages.len(), pages.last().unwrap().len());
                    if let Some(m) = &t.marker {
                        let height = lines.first().map_or(SIZE * LEADING, |l| l.height);
                        let span = Span { text: m.clone(), size: SIZE, bold: false, italic: false, mono: false, raised: false };
                        let marker = self.press.set(&[span], Some(STEP * 0.8), height, Align::Right);
                        let x = (inset - STEP).max(0.0);
                        pages.last_mut().unwrap().extend(marker.into_iter().take(1).map(|line| (y, What::Line { line, x, bright: false })));
                    }
                    for line in lines {
                        if y > 0.0 && y + line.height > HEIGHT {
                            next(&mut pages, &mut y);
                        }
                        let height = line.height;
                        pages.last_mut().unwrap().push((y, What::Line { line, x: inset, bright: t.heading }));
                        y += height;
                    }
                    y += GAP;
                    heading = (t.heading && pages.len() == page).then(|| heading.unwrap_or(start));
                }
            }
        }
        if pages.last().is_some_and(Vec::is_empty) {
            pages.pop();
        }
        pages
    }

    fn lines(&mut self, t: &Text, width: f32) -> Vec<Line> {
        let size = t.spans.iter().map(|s| s.size).fold(0.0, f32::max);
        let leading = if t.heading { 1.25 } else { LEADING };
        self.press.set(&t.spans, Some(width), (size * leading).round(), t.align)
    }

    fn size(&mut self, name: &str) -> Option<(u32, u32)> {
        let bytes = bytes(&mut self.zip, name)?;
        let size = image::ImageReader::new(Cursor::new(&bytes)).with_guessed_format().ok()?.into_dimensions().ok()?;
        (size.0.min(size.1) > 0 && size.0.max(size.1) <= MOST_SIDE).then_some(size)
    }

    fn picture(&mut self, name: &str, w: usize, h: usize) -> Option<Vec<u8>> {
        let bytes = bytes(&mut self.zip, name)?;
        let picture = decode(&bytes)?;
        Some(picture.resize_exact(w as u32, h as u32, image::imageops::FilterType::Triangle).into_rgba8().into_raw())
    }

    /// The chapter of a page, and the place in it.
    fn find(&self, page: usize) -> Option<(usize, usize)> {
        let mut before = 0;
        for (i, n) in self.counts.iter().enumerate() {
            if page < before + n {
                return Some((i, page - before));
            }
            before += n;
        }
        None
    }
}

impl Document for Book {
    fn pages(&self) -> (usize, bool) {
        (self.counts.iter().sum(), self.counts.len() == self.chapters.len())
    }

    fn leftwards(&self) -> bool {
        self.leftwards
    }

    fn more(&mut self) {
        let i = self.counts.len();
        // One that can't be read has no pages, and the others are still there.
        let pages = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| self.lay_out(i))).unwrap_or_default();
        self.counts.push(pages.len());
        // Those that are being read are not pushed out by those that are only counted.
        if self.kept.len() < KEPT {
            self.kept.push((i, Arc::new(pages)));
        }
    }

    fn draw(&mut self, page: usize) -> Pixels {
        let mut on = Canvas::new(PAGE[0], PAGE[1], PAPER);
        if let Some((chapter, page)) = self.find(page) {
            for (y, what) in self.chapter(chapter).get(page).into_iter().flatten() {
                let y = y + EDGE[1] as f32;
                match what {
                    What::Line { line, x, bright } => self.press.draw(line, EDGE[0] as f32 + x, y, if *bright { BRIGHT } else { INK }, &mut on),
                    What::Rule => on.fill(PAGE[0] / 2 - 90, y as usize, 180, 2, QUIET),
                    What::Picture { from, w, h } => {
                        if let Some(px) = self.picture(from, *w, *h) {
                            on.picture((PAGE[0] - w.min(&PAGE[0])) / 2, y.max(0.0) as usize, *w, &px);
                        }
                    }
                }
            }
        }
        (on.w, on.h, on.px)
    }
}

fn picture_name(name: &str) -> bool {
    [".jpg", ".jpeg", ".png", ".gif", ".webp"].iter().any(|e| name.to_lowercase().ends_with(e))
}

fn bytes(zip: &mut ZipArchive<BufReader<File>>, name: &str) -> Option<Vec<u8>> {
    // Some books don't take the difference between large and small letters seriously.
    let i = zip.index_for_name(name).or_else(|| {
        let found = zip.file_names().flatten().find(|n| n.eq_ignore_ascii_case(name))?.into_owned();
        zip.index_for_name(&found)
    })?;
    let mut out = Vec::new();
    let n = zip.by_index(i).ok()?.take(MOST + 1).read_to_end(&mut out).ok()?;
    (n as u64 <= MOST).then_some(out)
}

/// UTF-8 or UTF-16, as the standard has it.
fn words(bytes: &[u8]) -> String {
    let wide = |of: fn([u8; 2]) -> u16| char::decode_utf16(bytes[2..].chunks_exact(2).map(|p| of([p[0], p[1]]))).map(|c| c.unwrap_or('\u{FFFD}')).collect();
    match bytes {
        [0xFF, 0xFE, ..] => wide(u16::from_le_bytes),
        [0xFE, 0xFF, ..] => wide(u16::from_be_bytes),
        _ => String::from_utf8_lossy(bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(bytes)).into_owned(),
    }
}

fn parse(xml: &str) -> Result<roxmltree::Document<'_>, roxmltree::Error> {
    roxmltree::Document::parse_with_options(xml, roxmltree::ParsingOptions { allow_dtd: true, ..Default::default() })
}

/// The name in the zip of what a file in it means by an address.
fn beside(file: &str, address: &str) -> String {
    let address = address.split(['#', '?']).next().unwrap_or_default();
    let mut plain = Vec::new();
    let mut rest = address.as_bytes();
    while let [first, after @ ..] = rest {
        let hex = |b: &u8| (*b as char).to_digit(16).map(|d| d as u8);
        if let (b'%', [a, b, tail @ ..]) = (first, after)
            && let (Some(a), Some(b)) = (hex(a), hex(b))
        {
            plain.push(a * 16 + b);
            rest = tail;
        } else {
            plain.push(*first);
            rest = after;
        }
    }
    let address = String::from_utf8_lossy(&plain).into_owned();
    let mut way: Vec<&str> = if address.starts_with('/') { Vec::new() } else { file.split('/').collect() };
    way.pop();
    for step in address.split('/') {
        match step {
            "" | "." => {}
            ".." => drop(way.pop()),
            _ => way.push(step),
        }
    }
    way.join("/")
}

fn decode(bytes: &[u8]) -> Option<image::DynamicImage> {
    let mut reader = image::ImageReader::new(Cursor::new(bytes)).with_guessed_format().ok()?;
    let mut limits = image::Limits::default();
    (limits.max_image_width, limits.max_image_height) = (Some(MOST_SIDE), Some(MOST_SIDE));
    reader.limits(limits);
    reader.decode().ok()
}

pub struct Comic {
    zip: ZipArchive<BufReader<File>>,
    pages: Vec<String>,
}

impl Comic {
    pub fn open(file: File) -> Result<Self, &'static str> {
        let zip = ZipArchive::new(BufReader::new(file)).map_err(|_| DAMAGED)?;
        let mut pages: Vec<_> = zip.file_names().flatten()
            .filter(|name| (picture_name(name) || name.to_lowercase().ends_with(".bmp"))
                && !name.split('/').any(|part| part.starts_with('.') || part == "__MACOSX"))
            .map(|name| name.into_owned()).collect();
        if pages.is_empty() {
            return Err(DAMAGED);
        }
        pages.sort_by_cached_key(|name| page_key(name));
        Ok(Self { zip, pages })
    }
}

// Compare digit runs by significant length then digits, even for very long numbers.
fn page_key(name: &str) -> Vec<(usize, String)> {
    name.as_bytes()
        .chunk_by(|a, b| a.is_ascii_digit() == b.is_ascii_digit())
        .map(|run| {
            // ASCII digits always start and end at UTF-8 boundaries.
            let part = std::str::from_utf8(run).unwrap();
            if run[0].is_ascii_digit() {
                let digits = part.trim_start_matches('0');
                (digits.len() + 1, digits.to_owned())
            } else {
                (0, part.to_lowercase())
            }
        })
        .collect()
}

impl Document for Comic {
    fn pages(&self) -> (usize, bool) {
        (self.pages.len(), true)
    }

    fn draw(&mut self, page: usize) -> Pixels {
        let Some(image) = bytes(&mut self.zip, &self.pages[page]).and_then(|data| decode(&data)) else {
            return Pixels::default();
        };
        let side = LONG as u32;
        let mut rgba = image.resize(side, side, image::imageops::FilterType::Triangle).into_rgba8();
        for pixel in rgba.pixels_mut() {
            let alpha = pixel[3] as u16;
            for channel in &mut pixel.0[..3] {
                *channel = (255 - (255 - *channel as u16) * alpha / 255) as u8;
            }
            pixel[3] = 255;
        }
        (rgba.width() as usize, rgba.height() as usize, rgba.into_raw())
    }
}
