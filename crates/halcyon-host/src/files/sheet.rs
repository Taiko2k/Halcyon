//! An open text: an [`Editor`] seen through a window of 72 cells by 18 rows, or a small one. The letters are all
//! equally wide, so where each one stands is counted and not laid out; that keeps a text of
//! 2 MB as quick as a short one. How it looks: `look/text.rs`; what the hands do: `writing.rs`.

use unicode_segmentation::UnicodeSegmentation;
use unicode_width::UnicodeWidthStr;

use super::text::{Editor, Go, Key, LIMIT, Pos};

/// Columns and rows of the large size and the small one.
const LARGE: (usize, usize) = (72, 18);
const SMALL: (usize, usize) = (32, 8);
const TAB: usize = 4;
/// Rows per second with the stick, how much faster each second, and the most.
const SPEED: f32 = 14.0;
const FASTER: f32 = 2.6;
const FASTEST: f32 = 400.0;
/// The first push of the stick, and how long until it goes on by itself.
const PUSH: usize = 3;
const HOLD: f32 = 0.3;

/// A character as the reader sees it, and where it stands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Cell<'a> {
    pub at: usize,
    pub text: &'a str,
    pub column: usize,
    pub width: usize,
}

/// The cells of one row, from its text.
pub fn cells(row: &str) -> impl Iterator<Item = Cell<'_>> {
    let mut column = 0;
    // Most texts are all ASCII, and those need no tables.
    let (mut plain, mut any) = (None, None);
    if row.is_ascii() { plain = Some((0..row.len()).map(|i| (i, &row[i..=i]))) } else { any = Some(row.grapheme_indices(true)) }
    std::iter::from_fn(move || {
        let (at, text) = match (&mut plain, &mut any) {
            (Some(p), _) => p.next()?,
            (_, Some(a)) => a.next()?,
            _ => return None,
        };
        let width = if text == "\t" { TAB - column % TAB } else if text.len() == 1 { 1 } else { text.width().min(2) };
        let cell = Cell { at, text, column, width };
        column += width;
        Some(cell)
    })
}

/// Where the rows after the first begin.
fn wrap(line: &str, columns: usize) -> Box<[u32]> {
    let mut out = Vec::new();
    // Many lines are short.
    if line.len() * TAB <= columns {
        return Box::default();
    }
    let mut from = 0;
    'rows: loop {
        // After the last space so far.
        let mut space = None;
        for c in cells(&line[from..]) {
            let blank = matches!(c.text, " " | "\t");
            // Spaces may stand beyond the edge, but not without end.
            let most = if blank { 2 * columns } else { columns };
            if c.column + c.width > most && c.at > 0 {
                from += space.unwrap_or(c.at);
                out.push(from as u32);
                continue 'rows;
            }
            if blank {
                space = Some(c.at + c.text.len());
            }
        }
        return out.into();
    }
}

struct Wrapped {
    stamp: u64,
    /// The number of its first row.
    first: usize,
    breaks: Box<[u32]>,
}

/// Which part of which line a row is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Row {
    pub line: usize,
    pub from: usize,
    pub to: usize,
    /// The line ends with it.
    pub last: bool,
}

/// Something else has changed the file, or it is gone.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Conflict {
    Changed,
    Gone,
}

pub struct Sheet {
    /// No other text box ever has the same.
    pub id: u64,
    editor: Editor,
    lines: Vec<Wrapped>,
    large: bool,
    /// The first row in view.
    top: usize,
    /// Up and down keep to this column, as long as nothing else moves the cursor.
    column: Option<usize>,
    /// The way of the stick in this frame, for how long it was pushed, and what is left of a row.
    pub drive: f32,
    held: f32,
    rest: f32,
    pub conflict: Option<Conflict>,
    /// The line below the text is to be seen until then.
    pub flash: f64,
}

impl Sheet {
    pub fn new(editor: Editor, large: bool) -> Self {
        let mut new = Self { id: super::name::new_id(), editor, lines: Vec::new(), large, top: 0, column: None, drive: 0.0, held: 0.0, rest: 0.0, conflict: None, flash: 0.0 };
        new.wrap();
        new
    }

