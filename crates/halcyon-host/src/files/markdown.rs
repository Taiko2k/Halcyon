//! Markdown files, read into the pieces that `halcyon_ui::doc` lays out. Nothing is fetched and
//! nothing in the file is run: of HTML only the words stay, and pictures show what they are called.

use halcyon_ui::doc::{Block, Kind, Marker, Span};
use pulldown_cmark::{CodeBlockKind, Event, HeadingLevel, Options, Parser, Tag, TagEnd};

/// How the words that come next look.
#[derive(Clone, Copy, Default)]
struct Face {
    bold: usize,
    emphasis: usize,
    struck: usize,
    link: usize,
}

#[derive(Default)]
struct Reader {
    out: Vec<Block>,
    face: Face,
    spans: Vec<Span>,
    heading: u8,
    quote: u8,
    /// The number of the next item, for each list one is in.
    lists: Vec<Option<u64>>,
    /// For the first block of an item.
    marker: Option<Marker>,
    code: Option<String>,
    /// A block of HTML comes line by line, and a tag may be longer than one.
    html: String,
    rows: Vec<Vec<Vec<Span>>>,
    in_table: bool,
    skip: bool,
}

impl Reader {
    fn push(&mut self, kind: Kind) {
        self.out.push(Block { kind, depth: self.lists.len().min(255) as u8, quote: self.quote, marker: self.marker.take() });
    }

    /// The words so far become a block.
    fn end(&mut self) {
        let spans = std::mem::take(&mut self.spans);
        if spans.iter().any(|s| !s.text.trim().is_empty()) {
            self.push(if self.heading > 0 { Kind::Heading(self.heading, spans) } else { Kind::Text(spans) });
        }
    }

    fn words(&mut self, text: &str, code: bool) {
        let f = self.face;
        let new = Span { text: text.into(), bold: f.bold > 0, emphasis: f.emphasis > 0, struck: f.struck > 0, link: f.link > 0, code };
        match self.spans.last_mut() {
            Some(last) if last.like(&new) => last.text.push_str(text),
            _ => self.spans.push(new),
        }
    }

    fn html(&mut self, html: &str) {
        let words = words_of(html);
        if !words.trim().is_empty() {
            self.words(&words.replace('\n', " "), false);
        }
    }

    fn start(&mut self, tag: Tag) {
        match tag {
            Tag::Paragraph => {}
            Tag::Heading { level, .. } => {
                self.end();
                self.heading = match level { HeadingLevel::H1 => 1, HeadingLevel::H2 => 2, HeadingLevel::H3 => 3, _ => 4 };
            }
            Tag::BlockQuote(_) => {
                self.end();
                self.quote = self.quote.saturating_add(1);
            }
            Tag::CodeBlock(kind) => {
                self.end();
                self.code = Some(String::new());
                // A language is not shown: the code says it.
                let (CodeBlockKind::Fenced(_) | CodeBlockKind::Indented) = kind;
            }
            Tag::List(first) => {
                self.end();
                self.lists.push(first);
            }
            Tag::Item => {
                self.end();
                self.marker = Some(match self.lists.last_mut() {
                    Some(Some(n)) => {
                        *n += 1;
                        Marker::Number(*n - 1)
                    }
                    _ => Marker::Bullet,
                });
            }
            Tag::Table(_) => {
                self.end();
                self.in_table = true;
            }
            Tag::TableHead | Tag::TableRow => self.rows.push(Vec::new()),
            Tag::Strong => self.face.bold += 1,
            Tag::Emphasis => self.face.emphasis += 1,
            Tag::Strikethrough => self.face.struck += 1,
            Tag::Link { .. } => self.face.link += 1,
            Tag::Image { .. } => {
                self.words("Picture: ", false);
                self.face.emphasis += 1;
            }
            Tag::MetadataBlock(_) => self.skip = true,
            _ => {}
        }
    }

    fn finish(&mut self, tag: TagEnd) {
        match tag {
            TagEnd::Heading(_) => {
                self.end();
                self.heading = 0;
            }
            TagEnd::Paragraph => self.end(),
            TagEnd::HtmlBlock => {
                let html = std::mem::take(&mut self.html);
                self.html(&html);
                self.end();
            }
            TagEnd::BlockQuote(_) => {
                self.end();
                self.quote = self.quote.saturating_sub(1);
            }
            TagEnd::CodeBlock => {
                let code = self.code.take().unwrap_or_default();
                self.push(Kind::Code(code.trim_end_matches('\n').into()));
            }
            TagEnd::List(_) => {
                self.end();
                self.lists.pop();
            }
            TagEnd::Item => {
                self.end();
                // One with nothing in it still has its mark.
                if self.marker.is_some() {
                    self.push(Kind::Text(Vec::new()));
                }
            }
            TagEnd::TableCell => {
                let cell = std::mem::take(&mut self.spans);
                if let Some(row) = self.rows.last_mut() {
                    row.push(cell);
                }
            }
            TagEnd::Table => {
                self.in_table = false;
                let rows = std::mem::take(&mut self.rows);
                self.push(Kind::Table(rows));
            }
            TagEnd::Strong => self.face.bold -= 1,
            TagEnd::Emphasis => self.face.emphasis -= 1,
            TagEnd::Strikethrough => self.face.struck -= 1,
            TagEnd::Link => self.face.link -= 1,
            TagEnd::Image => self.face.emphasis -= 1,
            TagEnd::MetadataBlock(_) => self.skip = false,
            _ => {}
        }
    }
}

