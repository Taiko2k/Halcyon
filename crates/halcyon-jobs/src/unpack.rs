//! Unpacks an archive into a folder of its own among the temporary files. An archive is a stranger's:
//! what is in it is only written through [`Out`], which refuses names and links that lead
//! elsewhere, and stops before the disk is full. All of it is there at the end, or nothing.

use std::cell::Cell;
use std::collections::BTreeMap;
use std::ffi::{OsStr, OsString};
use std::fs::{self, File, OpenOptions};
use std::io::{self, BufRead, BufReader, Read, Seek, SeekFrom, Write};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::OpenOptionsExt;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::convert::program::{Stop, Trouble, last_in_line};
use crate::convert::work::{FULL, free};
use crate::make;
use crate::temp::Temp;

/// This one can only be opened with a password.
pub const LOCKED: &str = "Needs a password";
const DAMAGED: &str = "This archive is damaged";
const OUTSIDE: &str = "It wants to write outside its folder";
const EMPTY: &str = "There is nothing in it";
const STRANGE: &str = "There is something in it that is no file";
const UNKNOWN: &str = "It is packed in a way Halcyon doesn't know";
const LARGE: &str = "It unpacks to far more than it should";
const MANY: &str = "There are too many files in it";
const DEEP: &str = "Its folders are too deep";
const MEMORY: &str = "It needs too much memory";

/// So much may always come out, bytes; more than that only if it isn't a wild multiple of the archive.
const PLENTY: u64 = 10 << 30;
const WILD: u64 = 200;
const FILES: u64 = 1_000_000;
const DEPTH: usize = 100;
/// After so many bytes or files it looks at the disk again.
const PIECE: u64 = 16 << 20;
const SOME: u64 = 1000;
/// What a decoder may need, KiB.
const ROOM: u32 = 1 << 20;
/// Names and the like before a file in a tar, and what may follow the last one, bytes.
const HEAD: u64 = 4 << 20;
/// A link's target is no longer.
const TARGET: u64 = 4096;
const SAYS: Duration = Duration::from_millis(100);

#[derive(Clone, Copy, Debug, PartialEq)]
enum Press {
    None,
    Gz,
    Bz2,
    Xz,
    Zst,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Kind {
    Zip,
    Seven,
    Tar(Press),
    /// One file.
    One(Press),
}

/// The longer ones first.
const KINDS: [(&str, Kind); 16] = [
    (".tar.gz", Kind::Tar(Press::Gz)),
    (".tar.bz2", Kind::Tar(Press::Bz2)),
    (".tar.xz", Kind::Tar(Press::Xz)),
    (".tar.zst", Kind::Tar(Press::Zst)),
    (".tgz", Kind::Tar(Press::Gz)),
    (".tbz", Kind::Tar(Press::Bz2)),
    (".tbz2", Kind::Tar(Press::Bz2)),
    (".txz", Kind::Tar(Press::Xz)),
    (".tzst", Kind::Tar(Press::Zst)),
    (".tar", Kind::Tar(Press::None)),
    (".zip", Kind::Zip),
    (".7z", Kind::Seven),
    (".gz", Kind::One(Press::Gz)),
    (".bz2", Kind::One(Press::Bz2)),
    (".xz", Kind::One(Press::Xz)),
    (".zst", Kind::One(Press::Zst)),
];
/// The last extensions of all that can be unpacked, for a menu.
pub const EXTENSIONS: &[&str] = &["zip", "7z", "tar", "tgz", "tbz", "tbz2", "txz", "tzst", "gz", "bz2", "xz", "zst"];

/// What it is, and its name without that.
fn kind(name: &OsStr) -> Option<(Kind, &OsStr)> {
    let bytes = name.as_bytes();
    KINDS.iter().find_map(|(end, kind)| {
        let at = bytes.len().checked_sub(end.len())?;
        bytes[at..].eq_ignore_ascii_case(end.as_bytes()).then(|| (*kind, OsStr::from_bytes(&bytes[..at])))
    })
}

/// How far it is.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Step {
    /// None: that can't be said yet.
    pub part: Option<f32>,
    pub files: u64,
    /// Of how many files, if the archive says it.
    pub of: Option<u64>,
}

