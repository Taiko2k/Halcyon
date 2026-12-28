//! Writes files and folders to where the user wants them. A name that is taken gets a number:
//! nothing is ever overwritten. All of it is for threads.

use std::ffi::{CString, OsStr};
use std::fs::{self, DirBuilder, OpenOptions};
use std::io::{self, Write};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use crate::convert::program::Stop;

pub const GONE: &str = "That is no longer there";
pub const STOPPED: &str = "Cancelled";
/// So much is copied before it is looked at whether to stop, bytes.
const PIECE: u64 = 16 << 20;

/// From where to where; and why not all of them.
pub type Placed = (Vec<(PathBuf, PathBuf)>, Option<String>);

/// How a copy says how far it is, and learns that it isn't wanted any more.
pub struct Way<'a> {
    stop: &'a Stop,
    /// Bytes that are copied, and of how many.
    report: &'a mut dyn FnMut(u64, u64),
    done: u64,
    total: u64,
}

impl<'a> Way<'a> {
    pub fn new(stop: &'a Stop, report: &'a mut dyn FnMut(u64, u64)) -> Self {
        Self { stop, report, done: 0, total: 0 }
    }

    /// Adds up what there is to copy. A file that only gets another name is none of it.
    fn expect(&mut self, folder: &Path, files: &[PathBuf], copied: bool) {
        use std::os::unix::fs::MetadataExt;
        fn size(p: &Path, stop: &Stop) -> u64 {
            let Ok(m) = p.symlink_metadata() else { return 0 };
            if m.is_dir() && !stop.asked() {
                return fs::read_dir(p).into_iter().flatten().flatten().map(|e| size(&e.path(), stop)).sum();
            }
            if m.is_file() { m.len() } else { 0 }
        }
        let drive = |p: &Path| p.symlink_metadata().ok().map(|m| m.dev());
        let to = folder.metadata().ok().map(|m| m.dev());
        self.total += files.iter().filter(|f| copied || drive(f) != to).map(|f| size(f, self.stop)).sum::<u64>();
    }

    fn copy(&mut self, from: &fs::File, to: &mut fs::File) -> io::Result<()> {
        use io::Read;
        loop {
            if self.stop.asked() {
                return Err(io::Error::other(STOPPED));
            }
            let n = io::copy(&mut from.take(PIECE), to)?;
            if n == 0 {
                return Ok(());
            }
            self.done += n;
            (self.report)(self.done, self.total.max(self.done));
        }
    }
}

/// What has no place on the disk yet.
#[derive(Clone, Debug, PartialEq)]
pub enum Content {
    /// The files that go into it; they are where they were.
    Folder(Vec<PathBuf>),
    Text(String),
}

/// `name`, or with a number before the extension.
fn numbered(name: &str, folder: bool, n: usize) -> String {
    let (stem, ext) = name.split_at(crate::extension(name, folder));
    format!("{stem} {n}{ext}")
}

/// The first of these names that `make` can have; it has to fail if there is something already.
fn first_free(folder: &Path, name: &OsStr, is_folder: bool, mut make: impl FnMut(&Path) -> io::Result<()>) -> io::Result<PathBuf> {
    for n in 1..10_000 {
        // Not every name is text.
        let to = if n < 2 { folder.join(name) } else { folder.join(numbered(&name.to_string_lossy(), is_folder, n)) };
        match make(&to) {
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
            r => return r.map(|()| to),
        }
    }
    Err(io::ErrorKind::AlreadyExists.into())
}

pub fn why(e: &io::Error) -> String {
    match e.kind() {
        io::ErrorKind::Other if e.to_string() == STOPPED => STOPPED,
        io::ErrorKind::PermissionDenied | io::ErrorKind::ReadOnlyFilesystem => "You may not write there",
        io::ErrorKind::StorageFull | io::ErrorKind::QuotaExceeded => "This drive is full",
        io::ErrorKind::NotFound => GONE,
        io::ErrorKind::CrossesDevices => "That is on another drive. Use the copy ring",
        _ => "That didn't work",
    }
    .into()
}

