use std::path::Path;
use std::process::Command;

use glam::Quat;

use super::super::menu;
use super::super::tests::Rig;
use super::super::{Kind, MAX_OBJECTS, Part, browser};
use super::*;

impl Files {
    /// A strip as it looks at some time.
    pub(in super::super) fn unpacking_shown(&mut self, name: &str, step: Option<Step>, trouble: Option<&str>, fold: u8) -> u32 {
        let done = (fold > 0).then(|| (PathBuf::from("/x"), 0.0));
        let u = Unpacking { name: name.into(), step, trouble: trouble.map(Into::into), done, fold };
        self.bring(Stuff::Unpacking(Box::new(u)), Vec3::new(0.0, 1.2, -1.0), None)
    }

    fn strip_of(&self, id: u32) -> Option<&Unpacking> {
        match &self.objects.get(&id)?.stuff {
            Stuff::Unpacking(u) => Some(u),
            _ => None,
        }
    }
}

/// `album.tar` in a folder of its own, with a folder "Album" of so many files.
fn archive(r: &Rig, files: usize, bytes: usize) -> (PathBuf, PathBuf) {
    let dir = r.files.cache.join("user");
    std::fs::create_dir_all(dir.join("Album")).unwrap();
    (0..files).for_each(|n| std::fs::write(dir.join("Album").join(format!("{n}.txt")), vec![b'a'; bytes]).unwrap());
    let all = dir.join("album.tar");
    assert!(Command::new("tar").arg("-C").arg(&dir).arg("-cf").arg(&all).arg("Album").status().unwrap().success());
    std::fs::remove_dir_all(dir.join("Album")).unwrap();
    (dir, all)
}

fn object(r: &mut Rig, path: &Path) -> u32 {
    r.files.add(vec![path.into()], Vec3::new(0.0, 1.2, -0.8), Some(Vec3::new(0.0, 1.6, 0.0)), State::Resting, r.now, None)
}

fn offers(r: &Rig, id: u32) -> bool {
    r.files.menu_items(id).iter().any(|i| i.id == menu::EXTRACT)
}

/// Entries among the temporary files.
fn left(r: &Rig) -> usize {
    std::fs::read_dir(r.files.cache.join("temporary/halcyon")).map_or(0, Iterator::count)
}

#[test]
fn an_archive_becomes_a_temporary_folder_that_goes_into_the_file_manager() {
    let mut r = Rig::new();
    let (dir, path) = archive(&r, 3, 10);
    let before = std::fs::read(&path).unwrap();
    let id = object(&mut r, &path);
    r.run(&[], 2);
    assert!(offers(&r, id));
    r.files.carry_out(1, id, menu::EXTRACT);
    let new = r.files.next - 1;
    assert_eq!(r.files.strip_of(new).map(Unpacking::line), Some("Opening".into()));
    let strip = r.body(new).half;
    assert!(r.body(new).ports().is_empty() && strip.x > 3.0 * strip.y, "nothing to drag yet");
    r.until(|f| f.objects[&new].about.kind == Kind::Folder && matches!(f.objects[&new].stuff, Stuff::Files));
    r.run(&[], 60);
    let o = &r.files.objects[&new];
    assert!(o.is_folder() && o.body.contents && o.about.name == "Album" && r.files.temp.holds(&o.files[0]));
    assert_eq!(std::fs::read_dir(&o.files[0]).unwrap().count(), 3);
    assert_eq!(std::fs::read(&path).unwrap(), before);
    assert!(r.files.objects.contains_key(&id) && r.files.unpacks.stops.is_empty());

    // As when it is let go over the page.
    assert!(r.files.may_move(new, &dir));
    r.files.put_files(new, dir.clone(), true, true);
    r.until(|f| !f.objects.contains_key(&new));
    assert_eq!(std::fs::read_dir(dir.join("Album")).unwrap().count(), 3);
    assert!(!r.files.temp.holds(&dir.join("Album")));
}