/// Opened once, it is the same archive under any name.
pub fn open(path: &Path) -> Result<File, Trouble> {
    // A pipe would wait for its other side.
    let file = OpenOptions::new().read(true).custom_flags(libc::O_NONBLOCK).open(path).map_err(|_| Trouble::say("The archive can't be opened"))?;
    if file.metadata().is_ok_and(|m| m.is_file()) { Ok(file) } else { Err(Trouble::say("This is no archive")) }
}

/// The folder with what was in it: the one that the archive has, or a new one with its name if there
/// are several things or a loose file. The thread it is on goes behind all others for good.
pub fn unpack(file: &File, name: &OsStr, temp: &Temp, reserve: u64, stop: &Stop, report: &mut dyn FnMut(Step)) -> Result<PathBuf, Trouble> {
    let (kind, stem) = kind(name).ok_or_else(|| Trouble::say(UNKNOWN))?;
    last_in_line(0);
    let entry = Entry { path: temp.folder().map_err(|e| Trouble::Said(make::why(&e)))?, keep: false };
    let packed = file.metadata().map_or(0, |m| m.len());
    let mut out = Out::new(entry.path.join("in"), packed, reserve, stop, report)?;
    let read = Rc::new(Cell::new(0));
    let mut source = Source { file, read: read.clone(), stop };
    // The readers are not ours, and a damaged archive may be more than they are ready for.
    let done = catch_unwind(AssertUnwindSafe(|| {
        source.seek(SeekFrom::Start(0)).map_err(damaged)?;
        match kind {
            Kind::Zip => zip(source, &mut out),
            Kind::Seven => seven(source, &mut out),
            Kind::Tar(press) => {
                out.read = Some(read);
                tar(plain(source, press)?, &mut out)
            }
            Kind::One(press) => {
                (out.read, out.of) = (Some(read), Some(1));
                let name = if stem.is_empty() { OsStr::new("file") } else { stem };
                out.file(&[name.into()], &mut plain(source, press)?, false, None)
            }
        }
    }));
    // Whatever that led to.
    if stop.asked() {
        return Err(Trouble::Stopped);
    }
    done.unwrap_or_else(|_| Err(Trouble::say(DAMAGED)))?;
    let folder = out.finish(&entry.path.join("out"), stem)?;
    if stop.asked() {
        return Err(Trouble::Stopped);
    }
    Ok(entry.keep(folder))
}

/// A folder that goes, with all that is in it, unless its result is there.
struct Entry {
    path: PathBuf,
    keep: bool,
}

impl Entry {
    fn keep(mut self, result: PathBuf) -> PathBuf {
        self.keep = true;
        result
    }
}

impl Drop for Entry {
    fn drop(&mut self) {
        if !self.keep && let Err(e) = fs::remove_dir_all(&self.path) {
            log::warn!("[jobs] what was unpacked is not all deleted: {e}");
        }
    }
}

fn damaged(e: io::Error) -> Trouble {
    // Both xz and 7z say it this way.
    Trouble::say(if e.kind() == io::ErrorKind::OutOfMemory { MEMORY } else { DAMAGED })
}

fn disk(e: io::Error) -> Trouble {
    match e.kind() {
        io::ErrorKind::StorageFull | io::ErrorKind::QuotaExceeded => Trouble::say(FULL),
        // Such as one that is a file and a folder, or too long.
        io::ErrorKind::AlreadyExists | io::ErrorKind::NotADirectory | io::ErrorKind::IsADirectory | io::ErrorKind::InvalidFilename => Trouble::say("Its names can't be used here"),
        _ => Trouble::Said(make::why(&e)),
    }
}

// ---- what is written

/// A name in the archive, in parts that each are the name of a file or folder.
type Name = Vec<OsString>;