/// Writes it; where it is, and the names of files that could not be put into it.
pub fn write(folder: &Path, name: &str, content: &Content) -> Result<(PathBuf, Vec<String>), String> {
    let mut missing = Vec::new();
    let made = match content {
        Content::Text(text) => first_free(folder, name.as_ref(), false, |to| {
            let mut f = OpenOptions::new().write(true).create_new(true).open(to)?;
            // Half of it is worse than nothing; the file is ours.
            f.write_all(text.as_bytes()).inspect_err(|_| drop(fs::remove_file(to)))
        }),
        Content::Folder(files) => first_free(folder, name.as_ref(), true, |to| DirBuilder::new().create(to)).inspect(|to| {
            missing = files.iter().filter(|f| within(to, f) || copy(f, to, &mut Way::new(&Stop::default(), &mut |_, _| {})).is_err()).map(|f| shown(f)).collect();
        }),
    };
    made.map(|p| (p, missing)).map_err(|e| why(&e))
}

/// The folder is this file, or in it; also by way of a link.
fn within(folder: &Path, f: &Path) -> bool {
    let real = |p: &Path| p.canonicalize().unwrap_or_else(|_| p.to_path_buf());
    // A link itself is copied and moved, not what it leads to.
    !f.is_symlink() && real(folder).starts_with(real(f))
}

fn named(f: &Path) -> &OsStr {
    f.file_name().unwrap_or(OsStr::new("files"))
}

pub fn shown(f: &Path) -> String {
    named(f).to_string_lossy().into_owned()
}

/// Copies or moves files into a folder. What arrived, and why not all of them.
pub fn put(folder: &Path, files: &[PathBuf], moved: bool, way: &mut Way) -> Placed {
    if !moved {
        way.expect(folder, files, true);
    }
    let (mut done, mut problem) = (Vec::new(), None);
    for f in files {
        if way.stop.asked() {
            return (done, Some(STOPPED.into()));
        }
        let r = if within(folder, f) {
            Err("It can't go into itself".into())
        } else if moved {
            rename(f, folder).map_err(|e| why(&e))
        } else {
            copy(f, folder, way).map_err(|e| why(&e))
        };
        match r {
            Ok(to) => done.push((f.clone(), to)),
            Err(e) => problem = Some(e),
        }
    }
    (done, problem)
}

/// All that is in a folder, hidden files, too.
pub fn all_in(folder: &Path) -> Result<Vec<PathBuf>, String> {
    let mut all = fs::read_dir(folder).and_then(|d| d.map(|e| e.map(|e| e.path())).collect::<io::Result<Vec<_>>>()).map_err(|e| why(&e))?;
    all.sort();
    Ok(all)
}

/// Like [`put`]; what is moved goes to other drives, too.
pub fn place(folder: &Path, files: &[PathBuf], moved: bool, way: &mut Way) -> Placed {
    if !moved {
        return put(folder, files, false, way);
    }
    way.expect(folder, files, false);
    let (mut done, mut problem) = (Vec::new(), None);
    // What is there already stays as it is.
    for f in files.iter().filter(|f| f.parent() != Some(folder)) {
        if way.stop.asked() {
            return (done, Some(STOPPED.into()));
        }
        match if within(folder, f) { Err("It can't go into itself".into()) } else { send(folder, f, way) } {
            Ok(to) => done.push((f.clone(), to)),
            Err(e) => problem = Some(e),
        }
    }
    (done, problem)
}

