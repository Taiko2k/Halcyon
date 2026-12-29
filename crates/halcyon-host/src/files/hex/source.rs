//! What the hex viewer reads: pieces of a file, never all of it, and what its bytes are. Nothing here
//! knows how it looks, and all that touches the disk is for the gizmo's own thread.

use std::fs::{File, Metadata};
use std::io;
use std::os::unix::fs::{FileExt, MetadataExt, OpenOptionsExt};
use std::path::Path;
use std::sync::Arc;

/// One reading: many times what is seen at once, so that scrolling rarely waits.
pub const PIECE: usize = 64 << 10;
/// A piece begins at a multiple of this.
const PAGE: u64 = 4 << 10;
/// The longest character, bytes.
pub const LONGEST: u64 = 4;
/// The overview has so many parts, and looks at so many places in each, so many bytes long.
pub const PARTS: usize = 96;
const LOOKS: u64 = 4;
const LOOK: u64 = 1 << 10;

/// Tells whether a file is still the same.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Stamp {
    device: u64,
    inode: u64,
    pub size: u64,
    changed: (i64, i64),
}

impl Stamp {
    fn of(m: &Metadata) -> Self {
        Self { device: m.dev(), inode: m.ino(), size: m.len(), changed: (m.mtime(), m.mtime_nsec()) }
    }
}

/// Opened anew for each reading: a file that stays open would keep its drive from being taken out,
/// and one that is replaced would never show.
pub fn open(path: &Path) -> io::Result<(File, Stamp)> {
    // A pipe that nobody writes to must not hold up the thread.
    let file = File::options().read(true).custom_flags(libc::O_NONBLOCK).open(path)?;
    let about = file.metadata()?;
    if !about.is_file() {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "Only ordinary files can be shown"));
    }
    Ok((file, Stamp::of(&about)))
}

/// Up to `room` bytes from there on; fewer at the end of the file.
pub fn read(file: &File, at: u64, room: usize) -> io::Result<Vec<u8>> {
    let (mut bytes, mut got) = (vec![0; room], 0);
    while got < room {
        match file.read_at(&mut bytes[got..], at + got as u64) {
            Ok(0) => break,
            Ok(n) => got += n,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
    }
    bytes.truncate(got);
    Ok(bytes)
}

/// Where the piece begins that has `at` in its middle.
pub fn piece_for(at: u64) -> u64 {
    at.saturating_sub(PIECE as u64 / 2) / PAGE * PAGE
}

/// A piece of the file that is in memory. Clones share it.
#[derive(Clone, Debug)]
pub struct Piece {
    pub start: u64,
    bytes: Arc<[u8]>,
}

impl PartialEq for Piece {
    fn eq(&self, other: &Self) -> bool {
        self.start == other.start && Arc::ptr_eq(&self.bytes, &other.bytes)
    }
}

/// A character: where it begins, how many bytes it has, and what it is, if it can be seen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Letter {
    pub start: u64,
    pub len: u64,
    pub shown: Option<char>,
    /// It is one that the bytes really stand for, seen or not.
    pub valid: bool,
}

impl Piece {
    pub fn new(start: u64, bytes: Vec<u8>) -> Self {
        Self { start, bytes: bytes.into() }
    }

    pub fn end(&self) -> u64 {
        self.start + self.bytes.len() as u64
    }

    pub fn get(&self, at: u64) -> Option<u8> {
        self.bytes.get(usize::try_from(at.checked_sub(self.start)?).ok()?).copied()
    }

    /// All from `from` to `to` is in it, with what is needed to tell the characters there, as far
    /// as a file of this size has that.
    pub fn covers(&self, from: u64, to: u64, size: u64) -> bool {
        self.start <= from.saturating_sub(LONGEST) && self.end() >= (to + LONGEST).min(size)
    }

    /// The number of the character that begins there, `from` the start of the piece.
    pub fn code(&self, from: usize, len: u64) -> String {
        let bytes = self.bytes.get(from..from + len as usize).unwrap_or_default();
        std::str::from_utf8(bytes).ok().and_then(|s| s.chars().next()).map_or_else(String::new, |c| format!("U+{:04X}", u32::from(c)))
    }

    /// The character that a byte belongs to, as UTF-8. A byte that belongs to none stands for itself.
    pub fn letter(&self, at: u64) -> Letter {
        let alone = Letter { start: at, len: 1, shown: None, valid: false };
        let Some(byte) = self.get(at) else { return alone };
        if byte < 0x80 {
            let c = char::from(byte);
            return Letter { shown: (!c.is_control()).then_some(c), valid: true, ..alone };
        }
        // Back to the byte that it begins with.
        let Some(start) = (0..LONGEST).filter_map(|back| at.checked_sub(back)).find(|s| self.get(*s).is_some_and(|b| b & 0xC0 != 0x80)) else { return alone };
        let len = match self.get(start) {
            Some(0xC2..=0xDF) => 2,
            Some(0xE0..=0xEF) => 3,
            Some(0xF0..=0xF4) => 4,
            _ => return alone,
        };
        if start + len <= at || start + len > self.end() {
            return alone;
        }
        let from = (start - self.start) as usize;
        match std::str::from_utf8(&self.bytes[from..from + len as usize]).ok().and_then(|s| s.chars().next()) {
            Some(c) => Letter { start, len, shown: (!c.is_control() && !c.is_whitespace()).then_some(c), valid: true },
            None => alone,
        }
    }
}