/// None: it leads elsewhere. An empty one is the folder that all is in. `back`: "\" is between folders,
/// too.
fn parts(name: &[u8], back: bool) -> Option<Name> {
    let between = |b: &u8| *b == b'/' || back && *b == b'\\';
    if name.contains(&0) || name.first().is_some_and(between) {
        return None;
    }
    // "C:"
    if back && matches!(name, [d, b':', ..] if d.is_ascii_alphabetic()) {
        return None;
    }
    let all = name.split(between).filter(|p| !p.is_empty() && *p != b".");
    all.map(|p| (p != b"..").then(|| OsStr::from_bytes(p).to_owned())).collect()
}

struct Out<'a> {
    /// All of it goes here first.
    root: PathBuf,
    /// The folder of the last file: it is there.
    last: Option<PathBuf>,
    /// They are made at the end, so that nothing is ever written through one.
    links: BTreeMap<PathBuf, OsString>,
    packed: u64,
    reserve: u64,
    stop: &'a Stop,
    report: &'a mut dyn FnMut(Step),
    said: Option<Instant>,
    bytes: u64,
    files: u64,
    /// All that came, also folders and links.
    entries: u64,
    looked: (u64, u64),
    /// Bytes and files in all, if the archive says it.
    total: Option<u64>,
    of: Option<u64>,
    /// So much of the archive has been read, if that says how far it is.
    read: Option<Rc<Cell<u64>>>,
}

impl<'a> Out<'a> {
    fn new(root: PathBuf, packed: u64, reserve: u64, stop: &'a Stop, report: &'a mut dyn FnMut(Step)) -> Result<Self, Trouble> {
        fs::create_dir(&root).map_err(disk)?;
        Ok(Self { root, last: None, links: BTreeMap::new(), packed, reserve, stop, report, said: None, bytes: 0, files: 0, entries: 0, looked: (0, 0), total: None, of: None, read: None })
    }

    /// What the archive says there will be. It may lie, so what comes is counted all the same.
    fn expect(&mut self, bytes: u64, files: u64, entries: u64) -> Result<(), Trouble> {
        (self.total, self.of) = (Some(bytes), Some(files));
        if entries > FILES {
            return Err(Trouble::say(MANY));
        }
        self.sane(bytes)?;
        self.room(bytes)
    }

    fn sane(&self, bytes: u64) -> Result<(), Trouble> {
        if bytes > PLENTY && bytes / WILD > self.packed { Err(Trouble::say(LARGE)) } else { Ok(()) }
    }

    fn room(&self, need: u64) -> Result<(), Trouble> {
        if free(&self.root).is_none_or(|f| f >= need.saturating_add(self.reserve)) { Ok(()) } else { Err(Trouble::say(FULL)) }
    }

    /// Before each piece that is written.
    fn check(&mut self) -> Result<(), Trouble> {
        if self.stop.asked() {
            return Err(Trouble::Stopped);
        }
        if self.entries > FILES {
            return Err(Trouble::say(MANY));
        }
        self.sane(self.bytes)?;
        if self.bytes - self.looked.0 >= PIECE || self.entries - self.looked.1 >= SOME {
            self.looked = (self.bytes, self.entries);
            self.room(0)?;
        }
        if self.said.is_none_or(|t| t.elapsed() >= SAYS) {
            self.say();
        }
        Ok(())
    }

    fn say(&mut self) {
        self.said = Some(Instant::now());
        let share = |a: u64, b: u64| (b > 0).then(|| (a as f64 / b as f64).min(1.0) as f32);
        let part = match &self.read {
            Some(read) => share(read.get(), self.packed),
            None => self.total.and_then(|t| share(self.bytes, t)).or_else(|| share(self.files, self.of?)),
        };
        (self.report)(Step { part, files: self.files, of: self.of });
    }

    /// Where it will be; the folders before it are made.
    fn place(&mut self, name: &[OsString]) -> Result<PathBuf, Trouble> {
        self.entries += 1;
        self.check()?;
        let Some((_, before)) = name.split_last() else { return Err(Trouble::say(OUTSIDE)) };
        self.folders(before)?;
        Ok(name.iter().fold(self.root.clone(), |p, n| p.join(n)))
    }

