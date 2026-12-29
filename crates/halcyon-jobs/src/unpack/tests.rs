use std::io::Cursor;
use std::os::unix::fs::PermissionsExt;

use super::*;

/// What goes into an archive: name, content, mode.
type Item<'a> = (&'a str, &'a [u8], u32);
const FILE: u32 = libc::S_IFREG | 0o644;
const LINK: u32 = libc::S_IFLNK | 0o777;
const FOLDER: u32 = libc::S_IFDIR | 0o755;

struct Bench {
    dir: PathBuf,
    temp: Temp,
}

impl Bench {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("halcyon-unpack-{name}-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let temp = Temp::spawn(dir.join("temporary"));
        Self { dir, temp }
    }

    fn unpack_with(&self, name: &str, bytes: &[u8], reserve: u64, stop: &Stop, report: &mut dyn FnMut(Step)) -> Result<PathBuf, Trouble> {
        let path = self.dir.join(name);
        fs::write(&path, bytes).unwrap();
        let before = self.left();
        let r = unpack(&open(&path).unwrap(), name.as_ref(), &self.temp, reserve, stop, report);
        assert_eq!(fs::read(&path).unwrap(), bytes, "the archive itself stays as it is");
        if r.is_err() {
            assert_eq!(self.left(), before, "nothing is left of {name}");
        }
        r
    }

    fn unpack(&self, name: &str, bytes: &[u8]) -> Result<PathBuf, Trouble> {
        self.unpack_with(name, bytes, 0, &Stop::default(), &mut |_| {})
    }

    /// Why not.
    fn refused(&self, name: &str, bytes: &[u8]) -> String {
        match self.unpack(name, bytes) {
            Err(Trouble::Said(why)) => why,
            other => panic!("{name}: {other:?}"),
        }
    }

    /// Entries among the temporary files.
    fn left(&self) -> usize {
        fs::read_dir(self.dir.join("temporary/halcyon")).map_or(0, Iterator::count)
    }
}

impl Drop for Bench {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}

/// All in a folder, with the folder's own name first: "a/b", and "a/c -> b" for a link.
fn tree(folder: &Path) -> Vec<String> {
    fn go(at: &Path, name: String, all: &mut Vec<String>) {
        let meta = at.symlink_metadata().unwrap();
        if meta.is_symlink() {
            return all.push(format!("{name} -> {}", fs::read_link(at).unwrap().display()));
        }
        if !meta.is_dir() {
            return all.push(name);
        }
        let mut names: Vec<_> = fs::read_dir(at).unwrap().map(|e| e.unwrap().file_name()).collect();
        names.sort();
        if names.is_empty() {
            all.push(format!("{name}/"));
        }
        for n in names {
            go(&at.join(&n), format!("{name}/{}", n.to_string_lossy()), all);
        }
    }
    let mut all = Vec::new();
    go(folder, make::shown(folder), &mut all);
    all
}

fn a_tar(items: &[Item]) -> Vec<u8> {
    let mut t = ::tar::Builder::new(Vec::new());
    for (name, content, mode) in items {
        let mut h = ::tar::Header::new_gnu();
        // As they are: the builder itself would refuse the bad ones.
        h.as_old_mut().name[..name.len()].copy_from_slice(name.as_bytes());
        h.set_mode(mode & 0o7777);
        h.set_mtime(1_000_000_000);
        let content = match mode & libc::S_IFMT {
            libc::S_IFLNK => {
                h.set_entry_type(::tar::EntryType::Symlink);
                h.as_old_mut().linkname[..content.len()].copy_from_slice(content);
                &[]
            }
            libc::S_IFDIR => {
                h.set_entry_type(::tar::EntryType::Directory);
                &[]
            }
            libc::S_IFIFO => {
                h.set_entry_type(::tar::EntryType::Fifo);
                &[]
            }
            _ => *content,
        };
        h.set_size(content.len() as u64);
        h.set_cksum();
        t.append(&h, content).unwrap();
    }
    t.into_inner().unwrap()
}

/// A second name for a file, after some others.
fn with_same(items: &[Item], name: &str, first: &str) -> Vec<u8> {
    let mut t = a_tar(items);
    t.truncate(t.len() - 1024);
    let mut h = ::tar::Header::new_gnu();
    h.set_entry_type(::tar::EntryType::Link);
    h.as_old_mut().name[..name.len()].copy_from_slice(name.as_bytes());
    h.as_old_mut().linkname[..first.len()].copy_from_slice(first.as_bytes());
    h.set_size(0);
    h.set_mode(0o644);
    h.set_cksum();
    t.extend_from_slice(h.as_bytes());
    t.extend([0; 1024]);
    t
}