#[test]
fn the_file_manager_has_it_too_and_only_for_what_can_be_unpacked() {
    let mut r = Rig::new();
    let dir = r.files.cache.join("user");
    std::fs::create_dir_all(dir.join("folder.zip")).unwrap();
    let names = [("a.zip", true), ("a.tar.gz", true), ("a.TGZ", true), ("a.tar.zst", true), ("a.tbz2", true), ("a.7z", true), ("a.txt.xz", true), ("a.rar", false), ("a.iso", false), ("a.deb", false), ("a.txt", false), ("folder.zip", false)];
    for (name, can) in names {
        let path = dir.join(name);
        if !path.exists() {
            std::fs::write(&path, "x").unwrap();
        }
        let id = object(&mut r, &path);
        r.until(|f| f.objects[&id].asked_kind.is_some());
        assert_eq!(offers(&r, id), can, "{name}");
        r.files.objects.clear();
    }
    // Several at once have no name for the folder.
    let id = r.files.add(vec![dir.join("a.zip"), dir.join("a.7z")], Vec3::ZERO, None, State::Resting, r.now, None);
    assert!(!offers(&r, id));

    // The menu there goes, and the strip stays.
    let (_, path) = archive(&r, 1, 1);
    r.files.open_proxy(1, path, Kind::Archive, Vec3::new(0.0, 1.2, -1.0), browser::PAGE, Some(Quat::IDENTITY));
    let menu = r.files.next - 1;
    let (at, item) = r.files.menu.as_ref().map(|(id, m)| (*id, m.items.iter().position(|i| i.id == menu::EXTRACT).unwrap())).unwrap();
    assert_eq!(at, menu);
    r.files.on_part[1] = Some((menu, Part::Item(item)));
    r.files.press(1);
    let new = r.files.next - 1;
    r.until(|f| !f.objects.contains_key(&menu) && f.objects[&new].is_folder());
}

#[test]
fn the_cross_ends_it_and_nothing_is_left() {
    let mut r = Rig::new();
    let (_, path) = archive(&r, 300, 1 << 20);
    let id = object(&mut r, &path);
    r.files.carry_out(1, id, menu::EXTRACT);
    let new = r.files.next - 1;
    r.until(|f| f.strip_of(new).unwrap().step.is_some_and(|s| s.files > 0));
    // It has no other menu, and doesn't fly away.
    r.files.open_menu(1, new);
    assert!(r.files.menu.is_none());
    r.files.on_part[1] = Some((new, Part::Dots));
    r.files.press(1);
    r.run(&[], 90);
    assert!(!r.files.objects.contains_key(&new) && r.files.objects.contains_key(&id) && r.files.unpacks.stops.is_empty());
    r.until(|f| std::fs::read_dir(f.cache.join("temporary/halcyon")).map_or(0, Iterator::count) == 0);
    assert!(path.exists());
}

#[test]
fn a_result_that_nobody_waits_for_is_deleted() {
    let mut r = Rig::new();
    let made = r.files.temp.folder().unwrap().join("out/Album");
    std::fs::create_dir_all(&made).unwrap();
    r.files.unpacks.tx.send((77, News::End(Ok(made)))).unwrap();
    r.run(&[], 1);
    r.until(|f| std::fs::read_dir(f.cache.join("temporary/halcyon")).unwrap().count() == 0);
}

#[test]
fn what_went_wrong_stays_until_it_is_dismissed() {
    let mut r = Rig::new();
    let path = r.files.cache.join("broken.zip");
    std::fs::create_dir_all(&r.files.cache).unwrap();
    std::fs::write(&path, "no archive").unwrap();
    let id = object(&mut r, &path);
    r.files.carry_out(1, id, menu::EXTRACT);
    let new = r.files.next - 1;
    r.until(|f| f.strip_of(new).unwrap().trouble.is_some());
    r.run(&[], 900);
    let u = r.files.strip_of(new).unwrap();
    assert_eq!((u.line(), u.strip().trouble, left(&r)), ("This archive is damaged".into(), Some(false), 0));
    r.files.on_part[1] = Some((new, Part::Dots));
    r.files.press(1);
    r.run(&[], 90);
    assert!(!r.files.objects.contains_key(&new));
    let locked = r.files.unpacking_shown("a.zip", None, Some(LOCKED), 0);
    assert_eq!(r.files.strip_of(locked).unwrap().strip().trouble, Some(true));
}

#[test]
fn it_is_not_pushed_out_by_others() {
    let mut r = Rig::new();
    let strip = r.files.unpacking_shown("a.zip", None, None, 0);
    for n in 0..MAX_OBJECTS + 3 {
        object(&mut r, Path::new(&format!("/nowhere/{n}")));
    }
    r.run(&[], 60);
    assert!(r.files.objects.contains_key(&strip));
}
