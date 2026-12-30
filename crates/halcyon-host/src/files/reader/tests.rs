use std::io::Write;
use std::path::PathBuf;

use halcyon_ui::render::{ImageSource, paper::Align};

use super::css::{Rule, Sheet};
use super::markup::{self, Piece};
use super::*;

/// A PDF with pages of these sizes, each filled with a grey of its own.
pub fn pdf(pages: &[(u32, u32)]) -> Vec<u8> {
    let kids: String = (0..pages.len()).map(|i| format!("{} 0 R ", 3 + i * 2)).collect();
    let mut objects = vec!["<< /Type /Catalog /Pages 2 0 R >>".to_string(), format!("<< /Type /Pages /Count {} /Kids [{kids}] >>", pages.len())];
    for (i, (w, h)) in pages.iter().enumerate() {
        let draw = format!("0.{} g 0 0 {w} {h} re f", i + 1);
        objects.push(format!("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {w} {h}] /Contents {} 0 R >>", 4 + i * 2));
        objects.push(format!("<< /Length {} >>\nstream\n{draw}\nendstream", draw.len()));
    }
    let mut out = "%PDF-1.4\n".to_string();
    let mut places = Vec::new();
    for (i, o) in objects.iter().enumerate() {
        places.push(out.len());
        out += &format!("{} 0 obj\n{o}\nendobj\n", i + 1);
    }
    let table = out.len();
    out += &format!("xref\n0 {}\n0000000000 65535 f \n", places.len() + 1);
    places.iter().for_each(|p| out += &format!("{p:010} 00000 n \n"));
    out += &format!("trailer << /Size {} /Root 1 0 R >>\nstartxref\n{table}\n%%EOF\n", places.len() + 1);
    out.into_bytes()
}