fn a_zip(items: &[Item]) -> Vec<u8> {
    let mut z = zip::ZipWriter::new(Cursor::new(Vec::new()));
    for (name, content, mode) in items {
        let o = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated).unix_permissions(mode & 0o7777);
        match mode & libc::S_IFMT {
            libc::S_IFLNK => z.add_symlink(*name, std::str::from_utf8(content).unwrap(), o).unwrap(),
            libc::S_IFDIR => z.add_directory(*name, o).unwrap(),
            _ => {
                z.start_file(*name, o).unwrap();
                z.write_all(content).unwrap();
            }
        }
    }
    z.finish().unwrap().into_inner()
}

fn a_seven(items: &[Item], password: Option<&str>) -> Vec<u8> {
    use sevenz_rust2::{ArchiveEntry, ArchiveWriter, EncoderMethod, encoder_options::AesEncoderOptions};
    let mut w = ArchiveWriter::new(Cursor::new(Vec::new())).unwrap();
    if let Some(p) = password {
        w.set_content_methods(vec![AesEncoderOptions::new(p.into()).into(), EncoderMethod::LZMA2.into()]);
    }
    for (name, content, mode) in items {
        let folder = mode & libc::S_IFMT == libc::S_IFDIR;
        let mut e = if folder { ArchiveEntry::new_directory(name) } else { ArchiveEntry::new_file(name) };
        (e.has_windows_attributes, e.windows_attributes) = (true, mode << 16 | 0x8000);
        w.push_archive_entry(e, (!folder).then_some(*content)).unwrap();
    }
    w.finish().unwrap().into_inner()
}

fn pressed(press: Press, bytes: &[u8]) -> Vec<u8> {
    match press {
        Press::None => bytes.to_vec(),
        Press::Gz => {
            let mut e = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
            e.write_all(bytes).unwrap();
            e.finish().unwrap()
        }
        Press::Bz2 => {
            let mut e = bzip2::write::BzEncoder::new(Vec::new(), bzip2::Compression::fast());
            e.write_all(bytes).unwrap();
            e.finish().unwrap()
        }
        Press::Zst => {
            let mut e = zstd::Encoder::new(Vec::new(), 1).unwrap();
            // As the program does.
            e.include_checksum(true).unwrap();
            e.write_all(bytes).unwrap();
            e.finish().unwrap()
        }
        Press::Xz => {
            let mut e = lzma_rust2::XzWriter::new(Vec::new(), lzma_rust2::XzOptions::with_preset(1)).unwrap();
            e.write_all(bytes).unwrap();
            e.finish().unwrap()
        }
    }
}

/// The same things in every kind of archive that holds several.
fn all_kinds(items: &[Item]) -> Vec<(String, Vec<u8>)> {
    let tar = a_tar(items);
    let mut all = vec![("My stuff.zip".into(), a_zip(items)), ("My stuff.7z".into(), a_seven(items, None))];
    for (end, k) in KINDS {
        if let Kind::Tar(press) = k {
            all.push((format!("My stuff{end}"), pressed(press, &tar)));
        }
    }
    all
}

#[test]
fn every_kind_that_the_menu_offers_can_be_unpacked() {
    let last = |end: &str| end.rsplit('.').next().unwrap().to_owned();
    for e in EXTENSIONS {
        assert!(KINDS.iter().any(|k| k.0 == format!(".{e}")), "{e}");
    }
    assert!(KINDS.iter().all(|k| EXTENSIONS.contains(&last(k.0).as_str())));
    let of = |n: &str| kind(n.as_ref()).map(|(k, s)| (k, s.to_str().unwrap().to_owned()));
    assert_eq!(of("a.b.TAR.gz"), Some((Kind::Tar(Press::Gz), "a.b".into())));
    assert_eq!(of("notes.txt.gz"), Some((Kind::One(Press::Gz), "notes.txt".into())));
    assert_eq!((of("a.rar"), of("zip"), of("a.zip.part")), (None, None, None));
}

#[test]
fn a_single_folder_stays_as_it_is() {
    let b = Bench::new("single");
    let items: &[Item] = &[("Album/", b"", FOLDER), ("Album/one.txt", b"1", FILE), ("Album/in/deep/two", b"22", FILE), ("Album/empty/", b"", FOLDER), ("Album/run", b"#!", FILE | 0o111)];
    for (name, bytes) in all_kinds(items) {
        let to = b.unpack(&name, &bytes).unwrap_or_else(|e| panic!("{name}: {e:?}"));
        assert_eq!(tree(&to), ["Album/empty/", "Album/in/deep/two", "Album/one.txt", "Album/run"], "{name}");
        assert_eq!(fs::read(to.join("in/deep/two")).unwrap(), b"22");
        assert!(b.temp.holds(&to));
        let runs = |n: &str| to.join(n).metadata().unwrap().permissions().mode() & 0o100 != 0;
        assert!(runs("run") && !runs("one.txt"), "{name}");
    }
}

