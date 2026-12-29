use std::os::unix::fs::FileExt;
use std::path::Path;

use super::*;
use crate::files::tests::{Rig, front, place};
use crate::files::object::Node;
use crate::files::{Stuff, wire};

const HERE: Vec3 = Vec3::new(0.0, 1.4, -0.8);

fn viewer(name: &str) -> (Rig, u32, PathBuf) {
    let mut r = Rig::new();
    r.files.add_maker(Box::new(Reader::new()));
    let id = r.taken(HEX, HERE);
    (r, id, place(name))
}

fn with(name: &str, bytes: &[u8]) -> (Rig, u32, PathBuf) {
    let (mut r, id, dir) = viewer(name);
    let path = dir.join("some.bin");
    std::fs::write(&path, bytes).unwrap();
    give(&mut r, id, &path);
    (r, id, path)
}

fn give(r: &mut Rig, id: u32, path: &Path) {
    r.files.set_input(id, 0, Value::Files(vec![path.into()]), None);
    r.until(|f| f.hex_ready(id));
}

/// Laser 0 on a place, for some frames.
fn aim(r: &mut Rig, at: Vec3, frames: usize) {
    for _ in 0..frames {
        r.files.point(0, front(at), 9.0);
        r.run(&[], 1);
    }
    r.files.point(0, front(at), 9.0);
}

fn state(r: &Rig, id: u32) -> Hex {
    r.files.seen_hex(id).unwrap().clone()
}

/// The first byte in view, as it is on the disk and as it is shown.
fn first(r: &Rig, id: u32) -> (u64, Option<u8>) {
    let h = state(r, id);
    (h.shown, h.piece.get(h.shown))
}

#[test]
fn it_takes_any_file_by_wire_and_nothing_else() {
    let (mut r, id, dir) = viewer("hex-wire");
    let path = dir.join("notes.xyz");
    std::fs::write(&path, "hello").unwrap();
    let before = r.body(id).half;
    r.files.press_button(0, id, 0);
    assert!(r.files.take_feel().contains(&Feel::Refuse(0)), "it has nothing to show");
    let folder = r.real(vec![dir.clone()], HERE + Vec3::X);
    assert!(matches!(r.files.fits(folder, Node::Copy, id, Some(Node::Input(0))), wire::Fit::No(_)));
    let file = r.real(vec![path.clone()], HERE - Vec3::X);
    let at = r.at_node(id, Node::Input(0));
    r.pull(file, Node::Copy, at, true);
    r.until(|f| f.hex_ready(id));
    let h = state(&r, id);
    assert_eq!((h.name.as_str(), h.size, h.last_row(), &*h.map), ("notes.xyz", 5, 0, &[Kind::Text; 5][..]));
    assert!(r.body(id).half.y > before.y && r.files.objects.contains_key(&file));
    // Without a file it is as before.
    r.files.set_input(id, 0, Value::None, None);
    r.until(|f| f.seen_hex(id).is_none());
    assert_eq!(r.body(id).half, before);
}

#[test]
fn what_cant_be_read_is_told_and_what_was_there_stays() {
    let (mut r, id, path) = with("hex-gone", b"first");
    let other = path.with_file_name("other.bin");
    r.files.set_input(id, 0, Value::Files(vec![other]), None);
    r.until(|f| f.objects[&id].note.is_some());
    assert_eq!(r.files.objects[&id].note.as_ref().unwrap().text, "The file is gone");
    let Stuff::Gizmo(g) = &r.files.objects[&id].stuff else { panic!() };
    assert_eq!((g.inputs[0].value.clone(), state(&r, id).name.as_str()), (Value::Files(vec![path.clone()]), "some.bin"));
    std::fs::write(&path, b"").unwrap();
    r.files.set_input(id, 0, Value::Files(vec![path]), None);
    r.until(|f| f.seen_hex(id).is_some_and(|h| h.size == 0));
    r.files.press_button(0, id, 0);
    assert!(state(&r, id).wide && r.files.hex_face(id).unwrap().byte_at(Vec2::new(110.0, 60.0)).is_none());
}