/// What is between the tags.
fn words_of(html: &str) -> String {
    let (mut out, mut rest) = (String::new(), html);
    while let Some(from) = rest.find('<') {
        out.push_str(&rest[..from]);
        let end = if rest[from..].starts_with("<!--") { rest[from..].find("-->").map(|e| e + 3) } else { rest[from..].find('>').map(|e| e + 1) };
        match end {
            Some(end) => rest = &rest[from + end..],
            None => return out,
        }
    }
    out + rest
}

pub fn read(text: &str) -> Vec<Block> {
    let options = Options::ENABLE_TABLES | Options::ENABLE_STRIKETHROUGH | Options::ENABLE_TASKLISTS | Options::ENABLE_YAML_STYLE_METADATA_BLOCKS;
    let mut r = Reader::default();
    for event in Parser::new_ext(text, options) {
        match event {
            Event::Start(tag) => r.start(tag),
            Event::End(tag) => r.finish(tag),
            _ if r.skip => {}
            Event::Text(t) if r.code.is_some() => r.code.as_mut().unwrap().push_str(&t),
            Event::Text(t) => r.words(&t, false),
            Event::Code(t) => r.words(&t, true),
            Event::Html(t) => r.html.push_str(&t),
            Event::InlineHtml(t) => r.html(&t),
            Event::SoftBreak => r.words(" ", false),
            Event::HardBreak => r.words(if r.in_table { " " } else { "\n" }, false),
            Event::Rule => {
                r.end();
                r.push(Kind::Rule);
            }
            Event::TaskListMarker(done) => r.marker = Some(Marker::Task(done)),
            _ => {}
        }
    }
    r.end();
    r.out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plain(spans: &[Span]) -> String {
        spans.iter().map(|s| s.text.as_str()).collect()
    }

    #[test]
    fn a_document_becomes_blocks() {
        let b = read("---\ntitle: x\n---\n# Tea\n\nBoil **soft** water, *not* `hard`.\nThen [wait](https://tea.example).\n\n- one\n  - [x] two\n- [ ] three\n\n3. a\n4. b\n\n> said\n\n```rust\nfn a() {}\n```\n\n---\n\n| A | B |\n|---|---|\n| 1 | **2** |\n");
        let Kind::Heading(1, h) = &b[0].kind else { panic!("{:?}", b[0]) };
        assert_eq!(plain(h), "Tea");
        let Kind::Text(p) = &b[1].kind else { panic!() };
        assert_eq!(plain(p), "Boil soft water, not hard. Then wait.");
        assert!(p.iter().any(|s| s.bold && s.text == "soft") && p.iter().any(|s| s.emphasis && s.text == "not"));
        assert!(p.iter().any(|s| s.code && s.text == "hard") && p.iter().any(|s| s.link && s.text == "wait"));
        let marks: Vec<_> = b[2..7].iter().map(|b| (b.depth, b.marker.unwrap())).collect();
        assert_eq!(marks, [(1, Marker::Bullet), (2, Marker::Task(true)), (1, Marker::Task(false)), (1, Marker::Number(3)), (1, Marker::Number(4))]);
        assert!(b[7].quote == 1 && matches!(&b[8].kind, Kind::Code(c) if c == "fn a() {}") && b[9].kind == Kind::Rule);
        let Kind::Table(rows) = &b[10].kind else { panic!() };
        assert_eq!(rows.iter().map(|r| r.iter().map(|c| plain(c)).collect::<Vec<_>>()).collect::<Vec<_>>(), [["A", "B"], ["1", "2"]]);
        assert_eq!(b.len(), 11);
    }

    #[test]
    fn of_html_only_the_words_stay() {
        let b = read("<p align=\"center\">\n<img src=\"a.png\">\nHello <b>you</b>\n</p>\n\n<!-- not\nthis -->\n\n![a hill](hill.png)\n");
        let all: Vec<String> = b.iter().map(|b| if let Kind::Text(s) = &b.kind { plain(s).trim().to_string() } else { panic!() }).collect();
        assert_eq!(all, ["Hello you", "Picture: a hill"]);
    }

    #[test]
    fn odd_input_does_no_harm() {
        for text in ["", "\n", "-", "- ", "> ", "| a |\n|-", "```", "# ", "****", "[", "<", "<a", "- - - x\n1. - > # b"] {
            read(text);
        }
        read(&"> ".repeat(500));
        read(&"- ".repeat(500));
    }
}