    fn folders(&mut self, name: &[OsString]) -> Result<(), Trouble> {
        if name.len() > DEPTH {
            return Err(Trouble::say(DEEP));
        }
        let all: PathBuf = name.iter().collect();
        let at = self.root.join(&all);
        if self.last.as_ref() == Some(&at) {
            return Ok(());
        }
        if !self.links.is_empty() && all.ancestors().any(|a| self.links.contains_key(a)) {
            return Err(Trouble::say(OUTSIDE));
        }
        fs::create_dir_all(&at).map_err(disk)?;
        self.last = Some(at);
        Ok(())
    }

    fn folder(&mut self, name: &[OsString]) -> Result<(), Trouble> {
        self.entries += 1;
        self.check()?;
        self.folders(name)
    }

    /// A later one with the same name takes the place of the first.
    fn clear(&mut self, at: &Path) -> Result<(), Trouble> {
        if !self.links.is_empty() && let Ok(name) = at.strip_prefix(&self.root) {
            self.links.remove(name);
        }
        match fs::remove_file(at) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => Err(disk(e)),
            _ => Ok(()),
        }
    }

    fn file(&mut self, name: &[OsString], from: &mut dyn Read, runs: bool, changed: Option<SystemTime>) -> Result<(), Trouble> {
        let at = self.place(name)?;
        let new = || OpenOptions::new().write(true).create_new(true).mode(if runs { 0o777 } else { 0o666 }).open(&at);
        let mut to = match new() {
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {
                self.clear(&at)?;
                new()
            }
            r => r,
        }
        .map_err(disk)?;
        self.clear_link(name);
        let mut piece = vec![0; 128 << 10];
        loop {
            let n = match from.read(&mut piece) {
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                r => r.map_err(damaged)?,
            };
            if n == 0 {
                break;
            }
            self.bytes += n as u64;
            self.check()?;
            to.write_all(&piece[..n]).map_err(disk)?;
        }
        if let Some(t) = changed {
            // Not every drive knows every time.
            let _ = to.set_modified(t);
        }
        self.files += 1;
        Ok(())
    }

    fn clear_link(&mut self, name: &[OsString]) {
        if !self.links.is_empty() {
            self.links.remove(&name.iter().collect::<PathBuf>());
        }
    }

    fn link(&mut self, name: &[OsString], to: &[u8]) -> Result<(), Trouble> {
        let at = self.place(name)?;
        self.clear(&at)?;
        self.links.insert(name.iter().collect(), OsStr::from_bytes(to).to_owned());
        self.files += 1;
        Ok(())
    }

    /// A second name for a file that is there already.
    fn same(&mut self, name: &[OsString], as_: &[OsString]) -> Result<(), Trouble> {
        let at = self.place(name)?;
        let first = as_.iter().fold(self.root.clone(), |p, n| p.join(n));
        if first != at {
            // No link is on the way to it: they are not made yet.
            if !first.symlink_metadata().is_ok_and(|m| m.is_file()) {
                return Err(Trouble::say(DAMAGED));
            }
            self.clear(&at)?;
            fs::hard_link(&first, &at).map_err(disk)?;
        }
        self.files += 1;
        Ok(())
    }

    /// Makes the links, and gives the folder its place and name.
    fn finish(self, to: &Path, stem: &OsStr) -> Result<PathBuf, Trouble> {
        self.room(0)?;
        let mut tops = fs::read_dir(&self.root).and_then(|d| d.take(2).collect::<io::Result<Vec<_>>>()).map_err(disk)?;
        let loose = self.links.keys().any(|l| l.components().count() == 1);
        if tops.is_empty() && !loose {
            return Err(Trouble::say(EMPTY));
        }
        let one = tops.pop().filter(|t| tops.is_empty() && !loose && t.file_type().is_ok_and(|t| t.is_dir()));
        for (name, target) in &self.links {
            if !stays(name, target.as_bytes(), one.is_some()) {
                return Err(Trouble::say(OUTSIDE));
            }
            std::os::unix::fs::symlink(target, self.root.join(name)).map_err(disk)?;
        }
        fs::create_dir(to).map_err(disk)?;
        let (from, name) = match one {
            Some(top) => (top.path(), top.file_name()),
            None if matches!(stem.as_bytes(), b"" | b"." | b"..") => (self.root.clone(), "Archive".into()),
            None => (self.root.clone(), stem.to_owned()),
        };
        let to = to.join(name);
        fs::rename(&from, &to).map_err(disk)?;
        // It is empty, if it is still there.
        let _ = fs::remove_dir(&self.root);
        Ok(to)
    }
}