/// Each file back to where it was; a folder that is gone by now is not made again.
pub fn back(moved: &[(PathBuf, PathBuf)], way: &mut Way) -> Placed {
    for (from, to) in moved {
        way.expect(from.parent().unwrap_or(Path::new("/")), std::slice::from_ref(to), false);
    }
    let (mut done, mut problem) = (Vec::new(), None);
    for (from, to) in moved {
        if way.stop.asked() {
            return (done, Some(STOPPED.into()));
        }
        // The name may be another one because its own was taken.
        let was = from.parent().ok_or("It was in no folder".to_string()).and_then(|p| send(p, to, way));
        match was {
            Ok(now) if now != *from && !from.exists() && fs::rename(&now, from).is_ok() => done.push((to.clone(), from.clone())),
            Ok(now) => done.push((to.clone(), now)),
            Err(e) => problem = Some(e),
        }
    }
    (done, problem)
}

/// Like [`put`] with a move; to another drive it is a copy, and the original goes when all of it is
/// there. For files of our own.
pub fn give(folder: &Path, files: &[PathBuf], way: &mut Way) -> Placed {
    let (mut done, mut problem) = put(folder, files, true, way);
    if done.len() < files.len() && !way.stop.asked() {
        let left: Vec<PathBuf> = files.iter().filter(|f| !done.iter().any(|d| d.0 == **f)).cloned().collect();
        let copied;
        (copied, problem) = put(folder, &left, false, way);
        // The original is a temporary file, and is tidied in time.
        done.extend(copied);
    }
    (done, problem)
}

/// Moves one file, also to another drive: there it is copied whole, and only then the original goes.
pub fn send(folder: &Path, file: &Path, way: &mut Way) -> Result<PathBuf, String> {
    match rename(file, folder) {
        Err(e) if e.kind() == io::ErrorKind::CrossesDevices => across(file, folder, way).map_err(|e| if e.kind() == io::ErrorKind::Other { e.to_string() } else { why(&e) }),
        r => r.map_err(|e| why(&e)),
    }
}

/// The original is only removed when the copy is safe on its drive, and is all of it.
fn across(from: &Path, folder: &Path, way: &mut Way) -> io::Result<PathBuf> {
    let state = || from.symlink_metadata().map(|m| (m.len(), m.modified().ok(), m.is_file()));
    let before = state()?;
    let to = copy(from, folder, way)?;
    let safe = || -> io::Result<()> {
        if before.2 {
            let new = OpenOptions::new().write(true).open(&to)?;
            if let Some(t) = before.1 {
                // Not every drive knows it.
                let _ = new.set_modified(t);
            }
            new.sync_all()?;
            // The name of the new file, too.
            fs::File::open(folder)?.sync_all()?;
        }
        if state()? != before || before.2 && to.metadata()?.len() != before.0 {
            return Err(io::Error::other("The file was being changed. It is still where it was"));
        }
        fs::remove_file(from)
    };
    // It must not be in both places. The copy is ours.
    safe().inspect_err(|_| drop(fs::remove_file(&to)))?;
    Ok(to)
}

fn rename(from: &Path, folder: &Path) -> io::Result<PathBuf> {
    let c = |p: &Path| CString::new(p.as_os_str().as_bytes()).map_err(|_| io::Error::from(io::ErrorKind::InvalidInput));
    let old = c(from)?;
    let is_folder = from.symlink_metadata()?.is_dir();
    first_free(folder, named(from), is_folder, |to| {
        let new = c(to)?;
        // SAFETY: both are C strings that outlive the call.
        match unsafe { libc::renameat2(libc::AT_FDCWD, old.as_ptr(), libc::AT_FDCWD, new.as_ptr(), libc::RENAME_NOREPLACE) } {
            0 => Ok(()),
            _ => Err(io::Error::last_os_error()),
        }
    })
}