    /// Only in memory, and small. The cursor is at the end.
    pub fn written(text: &str) -> Self {
        let mut new = Self::new(Editor::new(text, None), false);
        new.key(&Key::Go(Go::Bottom, false));
        new
    }

    /// The same file, read again.
    pub fn replace(&mut self, editor: Editor) {
        (self.editor, self.conflict, self.column) = (editor, None, None);
        self.wrap();
        self.scroll_to(self.top);
    }

    pub fn large(&self) -> bool {
        self.large
    }

    /// The other size. What is written and the cursor stay.
    pub fn resize(&mut self, large: bool) {
        if self.large != large {
            self.large = large;
            self.lines.clear();
            self.after();
        }
    }

    pub fn columns(&self) -> usize {
        if self.large { LARGE.0 } else { SMALL.0 }
    }

    /// So many rows are in view.
    pub fn view(&self) -> usize {
        if self.large { LARGE.1 } else { SMALL.1 }
    }

    pub fn editor(&self) -> &Editor {
        &self.editor
    }

    pub fn text(&self) -> String {
        self.editor.text()
    }

    pub fn can_edit(&self) -> bool {
        self.editor.view_only().is_none()
    }

    /// There is more in it than space.
    pub fn has_words(&self) -> bool {
        (0..self.editor.lines()).any(|l| !self.editor.line(l).trim().is_empty())
    }

    pub fn words(&self) -> usize {
        (0..self.editor.lines()).map(|l| self.editor.line(l).split_whitespace().count()).sum()
    }

    pub fn snapshot(&mut self) -> super::text::Snapshot {
        self.editor.copy()
    }

    pub fn saved(&mut self, copy: &super::text::Snapshot) {
        self.editor.saved(copy);
        self.conflict = None;
    }

    // ---- rows

    /// Only lines that have changed are wrapped again.
    fn wrap(&mut self) {
        let columns = self.columns();
        let (e, old) = (&self.editor, &mut self.lines);
        let count = e.lines();
        let same = old.iter().zip(0..count).take_while(|(w, l)| w.stamp == e.stamp(*l)).count();
        let room = old.len().min(count) - same;
        let tail = (0..room).take_while(|k| old[old.len() - 1 - k].stamp == e.stamp(count - 1 - k)).count();
        let new = (same..count - tail).map(|l| Wrapped { stamp: e.stamp(l), first: 0, breaks: wrap(e.line(l), columns) });
        old.splice(same..old.len() - tail, new.collect::<Vec<_>>());
        let mut row = same.checked_sub(1).map_or(0, |l| old[l].first + old[l].breaks.len() + 1);
        for w in &mut old[same..] {
            w.first = row;
            row += w.breaks.len() + 1;
        }
    }

    pub fn rows(&self) -> usize {
        self.lines.last().map_or(1, |w| w.first + w.breaks.len() + 1)
    }

    pub fn row(&self, row: usize) -> Option<Row> {
        if row >= self.rows() {
            return None;
        }
        let line = self.lines.partition_point(|w| w.first <= row) - 1;
        let (w, k) = (&self.lines[line], row - self.lines[line].first);
        let from = if k == 0 { 0 } else { w.breaks[k - 1] as usize };
        let last = k == w.breaks.len();
        Some(Row { line, from, to: if last { self.editor.line(line).len() } else { w.breaks[k] as usize }, last })
    }

    pub fn row_text(&self, r: Row) -> &str {
        &self.editor.line(r.line)[r.from..r.to]
    }

    /// The row and column of a place. At a wrap it is on the lower row.
    pub fn cell_of(&self, p: Pos) -> (usize, usize) {
        let Some(w) = self.lines.get(p.line) else { return (0, 0) };
        let k = w.breaks.partition_point(|b| *b as usize <= p.at);
        let row = w.first + k;
        let r = self.row(row).unwrap();
        (row, column_at(self.row_text(r), p.at - r.from))
    }