#[test]
fn loose_and_mixed_things_get_a_folder_with_the_name_of_the_archive() {
    let b = Bench::new("loose");
    for (name, bytes) in all_kinds(&[("a.txt", b"a", FILE), ("b.txt", b"b", FILE)]) {
        assert_eq!(tree(&b.unpack(&name, &bytes).unwrap()), ["My stuff/a.txt", "My stuff/b.txt"], "{name}");
    }
    for (name, bytes) in all_kinds(&[("Album/a.txt", b"a", FILE), ("read me", b"b", FILE)]) {
        assert_eq!(tree(&b.unpack(&name, &bytes).unwrap()), ["My stuff/Album/a.txt", "My stuff/read me"], "{name}");
    }
    // A single file is loose, too, and two folders are not one.
    for (name, bytes) in all_kinds(&[("My stuff", b"a", FILE)]) {
        assert_eq!(tree(&b.unpack(&name, &bytes).unwrap()), ["My stuff/My stuff"], "{name}");
    }
    for (name, bytes) in all_kinds(&[("./x/", b"", FOLDER), ("./y/", b"", FOLDER)]) {
        assert_eq!(tree(&b.unpack(&name, &bytes).unwrap()), ["My stuff/x/", "My stuff/y/"], "{name}");
    }
    for (end, k) in KINDS {
        if let Kind::One(press) = k {
            let to = b.unpack(&format!("notes.txt{end}"), &pressed(press, b"hello")).unwrap();
            assert_eq!((tree(&to), fs::read(to.join("notes.txt")).unwrap()), (vec!["notes.txt/notes.txt".into()], b"hello".to_vec()), "{end}");
        }
    }
    // Without a name of its own.
    assert!(b.unpack(".zip", &a_zip(&[("a", b"a", FILE)])).unwrap().ends_with("Archive"));
}

#[test]
fn an_archive_in_an_archive_stays_one() {
    let b = Bench::new("nested");
    let inner = a_zip(&[("x", b"x", FILE)]);
    for (name, bytes) in all_kinds(&[("Album/more.zip", &inner, FILE)]) {
        let to = b.unpack(&name, &bytes).unwrap();
        assert_eq!((tree(&to), fs::read(to.join("more.zip")).unwrap()), (vec!["Album/more.zip".into()], inner.clone()), "{name}");
    }
}

#[test]
fn names_that_lead_elsewhere_are_refused() {
    let b = Bench::new("names");
    fs::write(b.dir.join("precious"), "mine").unwrap();
    for bad in ["../precious", "a/../../../../precious", "/tmp/halcyon-was-here", "a/..", "//x", ".."] {
        for (name, bytes) in all_kinds(&[("good", b"good", FILE), (bad, b"bad", FILE)]) {
            assert_eq!(b.refused(&name, &bytes), OUTSIDE, "{bad} in {name}");
        }
    }
    // Windows would take these for a way as well.
    for bad in ["..\\..\\precious", "\\x", "C:\\x", "c:x"] {
        assert_eq!(b.refused("a.zip", &a_zip(&[(bad, b"bad", FILE)])), OUTSIDE, "{bad}");
        assert_eq!(b.refused("a.7z", &a_seven(&[(bad, b"bad", FILE)], None)), OUTSIDE, "{bad}");
    }
    assert_eq!(parts(b"a\0b", false), None);
    assert_eq!(tree(&b.unpack("a.zip", &a_zip(&[("in\\f", b"", FILE)])).unwrap()), ["in/f"]);
    assert_eq!(fs::read(b.dir.join("precious")).unwrap(), b"mine");
    assert!(!Path::new("/tmp/halcyon-was-here").exists());
}