fn book(chapters: &[&str], spine: &str, more: &[(&str, &[u8])]) -> Vec<u8> {
    let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    let mut put = |name: &str, bytes: &[u8]| {
        zip.start_file(name, zip::write::SimpleFileOptions::default()).unwrap();
        zip.write_all(bytes).unwrap();
    };
    put("META-INF/container.xml", br#"<container xmlns="urn:oasis:names:tc:opendocument:xmlns:container"><rootfiles><rootfile full-path="OPS/book.opf"/></rootfiles></container>"#);
    let items: String = (0..chapters.len()).map(|i| format!(r#"<item id="c{i}" href="text/part%20{i}.xhtml"/>"#)).collect();
    let refs: String = (0..chapters.len()).map(|i| format!(r#"<itemref idref="c{i}"/>"#)).collect();
    put("OPS/book.opf", format!(r#"<package xmlns="http://www.idpf.org/2007/opf"><manifest>{items}</manifest><spine {spine}>{refs}</spine></package>"#).as_bytes());
    for (i, c) in chapters.iter().enumerate() {
        put(&format!("OPS/text/part {i}.xhtml"), c.as_bytes());
    }
    more.iter().for_each(|(name, bytes)| put(name, bytes));
    zip.finish().unwrap().into_inner()
}

struct Folder(PathBuf);

impl Folder {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("halcyon-reader-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }

    fn put(&self, name: &str, bytes: &[u8]) -> PathBuf {
        let path = self.0.join(name);
        std::fs::write(&path, bytes).unwrap();
        path
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Until all that it asks for is there.
fn settle(r: &mut Reader, icons: &Icons) {
    let end = Instant::now() + Duration::from_secs(60);
    loop {
        r.frame(icons, &mut Vec::new());
        if r.trouble.is_some() || r.all && r.asked.is_empty() {
            return;
        }
        assert!(Instant::now() < end, "it takes too long");
        std::thread::sleep(Duration::from_millis(5));
    }
}

const TALL: (u32, u32) = (200, 300);

#[test]
fn pages_are_turned_one_by_one_and_stop_at_the_ends() {
    let (dir, icons) = (Folder::new("turn"), Icons::default());
    let mut r = Reader::open(&dir.put("a.pdf", &pdf(&[TALL; 6])), 0, false);
    settle(&mut r, &icons);
    assert_eq!((r.says().as_str(), r.part(), r.two()), ("Page 1 of 6", 0.0, Some(false)));
    assert_eq!(r.shown()[0].1, (1024, 1536));
    assert!(!r.turn(false));
    let first = r.shown();
    for _ in 0..5 {
        assert!(r.turn(true));
        settle(&mut r, &icons);
    }
    assert!(!r.turn(true) && r.shown() != first);
    assert_eq!((r.says().as_str(), r.part()), ("Page 6 of 6", 1.0));
    assert!(r.pages.len() <= 3, "others are not kept");
    // The page that is seen stays until the next one is there.
    r.at = 0;
    let last = r.shown();
    r.frame(&icons, &mut Vec::new());
    assert_eq!(r.shown(), last);
    let mut r = Reader::open(&dir.put("b.pdf", &pdf(&[TALL; 2])), 40, false);
    settle(&mut r, &icons);
    assert_eq!(r.says(), "Page 2 of 2", "it has become shorter");
}

#[test]
fn two_pages_lie_side_by_side_but_not_the_cover_or_a_wide_one() {
    let (dir, icons) = (Folder::new("two"), Icons::default());
    let wide = (400, 300);
    let mut r = Reader::open(&dir.put("a.pdf", &pdf(&[TALL, TALL, TALL, TALL, wide, TALL, TALL, TALL])), 0, true);
    settle(&mut r, &icons);
    let mut seen = vec![(r.says(), r.shown().len())];
    while r.turn(true) {
        settle(&mut r, &icons);
        seen.push((r.says(), r.shown().len()));
    }
    let of = |s: &str, n| (format!("{s} of 8"), n);
    assert_eq!(seen, [of("Page 1", 1), of("Pages 2–3", 2), of("Page 4", 1), of("Page 5", 1), of("Pages 6–7", 2), of("Page 8", 1)]);
    let mut back = vec![(r.says(), r.shown().len())];
    while r.turn(false) {
        settle(&mut r, &icons);
        back.push((r.says(), r.shown().len()));
    }
    back.reverse();
    assert_eq!(back, seen);
    r.turn(true);
    r.set_two(false);
    settle(&mut r, &icons);
    assert_eq!((r.says(), r.shown().len()), of("Page 2", 1));
}

#[test]
fn what_cannot_be_read_says_so() {
    let (dir, icons) = (Folder::new("bad"), Icons::default());
    for (name, bytes) in [("a.pdf", b"not a pdf".as_slice()), ("a.epub", b"PK"), ("empty.epub", b"")] {
        let mut r = Reader::open(&dir.put(name, bytes), 0, false);
        settle(&mut r, &icons);
        assert_eq!((r.says().as_str(), r.two(), r.ready()), (DAMAGED, None, true), "{name}");
    }
    let locked = br#"<encryption><CipherReference URI="OPS/text/part%200.xhtml"/></encryption>"#;
    let mut r = Reader::open(&dir.put("locked.epub", &book(&["<p>x</p>"], "", &[("META-INF/encryption.xml", locked)])), 0, false);
    settle(&mut r, &icons);
    assert_eq!(r.says(), LOCKED);
}

#[test]
fn a_book_is_put_on_pages() {
    let (dir, icons) = (Folder::new("book"), Icons::default());
    let mut cover = std::io::Cursor::new(Vec::new());
    image::RgbImage::from_pixel(60, 80, image::Rgb([200, 10, 10])).write_to(&mut cover, image::ImageFormat::Png).unwrap();
    let long = format!("<html><head><title>no</title></head><body><h1>One</h1>{}</body></html>", "<p>Some words that make a line, and more of them after that one.</p>".repeat(60));
    let bytes = book(&[r#"<body><img src="../a%20cover.png"/></body>"#, &long, "", "<p>The end</p>"], r#"page-progression-direction="rtl""#, &[("OPS/a cover.png", cover.get_ref())]);
    let path = dir.put("a.epub", &bytes);
    let mut b = book::Book::open(std::fs::File::open(&path).unwrap()).unwrap();
    while !b.pages().1 {
        b.more();
    }
    let n = b.pages().0;
    assert!((5..12).contains(&n), "{n}");
    let red = |px: &Pixels, x: usize, y: usize| px.2[(y * px.0 + x) * 4] > 150 && px.2[(y * px.0 + x) * 4 + 1] < 50;
    let cover = b.draw(0);
    assert!(red(&cover, 5, 768) && red(&cover, cover.0 - 5, 768), "it fills the page");
    let ink = |px: Pixels| px.2.chunks_exact(4).filter(|p| p[0] > 120).count();
    assert!(ink(b.draw(1)) > 5000 && ink(b.draw(n - 1)) > 100);
    let mut r = Reader::open(&path, 1, true);
    settle(&mut r, &icons);
    let (left, right) = (r.shown()[0].0.clone(), r.shown()[1].0.clone());
    assert_eq!((&r.pages[&2].0, &r.pages[&1].0), (&left, &right), "from right to left");
}

fn text(p: &Piece) -> String {
    if let Piece::Text(t) = p { t.spans.iter().map(|s| s.text.as_str()).collect() } else { format!("{p:?}") }
}

#[test]
fn a_chapter_is_read_with_its_looks_and_mistakes() {
    let mut sheet = Sheet::default();
    sheet.add("/* p { */ @media all { .slant, p .no { font-style: italic } } p.mid { text-align:center !important } .gone{display:none}");
    assert_eq!(sheet.of("p", "mid slant"), Rule { italic: Some(true), align: Some(Align::Center), ..Rule::default() });
    let html = "<?xml version='1.0'?><html><head><title/><style>p{}</style></head><body><h2>A\n  title</h2><p class='mid'>One &amp;\u{a0}<i>two</i>\n three<br/>four</p>\
        <p class=gone>hidden</p><script>if (a < b) '<p>'</script><ol start='3'><li>x</li><li><b>y</b></li></ol><p/><a id='x'/><pre>\n  a\n b</pre><hr/><img src='p.png'/><p>open <b>bold<p>next</p>";
    let pieces = markup::read(html, &sheet);
    let texts: Vec<String> = pieces.iter().map(text).collect();
    assert_eq!(texts, ["A title", "One &\u{a0}two three\nfour", "x", "y", "  a\n b", "Line", "Picture(\"p.png\")", "open bold", "next"]);
    let of = |i: usize| if let Piece::Text(t) = &pieces[i] { t.clone() } else { panic!() };
    assert!(of(0).heading && of(1).align == Align::Center);
    assert_eq!(of(1).spans.iter().map(|s| s.italic).collect::<Vec<_>>(), [false, true, false]);
    assert_eq!((of(2).marker.as_deref(), of(3).marker.as_deref(), of(3).depth), (Some("3."), Some("4."), 1));
    assert!(of(3).spans[0].bold && of(4).spans[0].mono && of(4).marker.is_none());
}

/// Real files, from a folder of the tester's own: only numbers are said about them.
#[test]
#[ignore = "reads the documents in $HALCYON_DOCS and writes pages to $HALCYON_DOCS_OUT"]
fn real_documents() {
    let from = std::env::var("HALCYON_DOCS").unwrap();
    let out = std::env::var("HALCYON_DOCS_OUT").map(PathBuf::from).ok();
    let mut files: Vec<PathBuf> = std::fs::read_to_string(from).unwrap().lines().map(PathBuf::from).filter(|p| reads(p)).collect();
    files.sort();
    for (i, file) in files.iter().enumerate() {
        let mut icons = Icons::default();
        let t = Instant::now();
        let mut r = Reader::open(file, 0, false);
        let mut first = None;
        while !(r.trouble.is_some() || r.all && r.asked.is_empty()) && t.elapsed() < Duration::from_secs(20) {
            r.frame(&icons, &mut Vec::new());
            if first.is_none() && r.ready() {
                first = Some(t.elapsed().as_millis());
            }
            std::thread::sleep(Duration::from_millis(2));
        }
        println!("{i} {} first {first:?} ms, all {} ms: {}{}", extension(file), t.elapsed().as_millis(), r.says(), if r.all || r.trouble.is_some() { "" } else { " UNFINISHED" });
        let Some(out) = &out else { continue };
        for at in [0, r.known / 3, r.known / 2] {
            r.at = at;
            let t = Instant::now();
            while !r.pages.contains_key(&at) && r.trouble.is_none() && t.elapsed() < Duration::from_secs(10) {
                r.frame(&icons, &mut Vec::new());
                std::thread::sleep(Duration::from_millis(2));
            }
            if let Some(p) = r.pages.get(&at).and_then(|p| icons.picture(&p.0)) {
                let [w, h] = p.size();
                image::save_buffer(out.join(format!("{i:03}-{at:04}.png")), p.rgba(), w, h, image::ColorType::Rgba8).unwrap();
            }
        }
    }
}

#[test]
fn comic_pages_follow_numeric_order_and_share_the_layout_toggle() {
    let dir = Folder::new("comic");
    let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    for (name, width) in [("a/10.png", 3), ("a/2.PNG", 2), ("a/1.png", 1), ("a/._1.png", 1)] {
        zip.start_file(name, zip::write::SimpleFileOptions::default()).unwrap();
        let mut data = std::io::Cursor::new(Vec::new());
        image::RgbaImage::new(width, 4).write_to(&mut data, image::ImageFormat::Png).unwrap();
        zip.write_all(data.get_ref()).unwrap();
    }
    let file = dir.put("pages.CBZ", &zip.finish().unwrap().into_inner());
    assert!(reads(&file));
    let icons = Icons::default();
    let mut r = Reader::open(&file, 0, true);
    settle(&mut r, &icons);
    assert_eq!(r.two(), Some(true));
    assert_eq!(r.shown().len(), 1);
    assert!(r.turn(true));
    settle(&mut r, &icons);
    assert_eq!(r.shown().iter().map(|p| p.1).collect::<Vec<_>>(), [(768, 1536), (1152, 1536)]);
    r.set_two(false);
    settle(&mut r, &icons);
    assert_eq!(r.shown().len(), 1);
}