    /// The place nearest to a point, in cells from the start of the row. Below the last row: the end of the text.
    pub fn place_at(&self, row: usize, x: f32) -> Pos {
        let Some(r) = self.row(row) else { return self.editor.place(usize::MAX, 0) };
        let text = self.row_text(r);
        let (mut at, mut last) = (0, 0);
        for c in cells(text) {
            last = c.at;
            if x < c.column as f32 + c.width as f32 * 0.5 {
                return self.editor.place(r.line, r.from + c.at);
            }
            at = c.at + c.text.len();
        }
        // The end of a row that goes on is the start of the next one.
        self.editor.place(r.line, r.from + if r.last { at } else { last })
    }

    // ---- what is in view

    pub fn top(&self) -> usize {
        self.top
    }

    pub fn last_top(&self) -> usize {
        self.rows().saturating_sub(self.view())
    }

    pub fn scroll_to(&mut self, row: usize) {
        self.top = row.min(self.last_top());
    }

    pub fn scroll_by(&mut self, rows: isize) {
        self.scroll_to(self.top.saturating_add_signed(rows));
    }

    /// The cursor comes into view, a row from the edge if there is one.
    fn reveal(&mut self) {
        let row = self.cell_of(self.editor.cursor()).0;
        self.scroll_to(self.top.max((row + 2).saturating_sub(self.view())).min(row.saturating_sub(1)));
    }

    /// One frame of the stick. True: it was pushed just now, and that moved the text; `None`: it moves nothing.
    pub fn step(&mut self, dt: f32) -> Option<bool> {
        let (drive, before) = (std::mem::take(&mut self.drive), self.top);
        if drive == 0.0 {
            (self.held, self.rest) = (0.0, 0.0);
            return None;
        }
        let begins = self.held == 0.0;
        if begins {
            self.rest = PUSH as f32;
        } else if self.held > HOLD {
            self.rest += (SPEED * FASTER.powf(self.held - HOLD)).min(FASTEST) * dt;
        }
        self.held += dt.max(1e-4);
        let rows = self.rest.floor();
        self.rest -= rows;
        self.scroll_by((rows * drive.signum()) as isize);
        (self.top != before).then_some(begins)
    }

    // ---- writing

    pub fn press(&mut self, to: Pos, extend: bool) {
        self.column = None;
        self.editor.press(to, extend);
    }

    pub fn select_word(&mut self, at: Pos) {
        self.column = None;
        self.editor.select_word(at);
    }

    /// False if nothing came of it.
    pub fn key(&mut self, key: &Key) -> bool {
        let page = self.view() as isize - 1;
        let up = match key {
            Key::Go(Go::Up, extend) => Some((-1, *extend)),
            Key::Go(Go::Down, extend) => Some((1, *extend)),
            Key::Go(Go::PageUp(_), extend) => Some((-page, *extend)),
            Key::Go(Go::PageDown(_), extend) => Some((page, *extend)),
            _ => None,
        };
        let done = if let Some((rows, extend)) = up {
            self.by_rows(rows, extend)
        } else {
            self.column = None;
            self.editor.key(key)
        };
        self.after();
        done
    }

    /// Up and down go by rows as they are seen, not by lines.
    fn by_rows(&mut self, rows: isize, extend: bool) -> bool {
        let before = (self.editor.cursor(), self.editor.selection());
        let (row, column) = self.cell_of(self.editor.cursor());
        let column = self.column.unwrap_or(column);
        let to = if rows < 0 && row == 0 {
            Pos::default()
        } else {
            let to = row.saturating_add_signed(rows);
            if row + 1 == self.rows() && rows > 0 { self.editor.place(usize::MAX, 0) } else { self.place_at(to.min(self.rows() - 1), column as f32) }
        };
        self.editor.press(to, extend);
        self.column = Some(column);
        before != (self.editor.cursor(), self.editor.selection())
    }

    pub fn say(&mut self, said: &str) -> bool {
        self.column = None;
        let done = self.editor.say(said);
        self.after();
        done
    }

    pub fn paste(&mut self, text: &str) -> bool {
        self.column = None;
        let done = self.editor.paste(text);
        self.after();
        done
    }

    /// It would get longer than it may be.
    pub fn too_long(&self, more: &str) -> bool {
        self.editor.text().len() + more.len() > LIMIT
    }

    fn after(&mut self) {
        self.wrap();
        self.reveal();
    }