#[test]
fn it_goes_through_a_file_larger_than_any_memory() {
    let (mut r, id, dir) = viewer("hex-huge");
    let path = dir.join("huge.img");
    let size: u64 = 6 << 40;
    let file = File::create(&path).unwrap();
    file.set_len(size).unwrap();
    file.write_all_at(b"middle", size / 2).unwrap();
    file.write_all_at(b"the end!", size - 8).unwrap();
    give(&mut r, id, &path);
    // To the end by the bar.
    let end = r.files.aim_button(0, 100).unwrap();
    aim(&mut r, end, 2);
    assert!(r.files.press(0));
    aim(&mut r, end, 1);
    r.files.release_bar(0);
    r.until(|f| f.hex_ready(id));
    let h = state(&r, id);
    assert_eq!((h.top + 72, h.piece.get(size - 8), h.piece.get(size - 1)), (size, Some(b't'), Some(b'!')));
    r.files.go_hex(id, size / 2);
    assert_eq!(state(&r, id).shown, size - 72, "the old rows stay until the new ones are there");
    r.until(|f| f.hex_ready(id));
    assert_eq!(first(&r, id), (size / 2, Some(b'm')));
}

#[test]
fn the_bar_goes_finer_the_further_the_hand_is_from_it() {
    let (mut r, id, _) = with("hex-scrub", &vec![7; 8 << 20]);
    let row = |r: &Rig| state(r, id).top / 8;
    let start = r.files.aim_button(0, 50).unwrap();
    aim(&mut r, start, 1);
    assert!(r.files.press(0));
    let half = row(&r);
    assert!(half.abs_diff(state(&r, id).last_row() / 2) < 9000, "{half}");
    // A step to the right at each distance.
    let mut steps = Vec::new();
    for (pace, away) in [0.0, 0.035, 0.08, 0.14].into_iter().enumerate() {
        let from = start - Vec3::Y * away;
        aim(&mut r, from, 1);
        let before = row(&r);
        aim(&mut r, from + Vec3::X * 0.017, 1);
        assert_eq!(r.files.scrub_pace(id), Some(pace as u8));
        steps.push(row(&r) - before);
        aim(&mut r, from, 1);
    }
    assert!(steps.windows(2).all(|s| s[0] > s[1] * 5) && (2..=6).contains(&steps[3]), "{steps:?}");
    // Let go it stays, and on the mark a press doesn't move it.
    r.files.release_bar(0);
    let there = row(&r);
    aim(&mut r, start, 3);
    assert_eq!((row(&r), r.files.scrub_pace(id)), (there, None));
    let mark = r.files.hex_face(id).unwrap().mark();
    let on = r.files.aim_button(0, 0).map(|_| start + Vec3::X * ((mark - layout::bar_length(false) * 0.5) / 10.0 * crate::files::object::EM));
    aim(&mut r, on.unwrap(), 1);
    assert!(r.files.press(0));
    assert_eq!(row(&r), there);
    // Out of sight nothing stays in a hand.
    r.files.let_go(r.now);
    assert_eq!(r.files.scrub_pace(id), None);
}

#[test]
fn the_stick_scrolls_by_rows_and_then_faster() {
    let (mut r, id, _) = with("hex-stick", &vec![7; 400_000]);
    let at = r.files.aim_byte(0, 12).unwrap();
    aim(&mut r, at, 2);
    r.files.take_feel();
    let push = |r: &mut Rig, y: f32, frames: usize| {
        for _ in 0..frames {
            aim(r, at, 0);
            r.run(&[], 0);
            r.files.point(0, front(at), 9.0);
            r.files.before.1[0] = Some(id);
            assert!(r.files.stick(0, (0.0, y)));
            r.run(&[], 1);
        }
    };
    push(&mut r, -1.0, 1);
    assert_eq!(state(&r, id).top, 8);
    push(&mut r, 0.0, 1);
    push(&mut r, 1.0, 1);
    assert_eq!(state(&r, id).top, 0);
    push(&mut r, 0.0, 1);
    push(&mut r, -1.0, 90);
    let one = state(&r, id).top / 8;
    push(&mut r, -1.0, 90);
    let two = state(&r, id).top / 8 - one;
    assert!((8..30).contains(&one) && two > one * 2, "{one} {two}");
}