/// A file, a link itself, or a folder with all in it. A pipe or a device is refused.
fn copy(from: &Path, folder: &Path, way: &mut Way) -> io::Result<PathBuf> {
    let meta = from.symlink_metadata()?;
    let name = named(from);
    if meta.is_symlink() {
        let to = fs::read_link(from)?;
        return first_free(folder, name, false, |new| std::os::unix::fs::symlink(&to, new));
    }
    if meta.is_dir() {
        let entries: Vec<PathBuf> = fs::read_dir(from)?.map(|e| e.map(|e| e.path())).collect::<io::Result<_>>()?;
        let to = first_free(folder, name, true, |new| DirBuilder::new().create(new))?;
        for e in entries {
            // Half of a folder is of no use to one who has stopped it; it is ours.
            copy(&e, &to, way).inspect_err(|_| if way.stop.asked() { drop(fs::remove_dir_all(&to)) })?;
        }
        return Ok(to);
    }
    if !meta.is_file() {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    let old = fs::File::open(from)?;
    first_free(folder, name, false, |to| {
        let mut new = OpenOptions::new().write(true).create_new(true).open(to)?;
        way.copy(&old, &mut new).inspect_err(|_| drop(fs::remove_file(to)))?;
        // Not every drive knows these.
        let _ = new.set_permissions(fs::Permissions::from_mode(meta.permissions().mode() & 0o777));
        Ok(())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn with<T>(work: impl FnOnce(&mut Way) -> T) -> T {
        work(&mut Way::new(&Stop::default(), &mut |_, _| {}))
    }

    fn put(folder: &Path, files: &[PathBuf], moved: bool) -> Placed {
        with(|w| super::put(folder, files, moved, w))
    }

    fn send(folder: &Path, file: &Path) -> Result<PathBuf, String> {
        with(|w| super::send(folder, file, w))
    }

    fn across(file: &Path, folder: &Path) -> io::Result<PathBuf> {
        with(|w| super::across(file, folder, w))
    }

    #[test]
    fn a_copy_says_how_far_it_is_and_leaves_nothing_when_stopped() {
        let dir = std::env::temp_dir().join(format!("halcyon-stop-test-{}", std::process::id()));
        let to = dir.join("to");
        fs::create_dir_all(dir.join("album")).unwrap();
        fs::create_dir(&to).unwrap();
        for n in ["a", "b", "c"] {
            fs::write(dir.join("album").join(n), vec![7; PIECE as usize + 5]).unwrap();
        }
        let (all, stop, mut seen) = (3 * (PIECE + 5), Stop::default(), Vec::new());
        let files = [dir.join("album")];
        let (done, problem) = super::put(&to, &files, false, &mut Way::new(&stop, &mut |a, b| seen.push((a, b))));
        assert_eq!((done.len(), problem, seen.last(), seen[0]), (1, None, Some(&(all, all)), (PIECE, all)));
        let r = super::put(&to, &files, false, &mut Way::new(&stop, &mut |a, _| if a > PIECE + 5 { stop.now() }));
        assert_eq!(r, (vec![], Some(STOPPED.into())));
        assert_eq!(fs::read_dir(&to).unwrap().count(), 1, "only the first copy");
        assert_eq!(fs::read_dir(&files[0]).unwrap().count(), 3, "the original is whole");
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_move_to_another_drive_copies_first() {
        let dir = std::env::temp_dir().join(format!("halcyon-across-test-{}", std::process::id()));
        let to = dir.join("to");
        fs::create_dir_all(&to).unwrap();
        let file = dir.join("a.txt");
        let old = std::time::SystemTime::now() - std::time::Duration::from_secs(9000);
        fs::write(&file, "new").unwrap();
        fs::File::options().write(true).open(&file).unwrap().set_modified(old).unwrap();
        fs::write(to.join("a.txt"), "kept").unwrap();
        assert_eq!(across(&file, &to).unwrap(), to.join("a 2.txt"));
        assert!(!file.exists());
        assert_eq!((fs::read_to_string(to.join("a.txt")).unwrap(), fs::read_to_string(to.join("a 2.txt")).unwrap()), ("kept".into(), "new".into()));
        assert_eq!(to.join("a 2.txt").metadata().unwrap().modified().unwrap(), old);
        assert_eq!(send(&to, &file), Err(GONE.into()));
        // What can't be written leaves the original.
        fs::write(&file, "new").unwrap();
        assert!(across(&file, &dir.join("nowhere")).is_err() && file.exists());
        // For real, where there is another drive.
        let shm = Path::new("/dev/shm");
        if let Ok(other) = shm.metadata().map(|m| std::os::unix::fs::MetadataExt::dev(&m))
            && other != std::os::unix::fs::MetadataExt::dev(&dir.metadata().unwrap())
        {
            let far = shm.join(dir.file_name().unwrap());
            fs::create_dir(&far).unwrap();
            let r = send(&far, &file);
            let there = fs::read_to_string(far.join("a.txt"));
            fs::remove_dir_all(&far).unwrap();
            assert_eq!((r, there.unwrap(), file.exists()), (Ok(far.join("a.txt")), "new".into(), false));
        }
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn nothing_is_overwritten() {
        let dir = std::env::temp_dir().join(format!("halcyon-make-test-{}", std::process::id()));
        let to = dir.join("to");
        fs::create_dir_all(dir.join("album/inner")).unwrap();
        fs::create_dir(&to).unwrap();
        let [a, b] = ["a.tar.gz", "album/inner/b"].map(|n| dir.join(n));
        fs::write(&a, "a").unwrap();
        fs::write(&b, "b").unwrap();
        fs::write(to.join("a.tar.gz"), "kept").unwrap();
        let read = |p: &Path| fs::read_to_string(p).unwrap();

        let (done, problem) = put(&to, &[a.clone(), dir.join("album"), dir.join("nowhere")], false);
        assert_eq!((done.len(), problem.as_deref()), (2, Some("That is no longer there")));
        assert_eq!((read(&to.join("a.tar.gz")), read(&to.join("a 2.tar.gz")), read(&to.join("album/inner/b"))), ("kept".into(), "a".into(), "b".into()));
        assert!(a.exists());
        assert_eq!(put(&to, &[a.clone()], true).0, [(a.clone(), to.join("a 3.tar.gz"))]);
        assert!(!a.exists() && read(&to.join("a 3.tar.gz")) == "a");
        assert_eq!(put(&dir.join("album/inner"), &[dir.join("album")], false).1.as_deref(), Some("It can't go into itself"));
        assert_eq!(put(&dir.join("album/inner"), &[dir.join("album")], true).0, []);
        // By another way, too.
        std::os::unix::fs::symlink(&dir, to.join("way")).unwrap();
        let (way, itself) = (to.join("way/album/inner"), Some("It can't go into itself"));
        assert_eq!(put(&way, &[dir.join("album")], false).1.as_deref(), itself);
        assert_eq!(put(&dir.join("album/inner"), &[to.join("way/album")], false).1.as_deref(), itself);
        assert_eq!(write(&way, "In", &Content::Folder(vec![dir.join("album")])).unwrap().1, ["album"]);
        fs::remove_dir(dir.join("album/inner/In")).unwrap();

        let text = Content::Text("hello".into());
        for name in ["New Text.txt", "New Text 2.txt"] {
            assert_eq!(write(&to, "New Text.txt", &text).unwrap(), (to.join(name), vec![]));
        }
        let folder = Content::Folder(vec![b.clone(), dir.join("gone"), dir.join("album")]);
        assert_eq!(write(&to, "New Folder", &folder).unwrap(), (to.join("New Folder"), vec!["gone".to_owned()]));
        assert!(write(&to, "New Folder", &folder).unwrap().0.ends_with("New Folder 2") && b.exists());
        assert_eq!((read(&to.join("New Folder/b")), read(&to.join("New Folder/album/inner/b"))), ("b".into(), "b".into()));
        assert_eq!(write(&dir.join("nowhere"), "x", &text), Err("That is no longer there".into()));
        fs::remove_dir_all(&dir).unwrap();
    }
}
