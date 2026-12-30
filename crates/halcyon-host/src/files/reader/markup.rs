//! A chapter of a book (XHTML, often with mistakes) as the pieces that are put on pages: text in a
//! few looks, pictures and lines.

use std::cell::RefCell;

use halcyon_ui::render::paper::{Align, Span};
use html5ever::tendril::StrTendril;
use html5ever::tokenizer::states::RawKind;
use html5ever::tokenizer::{BufferQueue, Tag, TagKind, Token, TokenSink, TokenSinkResult, Tokenizer, TokenizerOpts};

use super::css::{Rule, Sheet};

/// Letters of the text, px.
pub const SIZE: f32 = 33.0;

#[derive(Clone, Debug, PartialEq)]
pub enum Piece {
    Text(Text),
    /// Where the file says it is.
    Picture(String),
    Line,
    NewPage,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Text {
    pub spans: Vec<Span>,
    pub align: Align,
    /// It stays with what comes after it.
    pub heading: bool,
    /// How far in, in steps, and what stands before it there.
    pub depth: usize,
    pub marker: Option<String>,
    /// In a group with the one before: closer to it.
    pub close: bool,
}

#[derive(Clone, Copy, Default)]
struct Look {
    italic: bool,
    bold: bool,
    mono: bool,
    /// Line breaks and spaces count.
    kept: bool,
    raised: bool,
    small: bool,
    heading: u8,
    align: Align,
    depth: usize,
    hidden: bool,
}

#[derive(Default)]
struct State {
    out: Vec<Piece>,
    text: Text,
    look: Look,
    open: Vec<(String, Look)>,
    lists: Vec<Option<usize>>,
    marker: Option<String>,
    /// A space is due before the next word.
    space: bool,
}

struct Sink<'a> {
    sheet: &'a Sheet,
    state: RefCell<State>,
}

pub fn read(html: &str, sheet: &Sheet) -> Vec<Piece> {
    let sink = Sink { sheet, state: RefCell::default() };
    let tokenizer = Tokenizer::new(sink, TokenizerOpts::default());
    let input = BufferQueue::default();
    input.push_back(StrTendril::from_slice(html));
    let _ = tokenizer.feed(&input);
    tokenizer.end();
    let mut s = tokenizer.sink.state.into_inner();
    s.end_text();
    s.out
}

/// The addresses of the style sheets that it asks for, and what it brings itself.
pub fn styles(html: &str) -> (Vec<String>, String) {
    #[derive(Default)]
    struct Head(RefCell<(Vec<String>, String, bool)>);
    impl TokenSink for Head {
        type Handle = ();
        fn process_token(&self, token: Token, _: u64) -> TokenSinkResult<()> {
            let mut s = self.0.borrow_mut();
            match token {
                Token::TagToken(t) if &*t.name == "link" && attr(&t, "rel").is_some_and(|r| r.eq_ignore_ascii_case("stylesheet")) => s.0.extend(attr(&t, "href")),
                Token::TagToken(t) if &*t.name == "style" => {
                    s.2 = t.kind == TagKind::StartTag && !t.self_closing;
                    if s.2 {
                        return TokenSinkResult::RawData(RawKind::Rawtext);
                    }
                }
                Token::CharacterTokens(c) if s.2 => s.1.push_str(&c),
                _ => {}
            }
            TokenSinkResult::Continue
        }
    }
    let tokenizer = Tokenizer::new(Head::default(), TokenizerOpts::default());
    let input = BufferQueue::default();
    input.push_back(StrTendril::from_slice(html));
    let _ = tokenizer.feed(&input);
    tokenizer.end();
    let (links, own, _) = tokenizer.sink.0.into_inner();
    (links, own)
}

fn attr(tag: &Tag, name: &str) -> Option<String> {
    tag.attrs.iter().find(|a| &*a.name.local == name).map(|a| a.value.to_string())
}

/// Tags that nothing is inside of.
fn empty(tag: &str) -> bool {
    matches!(tag, "area" | "base" | "br" | "col" | "embed" | "hr" | "img" | "image" | "input" | "link" | "meta" | "param" | "source" | "track" | "wbr")
}

/// Tags that begin and end a paragraph.
fn block(tag: &str) -> bool {
    matches!(
        tag,
        "address" | "article" | "aside" | "blockquote" | "body" | "caption" | "center" | "dd" | "details" | "div" | "dl" | "dt" | "figcaption" | "figure" | "footer" | "form" | "h1" | "h2" | "h3" | "h4" | "h5"
            | "h6" | "header" | "hr" | "li" | "main" | "nav" | "ol" | "p" | "pre" | "section" | "summary" | "table" | "tr" | "ul"
    )
}

impl TokenSink for Sink<'_> {
    type Handle = ();

    fn process_token(&self, token: Token, _: u64) -> TokenSinkResult<()> {
        let mut s = self.state.borrow_mut();
        match token {
            Token::CharacterTokens(c) => s.words(&c),
            Token::TagToken(t) => {
                let name = t.name.to_string();
                if t.kind == TagKind::StartTag {
                    s.start(&name, &t, self.sheet);
                    if t.self_closing && !empty(&name) {
                        s.end(&name);
                    } else if matches!(&name[..], "style" | "title") {
                        return TokenSinkResult::RawData(RawKind::Rawtext);
                    } else if name == "script" {
                        return TokenSinkResult::RawData(RawKind::ScriptData);
                    }
                } else {
                    s.end(&name);
                }
            }
            _ => {}
        }
        TokenSinkResult::Continue
    }
}