    /// The selection in a row, in cells, and whether the end of the line is in it.
    pub fn selected_in(&self, r: Row) -> Option<(usize, usize, bool)> {
        let (range, beyond) = self.editor.selected_in(r.line)?;
        let (from, to) = (range.start.max(r.from), range.end.min(r.to));
        let end = beyond && r.last;
        if from > to || from == to && !end {
            return None;
        }
        let text = self.row_text(r);
        Some((column_at(text, from - r.from), column_at(text, to - r.from), end))
    }
}

fn column_at(row: &str, at: usize) -> usize {
    cells(row).take_while(|c| c.at < at).last().map_or(0, |c| c.column + c.width)
}

/// Whether bytes are text that can be shown: an unknown small file, or the beginning of a larger one.
pub fn is_text(bytes: &[u8]) -> bool {
    let bytes = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes);
    std::str::from_utf8(bytes).is_ok_and(|t| !t.chars().any(|c| c.is_control() && !matches!(c, '\t' | '\n' | '\r' | '\x0c' | '\x1b')))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sheet(text: &str) -> Sheet {
        Sheet::new(Editor::new(text, None), true)
    }

    fn shown(s: &Sheet) -> Vec<&str> {
        (0..s.rows()).map(|r| s.row_text(s.row(r).unwrap())).collect()
    }

    #[test]
    fn rows_end_between_words() {
        let long = "word ".repeat(20);
        let s = sheet(&format!("{long}\n\n{}\nend", "x".repeat(150)));
        let rows = shown(&s);
        assert_eq!(rows.iter().map(|r| r.len()).collect::<Vec<_>>(), [70, 30, 0, 72, 72, 6, 3]);
        assert!(rows[0].ends_with(' '));
        // Spaces may stand over the edge, but not for ever.
        assert_eq!(shown(&sheet(&format!("{}{}b", "a".repeat(72), " ".repeat(10)))).len(), 2);
        assert_eq!(shown(&sheet(&" ".repeat(300))).len(), 3);
    }

    #[test]
    fn letters_take_the_cells_they_need() {
        let at = |t: &str| cells(t).map(|c| (c.column, c.width)).collect::<Vec<_>>();
        assert_eq!(at("a\tb"), [(0, 1), (1, 3), (4, 1)]);
        assert_eq!(at("漢a"), [(0, 2), (2, 1)]);
        assert_eq!(at("e\u{301}x"), [(0, 1), (1, 1)], "a mark takes none");
        assert_eq!(at("👩‍👧x"), [(0, 2), (2, 1)]);
        assert_eq!(shown(&sheet(&"漢".repeat(40))).iter().map(|r| r.chars().count()).collect::<Vec<_>>(), [36, 4]);
    }

    #[test]
    fn places_and_cells_match() {
        let s = sheet(&format!("a\t漢e\u{301}\n{}tail", "word ".repeat(16)));
        for row in 0..s.rows() {
            let r = s.row(row).unwrap();
            for c in cells(s.row_text(r)) {
                let p = Pos { line: r.line, at: r.from + c.at };
                assert_eq!(s.cell_of(p), (row, c.column));
                assert_eq!(s.place_at(row, c.column as f32), p);
            }
        }
        assert_eq!(s.place_at(0, 2.6), Pos { line: 0, at: 2 }, "nearer to the end of the tab");
        assert_eq!(s.place_at(0, 99.0), Pos { line: 0, at: 8 });
        assert_eq!(s.place_at(1, 99.0), Pos { line: 1, at: 69 }, "not on the row below");
        assert_eq!(s.place_at(9, 0.0), Pos { line: 1, at: 84 });
    }

    #[test]
    fn up_and_down_go_by_rows_and_keep_the_column() {
        let mut s = sheet(&format!("{}\nab\n{}", "word ".repeat(16), "c".repeat(90)));
        s.press(Pos { line: 0, at: 65 }, false);
        let mut down = |extend| {
            assert!(s.key(&Key::Go(Go::Down, extend)));
            s.cell_of(s.editor().cursor())
        };
        assert_eq!([down(false), down(false), down(false), down(true)], [(1, 10), (2, 2), (3, 65), (4, 18)]);
        assert_eq!(s.editor().selected().len(), 25);
        assert!(!s.key(&Key::Go(Go::Down, true)), "it is at the end");
        s.key(&Key::Go(Go::PageUp(0), false));
        assert_eq!(s.editor().cursor(), Pos { line: 0, at: 65 });
        s.key(&Key::Go(Go::Up, false));
        assert_eq!(s.editor().cursor(), Pos::default());
    }

    #[test]
    fn an_edit_wraps_only_what_it_touches() {
        let text: Vec<String> = (0..200).map(|i| format!("{i} {}", "word ".repeat(i % 40))).collect();
        let mut s = sheet(&text.join("\n"));
        let keys = [
            Key::Text("some more words ".into()), Key::Enter, Key::Enter, Key::Backspace, Key::Go(Go::PageDown(0), true), Key::Delete,
            Key::Undo, Key::Go(Go::Bottom, false), Key::Enter, Key::Text("x".into()), Key::Undo, Key::Undo, Key::Redo, Key::SelectAll, Key::Delete, Key::Undo,
        ];
        s.press(Pos { line: 60, at: 3 }, false);
        for key in keys {
            s.key(&key);
            let fresh = sheet(&s.text());
            assert_eq!(shown(&s), shown(&fresh), "{key:?}");
            assert!((0..s.rows()).all(|r| s.row(r) == fresh.row(r)));
            let row = s.cell_of(s.editor().cursor()).0;
            assert!((s.top()..s.top() + s.view()).contains(&row), "{key:?}: the cursor is in view");
        }
    }

    #[test]
    fn the_small_one_shows_the_same_text() {
        let mut s = Sheet::written(&"word ".repeat(80));
        assert_eq!((s.row(0).unwrap().to, s.top()), (30, s.last_top()), "the end is in view");
        let cursor = s.editor().cursor();
        s.resize(true);
        assert_eq!((s.row(0).unwrap().to, s.top(), s.editor().cursor()), (70, 0, cursor));
    }

    #[test]
    fn a_long_text_is_quick() {
        let mut s = sheet(&"some words in a line of a long text\n".repeat(LIMIT / 40));
        s.key(&Key::Go(Go::Bottom, false));
        let t = std::time::Instant::now();
        for _ in 0..20 {
            s.key(&Key::Text("a".into()));
        }
        // Without optimisation it is some ten times slower.
        assert!(t.elapsed().as_secs_f32() < 2.0, "{:?}", t.elapsed());
        let mut one = sheet(&"x".repeat(LIMIT - 100));
        one.key(&Key::Go(Go::End, false));
        assert_eq!(one.cell_of(one.editor().cursor()).0 + 1, one.rows());
    }

    #[test]
    fn the_selection_is_shown_in_cells() {
        let mut s = sheet("a\tb\n\nend");
        s.press(Pos { line: 0, at: 1 }, false);
        s.press(Pos { line: 2, at: 2 }, true);
        let seen: Vec<_> = (0..3).map(|r| s.selected_in(s.row(r).unwrap())).collect();
        assert_eq!(seen, [Some((1, 5, true)), Some((0, 0, true)), Some((0, 2, false))]);
        s.press(Pos { line: 2, at: 0 }, false);
        assert_eq!(s.selected_in(s.row(2).unwrap()), None);
    }

    #[test]
    fn the_stick_scrolls_faster_and_stops_at_the_end() {
        let mut s = sheet(&"a\n".repeat(500));
        s.drive = 1.0;
        assert_eq!((s.step(0.01), s.top()), (Some(true), 3));
        for _ in 0..200 {
            s.drive = 1.0;
            s.step(0.01);
        }
        assert!((40..200).contains(&s.top()), "{}", s.top());
        for _ in 0..900 {
            s.drive = 1.0;
            s.step(0.01);
        }
        assert_eq!((s.top(), s.step(0.01)), (s.last_top(), None));
    }

    #[test]
    fn what_counts_as_text() {
        assert!(is_text(b"") && is_text("a\tb\r\n\x1b[1m é".as_bytes()) && is_text(b"\xef\xbb\xbfhi"));
        assert!(!is_text(b"a\0b") && !is_text(b"\x7fELF\x01") && !is_text(b"caf\xe9"));
    }
}