#[test]
fn links_stay_inside_and_nothing_is_written_through_them() {
    let b = Bench::new("links");
    let good: &[Item] = &[("Album/in/", b"", FOLDER), ("Album/in/up", b"../a", LINK), ("Album/in/all", b"..", LINK), ("Album/a", b"a", FILE), ("Album/gone", b"nowhere", LINK)];
    for (name, bytes) in all_kinds(good) {
        assert_eq!(tree(&b.unpack(&name, &bytes).unwrap()), ["Album/a", "Album/gone -> nowhere", "Album/in/all -> ..", "Album/in/up -> ../a"], "{name}");
    }
    let bad: &[&[Item]] = &[
        &[("Album/l", b"/etc/passwd", LINK)],
        // Beside the folder that the user gets.
        &[("Album/l", b"../x", LINK)],
        &[("l", b"..", LINK), ("x", b"x", FILE)],
        &[("Album/l", b"in/../../..", LINK)],
        &[("Album/in/deep/l", b"../..", LINK), ("Album/m", b"in/deep/l/..", LINK)],
        // Through a link that comes first, or after.
        &[("Album/l", b".", LINK), ("Album/l/x", b"x", FILE)],
        &[("l", b"/tmp", LINK), ("l/halcyon-was-here", b"x", FILE)],
        &[("Album/l", b"", LINK)],
    ];
    for items in bad {
        for (name, bytes) in all_kinds(items) {
            // Some can't even say it.
            assert!([OUTSIDE, DAMAGED].contains(&b.refused(&name, &bytes).as_str()), "{items:?} in {name}");
        }
    }
    assert!(b.unpack("a.tar", &a_tar(&[("a/l/x", b"x", FILE), ("a/l", b"/tmp", LINK)])).is_err());
    // The later one of the same name counts.
    let to = b.unpack("a.tar", &a_tar(&[("a/l", b"/etc/passwd", LINK), ("a/l", b"x", FILE), ("a/m", b"1", FILE), ("a/m", b"l", LINK)])).unwrap();
    assert_eq!((tree(&to), fs::read(to.join("l")).unwrap()), (vec!["a/l".into(), "a/m -> l".into()], b"x".to_vec()));
}

#[test]
fn a_second_name_only_goes_to_a_file_of_the_archive() {
    let b = Bench::new("same");
    let first: &[Item] = &[("a/f", b"same", FILE), ("a/l", b"f", LINK)];
    let to = b.unpack("a.tar", &with_same(first, "a/g", "a/f")).unwrap();
    assert_eq!(fs::read(to.join("g")).unwrap(), b"same");
    for bad in ["/etc/passwd", "../../../precious"] {
        assert_eq!(b.refused("a.tar", &with_same(first, "a/g", bad)), OUTSIDE);
    }
    for bad in ["a/none", "a/l", "a"] {
        assert_eq!(b.refused("a.tar", &with_same(first, "a/g", bad)), DAMAGED, "{bad}");
    }
}

#[test]
fn devices_and_pipes_are_refused() {
    let b = Bench::new("devices");
    let pipe: &[Item] = &[("a/f", b"f", FILE), ("a/pipe", b"", libc::S_IFIFO | 0o644)];
    assert_eq!(b.refused("a.tar", &a_tar(pipe)), STRANGE);
    assert_eq!(b.refused("a.7z", &a_seven(&[("a/pipe", b"x", libc::S_IFIFO | 0o644)], None)), STRANGE);
    // Nothing runs as somebody else.
    let to = b.unpack("a.tar", &a_tar(&[("a/su", b"x", libc::S_IFREG | 0o6755)])).unwrap();
    assert_eq!(to.join("su").metadata().unwrap().permissions().mode() & 0o7000, 0);
}

#[test]
fn a_password_is_asked_for_before_anything_is_written() {
    let b = Bench::new("locked");
    let seven = a_seven(&[("a", b"secret", FILE)], Some("open"));
    assert_eq!(b.refused("a.7z", &seven), LOCKED);
    // The bit that says it, in both places of a zip that is otherwise as it was.
    let mut z = a_zip(&[("first", b"1", FILE), ("second", b"2", FILE)]);
    let last = |z: &[u8], mark: &[u8]| z.windows(4).rposition(|w| w == mark).unwrap();
    let (local, central) = (last(&z, b"PK\x03\x04"), last(&z, b"PK\x01\x02"));
    z[local + 6] |= 1;
    z[central + 8] |= 1;
    assert_eq!(b.refused("a.zip", &z), LOCKED);
}