#[test]
fn the_byte_under_the_laser_is_known_in_both_sizes() {
    let mut text = "0123456789é光".as_bytes().to_vec();
    text.resize(4000, 0);
    let (mut r, id, _) = with("hex-spot", &text);
    let at = r.files.aim_byte(0, 13).unwrap();
    aim(&mut r, at, 2);
    let h = state(&r, id);
    assert_eq!((h.spot, h.piece.letter(13).start, h.piece.letter(13).shown), (Some(13), 12, Some('光')));
    // The button makes it wide, and the place stays.
    r.files.go_hex(id, 8);
    let button = r.files.aim_button(0, 0).unwrap();
    aim(&mut r, button, 1);
    assert!(r.files.press(0));
    r.run(&[], 2);
    let h = state(&r, id);
    assert_eq!((h.wide, h.top, h.shown, h.spot), (true, 0, 0, Some(13)));
    let face = r.files.hex_face(id).unwrap();
    for k in 0..256 {
        assert_eq!(face.byte_at(face.byte_center_px(k).unwrap()), Some(k as u64), "{k}");
    }
    // Held, the trigger does the same.
    r.files.objects.get_mut(&id).unwrap().body.grip(1, (HERE, glam::Quat::IDENTITY));
    r.files.press_held(1);
    assert!(!state(&r, id).wide);
}

#[test]
fn a_file_that_changes_is_shown_as_it_is_now() {
    let (mut r, id, path) = with("hex-changes", &vec![1; 300_000]);
    r.files.go_hex(id, 200_000);
    r.until(|f| f.hex_ready(id));
    assert_eq!(first(&r, id), (200_000, Some(1)));
    std::fs::write(&path, vec![2; 100_000]).unwrap();
    // Too far from what is there: it is read again.
    r.files.go_hex(id, 0);
    r.until(|f| f.seen_hex(id).is_some_and(|h| h.size == 100_000));
    r.until(|f| f.hex_ready(id));
    assert_eq!(first(&r, id), (0, Some(2)));
    r.files.go_hex(id, u64::MAX);
    r.until(|f| f.hex_ready(id));
    assert_eq!(state(&r, id).top + 72, 100_000);
}

#[test]
fn both_sizes_are_valid_panels_with_all_inside() {
    let (mut r, id, path) = viewer("hex-panels");
    let path = path.join("mixed.bin");
    crate::files::pictures::mixture(&path, 9);
    give(&mut r, id, &path);
    let hash = halcyon_ui::Fonts::embedded().table_info().hash;
    let mut look = crate::files::look::Look::new();
    for at in [0, 8000, 9000, 20_000, u64::MAX] {
        for _ in 0..2 {
            r.files.go_hex(id, at);
            r.until(|f| f.hex_ready(id));
            let o = &r.files.objects[&id];
            let mut view = o.view(false, [crate::files::look::Glow::Idle; 2], crate::files::look::Dots::Idle, None);
            view.face = o.face(r.now, &|_| crate::files::look::Glow::Idle, None);
            for list in look.sheets(&view) {
                crate::panels::module_panels::validate(&list, hash).unwrap();
            }
            r.files.press_button(0, id, 0);
            r.run(&[], 2);
        }
    }
}

#[test]
fn paces_are_the_same_for_short_files() {
    assert_eq!(pace(500.0, 0.1), (0, 0.1));
    assert_eq!(pace(0.0, 9.0), (0, 9.0));
    let (k, rows) = pace(500.0, 1e9);
    assert!(k == 3 && (rows - FINEST).abs() < 1e-6);
}

#[test]
#[ignore = "only measures"]
fn cost_of_scrolling() {
    let (mut r, id, dir) = viewer("hex-cost");
    let path = dir.join("mixed.bin");
    crate::files::pictures::mixture(&path, 60);
    give(&mut r, id, &path);
    r.files.press_button(0, id, 0);
    let mut look = crate::files::look::Look::new();
    let mut times: Vec<_> = (0..300).map(|k| {
        r.files.go_hex(id, 9000 + k * 16);
        r.run(&[], 1);
        let o = &r.files.objects[&id];
        let mut view = o.view(false, [crate::files::look::Glow::Idle; 2], crate::files::look::Dots::Idle, None);
        view.face = o.face(r.now, &|_| crate::files::look::Glow::Idle, None);
        let start = Instant::now();
        std::hint::black_box(look.sheets(&view));
        start.elapsed()
    }).collect();
    times.sort();
    println!("a row further, wide: median {:?}, slowest {:?}", times[150], times[299]);
}