impl State {
    fn start(&mut self, name: &str, tag: &Tag, sheet: &Sheet) {
        let was = self.look;
        let said = sheet.of(name, &attr(tag, "class").unwrap_or_default()).over(attr(tag, "style").map(|s| Rule::read(&s)).unwrap_or_default());
        if block(name) {
            self.end_text();
        }
        if !empty(name) {
            self.open.push((name.into(), was));
        }
        let l = &mut self.look;
        match name {
            "head" | "script" | "style" | "title" | "template" | "rt" | "rp" | "audio" | "video" | "noscript" => l.hidden = true,
            "i" | "em" | "cite" | "dfn" | "var" => l.italic = true,
            "b" | "strong" | "th" | "dt" => l.bold = true,
            "code" | "kbd" | "samp" | "tt" => l.mono = true,
            "pre" => (l.mono, l.kept) = (true, true),
            "sup" => (l.raised, l.small) = (true, true),
            "sub" | "small" => l.small = true,
            "center" => l.align = Align::Center,
            "blockquote" | "dd" => l.depth += 1,
            "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => (l.heading, l.bold) = (name.as_bytes()[1] - b'0', true),
            "ul" | "ol" => {
                l.depth += 1;
                self.lists.push((name == "ol").then(|| attr(tag, "start").and_then(|s| s.parse().ok()).unwrap_or(1)));
            }
            "li" => {
                self.marker = Some(match self.lists.last_mut() {
                    Some(Some(n)) => {
                        *n += 1;
                        format!("{}.", *n - 1)
                    }
                    _ => "•".into(),
                });
            }
            _ => {}
        }
        let l = &mut self.look;
        l.italic = said.italic.unwrap_or(l.italic);
        l.bold = said.bold.unwrap_or(l.bold);
        l.align = said.align.unwrap_or(l.align);
        l.hidden |= said.hidden == Some(true);
        if l.hidden {
            return;
        }
        if said.new_page == Some(true) && block(name) {
            self.out.push(Piece::NewPage);
        }
        match name {
            "br" => {
                self.push("\n");
                self.space = false;
            }
            "hr" => self.out.push(Piece::Line),
            "td" | "th" if !self.text.spans.is_empty() => {
                self.push("\u{2003}");
                self.space = false;
            }
            "img" | "image" => {
                if let Some(from) = attr(tag, "src").or_else(|| attr(tag, "xlink:href")).or_else(|| attr(tag, "href")) {
                    self.end_text();
                    self.out.push(Piece::Picture(from));
                }
            }
            _ => {}
        }
    }

    fn end(&mut self, name: &str) {
        // One that nothing began means nothing, and one that was left open ends with those around it.
        let Some(at) = self.open.iter().rposition(|o| o.0 == name) else { return };
        if block(name) {
            self.end_text();
        }
        for (name, look) in self.open.split_off(at).into_iter().rev() {
            if matches!(&name[..], "ul" | "ol") {
                self.lists.pop();
            }
            self.look = look;
        }
    }

    fn words(&mut self, text: &str) {
        if self.look.hidden {
            return;
        }
        if self.look.kept {
            // The first line break in it is not meant.
            let text = if self.text.spans.is_empty() { text.strip_prefix('\n').unwrap_or(text) } else { text };
            return self.push(&text.replace('\r', "").replace('\t', "    "));
        }
        let gap = |c: char| matches!(c, ' ' | '\n' | '\r' | '\t' | '\x0c');
        let mut out = String::with_capacity(text.len());
        for c in text.chars() {
            if gap(c) {
                self.space = true;
                continue;
            }
            let begins = out.is_empty() && self.text.spans.last().is_none_or(|s| s.text.ends_with('\n'));
            if std::mem::take(&mut self.space) && !begins {
                out.push(' ');
            }
            out.push(c);
        }
        if !out.is_empty() {
            self.push(&out);
        }
    }

    fn push(&mut self, text: &str) {
        if text.is_empty() {
            return;
        }
        let l = self.look;
        let size = SIZE * match l.heading {
            1 => 1.6,
            2 => 1.35,
            3 => 1.15,
            _ if l.mono => 0.85,
            _ => 1.0,
        } * if l.small { 0.7 } else { 1.0 };
        let text: String = text.chars().filter(|c| *c == '\n' || !c.is_control()).collect();
        let new = Span { text, size, bold: l.bold, italic: l.italic, mono: l.mono, raised: l.raised };
        if self.text.spans.is_empty() {
            (self.text.align, self.text.heading, self.text.depth, self.text.marker) = (l.align, l.heading > 0, l.depth, self.marker.take());
            self.text.close = !self.lists.is_empty() || self.open.iter().any(|o| o.0 == "tr");
        }
        match self.text.spans.last_mut() {
            Some(s) if (s.size, s.bold, s.italic, s.mono, s.raised) == (new.size, new.bold, new.italic, new.mono, new.raised) => s.text.push_str(&new.text),
            _ => self.text.spans.push(new),
        }
    }

    fn end_text(&mut self) {
        self.space = false;
        let mut text = std::mem::take(&mut self.text);
        while let Some(last) = text.spans.last_mut() {
            last.text.truncate(last.text.trim_end_matches(['\n', ' ']).len());
            if !last.text.is_empty() {
                break;
            }
            text.spans.pop();
        }
        if text.spans.iter().any(|s| !s.text.trim().is_empty()) {
            self.out.push(Piece::Text(text));
        }
    }
}