/// A link that leads to something in the folder that is given to the user. ".." may only be at its
/// beginning: after another link, it would not lead where it seems to. `one`: that folder is the first
/// part of the name.
fn stays(name: &Path, target: &[u8], one: bool) -> bool {
    if target.is_empty() || target.contains(&0) || target[0] == b'/' {
        return false;
    }
    let deep = name.components().count() - 1 - usize::from(one);
    let mut parts = target.split(|b| *b == b'/').filter(|p| !p.is_empty() && *p != b".").peekable();
    let mut up = 0;
    while parts.next_if(|p| *p == b"..").is_some() {
        up += 1;
    }
    up <= deep && parts.all(|p| p != b"..")
}

// ---- what is read

/// The archive. When it is to stop, all that reads it ends.
struct Source<'a> {
    file: &'a File,
    read: Rc<Cell<u64>>,
    stop: &'a Stop,
}

impl Read for Source<'_> {
    fn read(&mut self, to: &mut [u8]) -> io::Result<usize> {
        if self.stop.asked() {
            return Err(io::Error::other(make::STOPPED));
        }
        let n = self.file.read(to)?;
        self.read.set(self.read.get() + n as u64);
        Ok(n)
    }
}

impl Seek for Source<'_> {
    fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
        self.file.seek(to)
    }
}

/// Some are several in a row. Other things after the last one don't matter: tapes are filled up.
struct Gz<R: BufRead>(Option<flate2::bufread::GzDecoder<R>>);

impl<R: BufRead> Read for Gz<R> {
    fn read(&mut self, to: &mut [u8]) -> io::Result<usize> {
        while let Some(now) = &mut self.0 {
            let n = now.read(to)?;
            if n > 0 || to.is_empty() {
                return Ok(n);
            }
            let mut rest = self.0.take().unwrap().into_inner();
            if rest.fill_buf()?.first() == Some(&0x1f) {
                self.0 = Some(flate2::bufread::GzDecoder::new(rest));
            }
        }
        Ok(0)
    }
}

fn plain<'a>(source: Source<'a>, press: Press) -> Result<Box<dyn Read + 'a>, Trouble> {
    let source = BufReader::with_capacity(128 << 10, source);
    Ok(match press {
        Press::None => Box::new(source),
        Press::Gz => Box::new(Gz(Some(flate2::bufread::GzDecoder::new(source)))),
        Press::Bz2 => Box::new(bzip2::bufread::MultiBzDecoder::new(source)),
        Press::Xz => Box::new(lzma_rust2::XzReader::new_mem_limit(source, true, ROOM)),
        Press::Zst => {
            let mut d = zstd::stream::read::Decoder::with_buffer(source).map_err(damaged)?;
            // As much as "zstd --long=30" makes: 1 GiB.
            d.window_log_max(30).map_err(damaged)?;
            Box::new(d)
        }
    })
}

/// The kinds of files in what Unix calls a mode; 0: it doesn't say.
#[derive(Clone, Copy, PartialEq)]
enum What {
    File,
    Folder,
    Link,
    Strange,
}

fn what(mode: u32) -> What {
    match mode & libc::S_IFMT {
        0 | libc::S_IFREG => What::File,
        libc::S_IFDIR => What::Folder,
        libc::S_IFLNK => What::Link,
        _ => What::Strange,
    }
}

/// The target of a link is what is in it.
fn target(from: &mut dyn Read) -> Result<Vec<u8>, Trouble> {
    let mut to = Vec::new();
    from.take(TARGET + 1).read_to_end(&mut to).map_err(damaged)?;
    if to.len() as u64 > TARGET { Err(Trouble::say(DAMAGED)) } else { Ok(to) }
}