#[test]
fn what_is_damaged_or_empty_or_something_else_fails_cleanly() {
    let b = Bench::new("damaged");
    let big: Vec<u8> = (0..40_000u32).flat_map(|n| n.wrapping_mul(2_654_435_761).to_le_bytes()).collect();
    for (name, bytes) in all_kinds(&[("a/one", &big, FILE), ("a/two", &big, FILE)]) {
        assert_eq!(b.refused(&name, &bytes[..bytes.len() / 2]), DAMAGED, "{name}");
        assert_eq!(b.refused(&name, b"this is a letter, and no archive at all"), DAMAGED, "{name}");
        if !name.ends_with(".tar") {
            let mut other = bytes.clone();
            let at = other.len() / 2;
            other[at..at + 64].iter_mut().for_each(|b| *b ^= 0x5a);
            assert_eq!(b.refused(&name, &other), DAMAGED, "{name}");
        }
    }
    for (name, bytes) in all_kinds(&[]) {
        assert!([EMPTY, DAMAGED].contains(&b.refused(&name, &bytes).as_str()), "{name}");
    }
    assert_eq!(b.refused("a.zip", &a_zip(&[("a", b"", FILE), ("a/b", b"", FILE)])), "Its names can't be used here");
    let deep = "d/".repeat(DEPTH + 1);
    assert_eq!(b.refused("a.zip", &a_zip(&[(&deep, b"", FOLDER)])), DEEP);
}

#[test]
fn it_ends_before_the_disk_is_full_and_before_a_bomb_is_out() {
    let b = Bench::new("full");
    for (name, bytes) in all_kinds(&[("a", b"a", FILE)]) {
        let r = b.unpack_with(&name, &bytes, u64::MAX, &Stop::default(), &mut |_| {});
        assert_eq!(r, Err(Trouble::say(FULL)), "{name}");
    }
    let root = b.dir.join("bomb");
    let (stop, mut report) = (Stop::default(), |_: Step| {});
    let mut out = Out::new(root, 1000, 0, &stop, &mut report).unwrap();
    // It doesn't matter whether the archive says it or it just comes.
    assert_eq!(out.expect(PLENTY * 2, 1, 1), Err(Trouble::say(LARGE)));
    assert_eq!(out.expect(1, 1, FILES + 1), Err(Trouble::say(MANY)));
    out.bytes = PLENTY * 2;
    assert_eq!(out.check(), Err(Trouble::say(LARGE)));
    out.packed = PLENTY;
    assert_eq!(out.check(), Ok(()));
    out.entries = FILES + 1;
    assert_eq!(out.check(), Err(Trouble::say(MANY)));
    // A name without an end.
    let mut h = ::tar::Header::new_gnu();
    h.set_entry_type(::tar::EntryType::GNULongName);
    h.set_size(HEAD * 4);
    h.set_cksum();
    let long = [h.as_bytes().to_vec(), vec![b'a'; HEAD as usize * 4]].concat();
    assert_eq!(b.refused("a.tar", &long), DAMAGED);
}

#[test]
fn it_can_be_cancelled_and_says_how_far_it_is() {
    let b = Bench::new("cancel");
    let big = vec![7; 300 << 10];
    let names: Vec<String> = (0..12).map(|n| format!("a/{n}")).collect();
    let items: Vec<Item> = names.iter().map(|n| (n.as_str(), big.as_slice(), FILE)).collect();
    for (name, bytes) in all_kinds(&items).into_iter().filter(|(n, _)| ["zip", "7z", "tar", "tar.zst"].iter().any(|e| n.ends_with(&format!("stuff.{e}")))) {
        let (stop, mut calls) = (Stop::default(), 0);
        let r = b.unpack_with(&name, &bytes, 0, &stop, &mut |_| {
            calls += 1;
            stop.now();
        });
        assert_eq!((r, calls), (Err(Trouble::Stopped), 1), "{name}");
        let mut seen = Vec::new();
        let to = b.unpack_with(&name, &bytes, 0, &Stop::default(), &mut |s| seen.push(s)).unwrap();
        assert_eq!(tree(&to).len(), 12);
        assert!(!seen.is_empty() && seen.windows(2).all(|w| w[0].files <= w[1].files && w[0].part <= w[1].part), "{name}: {seen:?}");
        let counted = name.ends_with(".zip") || name.ends_with(".7z");
        assert!(seen.iter().all(|s| s.of == counted.then_some(12)), "{name}");
    }
}

#[test]
fn several_in_a_row_are_one_and_the_end_of_a_tape_is_no_damage() {
    let b = Bench::new("row");
    let two = [pressed(Press::Gz, b"one "), pressed(Press::Gz, b"two")].concat();
    assert_eq!(fs::read(b.unpack("a.gz", &two).unwrap().join("a")).unwrap(), b"one two");
    let filled = [pressed(Press::Gz, &a_tar(&[("a/f", b"f", FILE)])), vec![0; 5000]].concat();
    assert_eq!(tree(&b.unpack("a.tgz", &filled).unwrap()), ["a/f"]);
}
