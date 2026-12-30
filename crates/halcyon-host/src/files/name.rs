//! The text box for a file's new name: what is typed or said into it, and which names are allowed.
//! Also the keys of Halcyon's keyboard while it is open: they are the box's, not the desktop's.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::atomic::{AtomicU64, Ordering};

use super::text::{Go, Key};

/// The longest name file systems take, bytes.
const LONGEST: usize = 255;

/// The name to give, or why not.
pub fn check(name: &str) -> Result<String, &'static str> {
    let name = name.trim();
    match name {
        "" => Err("Type or say a name"),
        "." | ".." => Err("This name isn't allowed"),
        n if n.contains('/') => Err("A name can't contain /"),
        n if n.chars().any(char::is_control) => Err("This name isn't allowed"),
        n if n.len() > LONGEST => Err("This name is too long"),
        n => Ok(n.into()),
    }
}

pub use halcyon_jobs::extension;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Typed {
    Text(String),
    Backspace,
    Delete,
    Left,
    Right,
    Enter,
    Escape,
    /// These are only for a text sheet.
    Edit(Key),
    Do(Shortcut),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shortcut {
    Copy,
    Cut,
    Paste,
    Save,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TextBox {
    /// No other box ever has the same.
    pub id: u64,
    /// Before and after the cursor.
    pub before: String,
    pub after: String,
    /// All that is before the cursor goes with the next key.
    pub selected: bool,
    /// Why the name was refused, or that it is being given (false).
    pub message: Option<(String, bool)>,
    /// Of the name as it was; dictation keeps it.
    extension: String,
    /// Any text, not a name: dictation goes in at the cursor.
    pub prose: bool,
}

/// For a text box or a text sheet: no two have the same.
pub(super) fn new_id() -> u64 {
    static BOXES: AtomicU64 = AtomicU64::new(1);
    BOXES.fetch_add(1, Ordering::Relaxed)
}

impl TextBox {
    /// With the name selected up to its extension.
    pub fn new(name: &str, folder: bool) -> Self {
        let (stem, extension) = name.split_at(extension(name, folder));
        let id = new_id();
        Self { id, before: stem.into(), after: extension.into(), selected: !stem.is_empty(), message: None, extension: extension.into(), prose: false }
    }

    /// For any text, with the cursor at its end.
    pub fn prose(text: &str) -> Self {
        Self { before: text.into(), after: String::new(), selected: false, extension: String::new(), prose: true, ..Self::new("", false) }
    }

    pub fn text(&self) -> String {
        format!("{}{}", self.before, self.after)
    }

    pub fn key(&mut self, key: &Typed) {
        self.message = None;
        let selected = std::mem::take(&mut self.selected);
        match key {
            Typed::Text(t) => {
                if selected {
                    self.before.clear();
                }
                self.before.extend(t.chars().filter(|c| !c.is_control()));
            }
            Typed::Backspace if selected => self.before.clear(),
            Typed::Backspace => {
                self.before.pop();
            }
            Typed::Delete if selected => self.before.clear(),
            Typed::Delete => {
                self.after = self.after.chars().skip(1).collect();
            }
            Typed::Left => {
                if let Some(c) = self.before.pop() {
                    self.after.insert(0, c);
                }
            }
            Typed::Right => {
                if let Some(c) = self.after.chars().next() {
                    self.before.push(c);
                    self.after.remove(0);
                }
            }
            Typed::Enter | Typed::Escape | Typed::Edit(_) | Typed::Do(_) => {}
        }
    }

    /// Dictation takes the place of the name, but not of its extension.
    pub fn say(&mut self, said: &str) {
        if self.prose {
            let said = said.trim();
            let gap = !said.is_empty() && self.before.chars().last().is_some_and(|c| !c.is_whitespace());
            self.before.extend(gap.then_some(' '));
            self.before.extend(said.chars().filter(|c| !c.is_control()));
            self.message = None;
            return;
        }
        let words: Vec<&str> = said.split(|c: char| c.is_whitespace() || c.is_control()).filter(|w| !w.is_empty()).collect();
        let said = words.join(" ");
        let mut name = said.trim_end_matches(['.', '。', ' ']);
        // It may have been said with it.
        let cut = name.len().saturating_sub(self.extension.len());
        if !self.extension.is_empty() && name.is_char_boundary(cut) && name[cut..].eq_ignore_ascii_case(&self.extension) {
            name = &name[..cut];
        }
        if name.is_empty() {
            return;
        }
        (self.before, self.after, self.selected, self.message) = (name.into(), self.extension.clone(), false, None);
    }
}

/// What kind of text it is, for a text that is only in memory.
pub fn label(name: &str) -> String {
    let e = name[extension(name, false)..].trim_start_matches('.').to_uppercase();
    if (1..=5).contains(&e.chars().count()) { e } else { "Text".into() }
}

/// What to do with a key of Halcyon's keyboard.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Route {
    Desktop,
    /// Neither the box nor the desktop wants it.
    Nobody,
    Box(Typed),
}

const SHIFT: [u32; 2] = [42, 54];
const CTRL_ALT: [u32; 3] = [29, 97, 56];
const ALTGR: u32 = 100;
const CAPS: u32 = 58;

/// Follows the keys (evdev codes) of Halcyon's keyboard, so that each release goes to where the press
/// went, also when the box opens or closes in between.
#[derive(Default)]
pub struct Keys {
    down: BTreeSet<u32>,
    /// Of those, the ones the desktop knows nothing of.
    ours: BTreeSet<u32>,
    caps: bool,
    /// Code -> plain, with Shift, with AltGr.
    legends: BTreeMap<u32, [String; 3]>,
}

impl Keys {
    /// The desktop's keymap, as it is sent to the keyboard.
    pub fn set_keymap(&mut self, json: &str) {
        #[derive(serde::Deserialize)]
        struct Map {
            keys: BTreeMap<u32, [String; 3]>,
        }
        match serde_json::from_str::<Map>(json) {
            Ok(m) => self.legends = m.keys,
            Err(e) => log::warn!("[files] keymap: {e}"),
        }
    }

    /// `open`: a text box or sheet has the keyboard. `sheet`: it is a sheet, which takes shortcuts, too.
    pub fn key(&mut self, code: u32, pressed: bool, open: bool, sheet: bool) -> Route {
        if code == CAPS {
            // A state of the desktop, and it types nothing.
            self.caps ^= pressed;
            return Route::Desktop;
        }
        if !pressed {
            self.down.remove(&code);
            return if self.ours.remove(&code) { Route::Nobody } else { Route::Desktop };
        }
        self.down.insert(code);
        if !open {
            return Route::Desktop;
        }
        self.ours.insert(code);
        if sheet { self.on_sheet(code) } else { self.typed(code) }.map_or(Route::Nobody, Route::Box)
    }

    fn on_sheet(&self, code: u32) -> Option<Typed> {
        let held = |codes: &[u32]| codes.iter().any(|c| self.down.contains(c));
        let (shift, ctrl) = (held(&SHIFT), held(&CTRL_ALT[..2]));
        if held(&CTRL_ALT[2..]) {
            return None;
        }
        let go = |plain, word| Some(Typed::Edit(Key::Go(if ctrl { word } else { plain }, shift)));
        match code {
            102 => go(Go::Home, Go::Top),
            103 => go(Go::Up, Go::Up),
            104 => go(Go::PageUp(1), Go::PageUp(1)),
            105 => go(Go::Left, Go::WordLeft),
            106 => go(Go::Right, Go::WordRight),
            107 => go(Go::End, Go::Bottom),
            108 => go(Go::Down, Go::Down),
            109 => go(Go::PageDown(1), Go::PageDown(1)),
            14 if ctrl => Some(Typed::Edit(Key::BackspaceWord)),
            111 if ctrl => Some(Typed::Edit(Key::DeleteWord)),
            15 if !ctrl => Some(Typed::Edit(Key::Tab)),
            _ if ctrl => {
                // The letter that is written on the key; with another script, the one that is there on a US keyboard.
                let own = self.legends.get(&code).map(|l| l[0].to_lowercase()).filter(|l| l.is_ascii() && !l.is_empty());
                let letter = own.or_else(|| Some([(30, "a"), (46, "c"), (45, "x"), (47, "v"), (44, "z"), (21, "y"), (31, "s")].iter().find(|l| l.0 == code)?.1.into()))?;
                Some(match &letter[..] {
                    "a" => Typed::Edit(Key::SelectAll),
                    "c" => Typed::Do(Shortcut::Copy),
                    "x" => Typed::Do(Shortcut::Cut),
                    "v" => Typed::Do(Shortcut::Paste),
                    "s" => Typed::Do(Shortcut::Save),
                    "z" if shift => Typed::Edit(Key::Redo),
                    "z" => Typed::Edit(Key::Undo),
                    "y" => Typed::Edit(Key::Redo),
                    _ => return None,
                })
            }
            _ => self.typed(code),
        }
    }

    fn typed(&self, code: u32) -> Option<Typed> {
        let held = |codes: &[u32]| codes.iter().any(|c| self.down.contains(c));
        if held(&CTRL_ALT) {
            return None;
        }
        Some(match code {
            1 => Typed::Escape,
            14 => Typed::Backspace,
            28 | 96 => Typed::Enter,
            57 => Typed::Text(" ".into()),
            105 => Typed::Left,
            106 => Typed::Right,
            111 => Typed::Delete,
            _ => {
                let [plain, shifted, altgr] = self.legends.get(&code)?;
                let letter = plain.chars().any(char::is_alphabetic);
                let text = if held(&[ALTGR]) { altgr } else if held(&SHIFT) != (self.caps && letter) { shifted } else { plain };
                Typed::Text(Some(text).filter(|t| !t.is_empty())?.clone())
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_that_are_allowed() {
        assert_eq!(check(" Holiday 2026.png ").unwrap(), "Holiday 2026.png");
        assert_eq!(check("..a").unwrap(), "..a");
        for bad in ["", "  ", ".", "..", "a/b", "/", "a\nb", "a\0b"] {
            assert!(check(bad).is_err(), "{bad:?}");
        }
        assert!(check(&"ü".repeat(127)).is_ok() && check(&"ü".repeat(128)).is_err(), "bytes count");
    }

    #[test]
    fn dictation_replaces_the_name_and_keeps_the_extension() {
        let said = |name: &str, folder, text: &str| {
            let mut b = TextBox::new(name, folder);
            b.say(text);
            b.text()
        };
        assert_eq!(said("a.png", false, " Ridge at dusk.\n"), "Ridge at dusk.png");
        assert_eq!(said("a.png", false, "two\nlines"), "two lines.png");
        assert_eq!(said("a.png", false, "Ridge.PNG"), "Ridge.png", "not twice");
        assert_eq!(said("b.tar.gz", false, "Backup"), "Backup.tar.gz");
        assert_eq!(said("README", false, "Notes."), "Notes");
        assert_eq!(said(".hidden", false, "shown"), "shown");
        assert_eq!(said("v1.2", true, "Version two."), "Version two", "a folder has no extension");
        assert_eq!(said("a.png", false, " ... "), "a.png", "nothing was said");
        assert_eq!(said("a.png", false, "é"), "é.png");
    }

    #[test]
    fn typing_replaces_what_is_selected() {
        let mut b = TextBox::new("old.txt", false);
        assert!(b.selected);
        for t in ["n", "e", "ü"] {
            b.key(&Typed::Text(t.into()));
        }
        assert_eq!((b.text().as_str(), b.after.as_str()), ("neü.txt", ".txt"));
        b.key(&Typed::Backspace);
        b.key(&Typed::Left);
        b.key(&Typed::Delete);
        assert_eq!(b.text(), "n.txt");
        b.key(&Typed::Right);
        b.key(&Typed::Text("_".into()));
        assert_eq!(b.text(), "n._txt");

        let mut b = TextBox::new("old.txt", false);
        b.key(&Typed::Right);
        assert_eq!((b.before.as_str(), b.selected), ("old.", false));
        let mut b = TextBox::new("old.txt", false);
        b.key(&Typed::Backspace);
        assert_eq!(b.text(), ".txt");
    }

    #[test]
    fn each_key_is_released_where_it_was_pressed() {
        let mut k = Keys::default();
        k.set_keymap(r#"{"source":"us","name":"US","iso":false,"keys":{"30":["a","A",""],"2":["1","!","¹"]}}"#);
        let text = |t: &str| Route::Box(Typed::Text(t.into()));
        assert_eq!((k.key(30, true, false, false), k.key(30, false, true, false)), (Route::Desktop, Route::Desktop), "it opened meanwhile");
        // Shift went to the desktop, but counts.
        assert_eq!(k.key(42, true, false, false), Route::Desktop);
        assert_eq!((k.key(30, true, true, false), k.key(30, false, true, false)), (text("A"), Route::Nobody));
        assert_eq!(k.key(42, false, true, false), Route::Desktop, "it must not stay down there");
        assert_eq!((k.key(100, true, true, false), k.key(2, true, true, false)), (Route::Nobody, text("¹")));
        assert_eq!((k.key(2, false, false, false), k.key(100, false, false, false)), (Route::Nobody, Route::Nobody), "it closed meanwhile");
        assert_eq!(k.key(58, true, true, false), Route::Desktop);
        assert_eq!((k.key(30, true, true, false), k.key(2, true, true, false)), (text("A"), text("1")), "Caps Lock is for letters");
        assert_eq!(k.key(28, true, true, false), Route::Box(Typed::Enter));
        assert_eq!(k.key(28, false, false, false), Route::Nobody, "Enter closed it, and no window hears of that");
        assert_eq!((k.key(29, true, true, false), k.key(30, true, true, false)), (Route::Nobody, Route::Nobody), "no shortcuts");
    }

    #[test]
    fn a_text_sheet_takes_shortcuts() {
        let mut k = Keys::default();
        k.set_keymap(r#"{"source":"de","name":"DE","iso":true,"keys":{"44":["y","Y",""],"21":["z","Z",""],"47":["м","М",""]}}"#);
        let mut on = |code| k.key(code, true, true, true);
        assert_eq!(on(103), Route::Box(Typed::Edit(Key::Go(Go::Up, false))));
        assert_eq!((on(29), on(21)), (Route::Nobody, Route::Box(Typed::Edit(Key::Undo))), "by the letter, not the place");
        assert_eq!(on(47), Route::Box(Typed::Do(Shortcut::Paste)), "a keymap without these letters");
        assert_eq!((on(16), on(106)), (Route::Nobody, Route::Box(Typed::Edit(Key::Go(Go::WordRight, false)))));
        assert_eq!((on(42), on(21), on(107)), (Route::Nobody, Route::Box(Typed::Edit(Key::Redo)), Route::Box(Typed::Edit(Key::Go(Go::Bottom, true)))));
    }
}