fn zip(source: Source, out: &mut Out) -> Result<(), Trouble> {
    use zip::result::ZipError;
    let trouble = |e: ZipError| match e {
        ZipError::UnsupportedArchive(ZipError::PASSWORD_REQUIRED) | ZipError::InvalidPassword => Trouble::say(LOCKED),
        ZipError::UnsupportedArchive(_) | ZipError::CompressionMethodNotSupported(_) => Trouble::say(UNKNOWN),
        ZipError::Io(e) => damaged(e),
        _ => Trouble::say(DAMAGED),
    };
    let mut all = zip::ZipArchive::new(BufReader::new(source)).map_err(trouble)?;
    let (mut bytes, mut files) = (0u64, 0);
    // Before anything is written: the last one may be the one that is protected.
    for i in 0..all.len() {
        let e = all.by_index_data(i).map_err(trouble)?;
        if e.encrypted() {
            return Err(Trouble::say(LOCKED));
        }
        if !e.is_dir() {
            (bytes, files) = (bytes.saturating_add(e.size()), files + 1);
        }
    }
    out.expect(bytes, files, all.len() as u64)?;
    for i in 0..all.len() {
        let mut e = all.by_index(i).map_err(trouble)?;
        let name = parts(e.name().map_or_else(|_| e.name_raw().to_vec(), |n| n.as_bytes().to_vec()).as_slice(), true).ok_or_else(|| Trouble::say(OUTSIDE))?;
        let mode = e.unix_mode().unwrap_or(0);
        match what(mode) {
            _ if e.is_dir() => out.folder(&name)?,
            What::Folder => out.folder(&name)?,
            What::Strange => return Err(Trouble::say(STRANGE)),
            What::Link => {
                let to = target(&mut e)?;
                out.link(&name, &to)?;
            }
            What::File => {
                let changed = e.last_modified().and_then(local);
                out.file(&name, &mut e, mode & 0o111 != 0, changed)?;
            }
        }
    }
    Ok(())
}

/// A zip has the time that a clock on the wall showed.
fn local(t: zip::DateTime) -> Option<SystemTime> {
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    (tm.tm_year, tm.tm_mon, tm.tm_mday) = (i32::from(t.year()) - 1900, i32::from(t.month()) - 1, i32::from(t.day()));
    (tm.tm_hour, tm.tm_min, tm.tm_sec, tm.tm_isdst) = (i32::from(t.hour()), i32::from(t.minute()), i32::from(t.second()), -1);
    let s = unsafe { libc::mktime(&mut tm) };
    since(u64::try_from(s).ok()?)
}

fn since(seconds: u64) -> Option<SystemTime> {
    UNIX_EPOCH.checked_add(Duration::from_secs(seconds))
}

fn seven(source: Source, out: &mut Out) -> Result<(), Trouble> {
    use sevenz_rust2::{ArchiveReader, Error, Password};
    let trouble = |e: Error| match e {
        Error::PasswordRequired | Error::MaybeBadPassword(_) => Trouble::say(LOCKED),
        Error::MaxMemLimited { .. } => Trouble::say(MEMORY),
        Error::UnsupportedCompressionMethod(_) | Error::Unsupported(_) | Error::ExternalUnsupported | Error::UnsupportedVersion { .. } => Trouble::say(UNKNOWN),
        Error::Io(e, _) => damaged(e),
        _ => Trouble::say(DAMAGED),
    };
    let mut all = ArchiveReader::new_with_memory_limit(BufReader::new(source), Password::empty(), ROOM as usize).map_err(trouble)?;
    let a = all.archive();
    if (0..a.files.len()).any(|i| a.is_file_encrypted(i)) {
        return Err(Trouble::say(LOCKED));
    }
    let files = a.files.iter().filter(|f| !f.is_directory);
    let (bytes, count) = files.fold((0u64, 0), |(b, n), f| (b.saturating_add(f.size), n + 1));
    let entries = a.files.len() as u64;
    out.expect(bytes, count, entries)?;
    // What went wrong on our side, which its error can't carry.
    let mut ours = None;
    let done = all.for_each_entries(|e, from| {
        let mut one = || {
            if e.is_anti_item {
                return Ok(());
            }
            let name = parts(e.name.as_bytes(), true).ok_or_else(|| Trouble::say(OUTSIDE))?;
            // Those made on Unix have its mode in the upper half.
            let mode = if e.has_windows_attributes && e.windows_attributes & 0x8000 != 0 { e.windows_attributes >> 16 } else { 0 };
            match what(mode) {
                _ if e.is_directory => out.folder(&name),
                What::Folder => out.folder(&name),
                What::Strange => Err(Trouble::say(STRANGE)),
                What::Link => out.link(&name, &target(from)?),
                What::File => {
                    let changed = e.has_last_modified_date.then(|| SystemTime::from(e.last_modified_date));
                    out.file(&name, from, mode & 0o111 != 0, changed)
                }
            }
        };
        one().map(|()| true).map_err(|t| {
            ours = Some(t);
            Error::Other("".into())
        })
    });
    match ours {
        Some(t) => Err(t),
        None => done.map_err(trouble),
    }
}