/// What most of a part of the file is.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Kind {
    /// Not looked at yet.
    #[default]
    Unknown,
    /// Only zeros.
    Empty,
    Text,
    Data,
}

impl Kind {
    pub fn of(bytes: &[u8]) -> Self {
        let zeros = bytes.iter().filter(|b| **b == 0).count();
        if zeros * 100 >= bytes.len() * 95 {
            return Kind::Empty;
        }
        let mut read = 0;
        for part in bytes.utf8_chunks() {
            read += part.valid().bytes().filter(|b| !b.is_ascii_control() || matches!(b, b'\t' | b'\n' | b'\r')).count();
        }
        if read * 100 >= bytes.len() * 85 { Kind::Text } else { Kind::Data }
    }
}

/// How many parts the overview of a file has: a short file has no more than bytes.
pub fn parts(size: u64) -> usize {
    size.min(PARTS as u64) as usize
}

/// Looks at one part of the overview, in a few places only.
pub fn look_at(file: &File, size: u64, part: usize) -> io::Result<Kind> {
    let n = parts(size) as u128;
    let edge = |k: usize| (u128::from(size) * k as u128 / n.max(1)) as u64;
    let (from, to) = (edge(part), edge(part + 1));
    let long = to - from;
    if long <= LOOKS * LOOK {
        return Ok(Kind::of(&read(file, from, long as usize)?));
    }
    let mut seen = Vec::with_capacity((LOOKS * LOOK) as usize);
    for k in 0..LOOKS {
        seen.extend(read(file, from + (long - LOOK) / (LOOKS - 1) * k, LOOK as usize)?);
    }
    Ok(Kind::of(&seen))
}

/// The error in words for the user.
pub fn why(e: &io::Error) -> String {
    match e.kind() {
        io::ErrorKind::NotFound => "The file is gone".into(),
        io::ErrorKind::PermissionDenied => "You aren't allowed to read this file".into(),
        io::ErrorKind::InvalidInput => e.to_string(),
        _ => "The file can't be read".into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn letters_are_told_from_any_of_their_bytes() {
        let text = "aß光😀\n";
        let p = Piece::new(100, text.bytes().chain([0xE5, 0x85, 0x41, 0x89, 0xFF, 0xC0, 0x80]).collect());
        let mut at = 100;
        for c in text.chars() {
            let len = c.len_utf8() as u64;
            for b in at..at + len {
                assert_eq!(p.letter(b), Letter { start: at, len, shown: (c != '\n').then_some(c), valid: true }, "{c:?}");
            }
            at += len;
        }
        // One that is cut off, a byte in the middle of nothing, and those that are never right.
        for k in [0, 1, 3, 4, 5, 6] {
            assert_eq!(p.letter(at + k), Letter { start: at + k, len: 1, shown: None, valid: false }, "{k}");
        }
        assert_eq!(p.letter(at + 2).shown, Some('A'));
        assert_eq!((p.letter(99).valid, p.letter(5000).valid), (false, false));
    }

    #[test]
    fn a_piece_knows_whether_it_is_enough() {
        let p = Piece::new(4096, vec![0; 100]);
        assert!(p.covers(4100, 4150, 9000) && p.covers(4100, 4196, 4196), "the end of the file needs no more");
        assert!(!p.covers(4096, 4150, 9000) && !p.covers(4100, 4196, 9000));
        assert!(Piece::new(0, vec![1]).covers(0, 1, 1));
        assert_eq!((piece_for(10), piece_for(1 << 40)), (0, (1 << 40) - PIECE as u64 / 2));
    }

    #[test]
    fn the_overview_tells_text_from_data_and_nothing() {
        assert_eq!(Kind::of("Grüße aus Köln, 光\n".as_bytes()), Kind::Text);
        assert_eq!(Kind::of(&[0; 64]), Kind::Empty);
        assert_eq!(Kind::of(&(0..=255).collect::<Vec<u8>>()), Kind::Data);
    }

    #[test]
    fn a_huge_file_is_read_in_places() {
        let path = std::env::temp_dir().join(format!("halcyon-hex-source-{}", std::process::id()));
        let size = 5 << 40;
        let made = File::create(&path).unwrap();
        // It has no contents on the disk but this.
        made.set_len(size).unwrap();
        made.write_all_at("the end".as_bytes(), size - 7).unwrap();
        let (file, stamp) = open(&path).unwrap();
        assert_eq!((stamp.size, read(&file, size - 3, PIECE).unwrap()), (size, b"end".to_vec()));
        assert!((0..PARTS).all(|k| look_at(&file, size, k).unwrap() == Kind::Empty));
        std::fs::write(&path, "short").unwrap();
        let (file, new) = open(&path).unwrap();
        assert!(new != stamp && parts(5) == 5 && look_at(&file, 5, 4).unwrap() == Kind::Text);
        std::fs::remove_file(&path).unwrap();
        assert_eq!(why(&open(&path).unwrap_err()), "The file is gone");
        assert!(open(Path::new("/dev/zero")).is_err() && open(&std::env::temp_dir()).is_err());
    }
}