/// Between two files it gives out only so much: a name could go on for as long as the disk is large.
struct Heads<R> {
    from: R,
    left: Rc<Cell<Option<u64>>>,
}

impl<R: Read> Read for Heads<R> {
    fn read(&mut self, to: &mut [u8]) -> io::Result<usize> {
        let most = self.left.get().map_or(to.len(), |l| to.len().min(l as usize));
        if most == 0 && !to.is_empty() {
            return Err(io::ErrorKind::InvalidData.into());
        }
        let n = self.from.read(&mut to[..most])?;
        self.left.set(self.left.get().map(|l| l - n as u64));
        Ok(n)
    }
}

fn tar(from: Box<dyn Read + '_>, out: &mut Out) -> Result<(), Trouble> {
    use ::tar::EntryType;
    let left = Rc::new(Cell::new(None));
    let mut all = ::tar::Archive::new(Heads { from, left: left.clone() });
    let mut entries = all.entries().map_err(damaged)?;
    loop {
        left.set(Some(HEAD));
        let Some(e) = entries.next() else { break };
        let mut e = e.map_err(damaged)?;
        left.set(None);
        let head = e.header();
        let (kind, runs) = (head.entry_type(), head.mode().unwrap_or(0) & 0o111 != 0);
        let changed = head.mtime().ok().and_then(since);
        // A word about the archive, or what others only have for themselves.
        if kind.is_pax_global_extensions() || kind.as_byte() == b'V' {
            let mut skipped = [0; 4096];
            while e.read(&mut skipped).map_err(damaged)? > 0 {
                out.check()?;
            }
            continue;
        }
        let holes = e.pax_extensions().map_err(damaged)?.is_some_and(|mut x| x.any(|x| x.is_ok_and(|x| x.key_bytes().starts_with(b"GNU.sparse."))));
        if holes {
            return Err(Trouble::say(UNKNOWN));
        }
        let name = |bytes: &[u8]| parts(bytes, false).ok_or_else(|| Trouble::say(OUTSIDE));
        let at = name(&e.path_bytes())?;
        match kind {
            EntryType::Directory => out.folder(&at)?,
            // An old way to say the same.
            EntryType::Regular if e.path_bytes().ends_with(b"/") => out.folder(&at)?,
            EntryType::Regular | EntryType::Continuous | EntryType::GNUSparse => out.file(&at, &mut e, runs, changed)?,
            EntryType::Symlink => {
                let to = e.link_name_bytes().ok_or_else(|| Trouble::say(DAMAGED))?.into_owned();
                out.link(&at, &to)?;
            }
            EntryType::Link => {
                let to = name(&e.link_name_bytes().ok_or_else(|| Trouble::say(DAMAGED))?)?;
                out.same(&at, &to)?;
            }
            _ => return Err(Trouble::say(STRANGE)),
        }
    }
    // What it is packed in checks itself at its end.
    left.set(None);
    io::copy(&mut all.into_inner().take(HEAD), &mut io::sink()).map_err(damaged)?;
    Ok(())
}

#[cfg(test)]
mod tests;
