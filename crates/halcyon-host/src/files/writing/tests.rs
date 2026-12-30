use super::super::tests::{HAND, Rig};
use super::*;
use halcyon_proto::display::Primitive;

/// A text in the room, with something in it.
fn small(text: &str) -> (Rig, u32) {
    let mut r = Rig::new();
    r.run(&[], 1);
    let id = r.taken(gizmos::TEXT, Vec3::new(0.0, 1.2, -1.0));
    r.files.edit(id, |s| s.paste(text));
    (r, id)
}

fn sheet(r: &Rig, id: u32) -> &Sheet {
    r.files.objects[&id].open_sheet().unwrap()
}

/// The laser of the left hand goes to a point on it, px.
fn aim(r: &mut Rig, id: u32, px: Vec2) {
    let on = face::plan(sheet(r, id).large()).m(px);
    let to = r.body(id).place(on.extend(0.0), r.files.eye);
    r.point(to);
}

/// The same, to the left edge of a cell in view.
fn aim_cell(r: &mut Rig, id: u32, row: usize, column: usize) {
    let p = face::plan(sheet(r, id).large());
    aim(r, id, (p.corner(row, column) + p.corner(row + 1, column)) * 0.5);
}

/// The laser stays there for so many frames.
fn rest(r: &mut Rig, id: u32, row: usize, column: usize, frames: usize) {
    for _ in 0..frames {
        aim_cell(r, id, row, column);
        r.run(&[], 1);
    }
}

fn down(r: &mut Rig) {
    assert!(r.files.press(0));
}

fn click(r: &mut Rig, id: u32, row: usize, column: usize) {
    aim_cell(r, id, row, column);
    down(r);
    r.files.release_bar(0);
    r.run(&[], 1);
}

fn press_on(r: &mut Rig, id: u32, on: On) {
    let at = r.files.live_face(id).unwrap().center(on).unwrap_or_else(|| panic!("no {on:?}"));
    aim(r, id, at);
    assert_eq!(r.files.on_part[0], Some((id, Part::Sheet(on))));
    down(r);
    r.files.release_bar(0);
    r.run(&[], 1);
}

const WORDS: &str = "one two three\nfour five six\nseven eight nine\n";

#[test]
fn a_click_puts_the_cursor_and_a_drag_selects_on_both_sizes() {
    for large in [false, true] {
        let (mut r, id) = small(WORDS);
        if large {
            r.files.toggle_text(0, id);
        }
        r.files.writing = None;
        click(&mut r, id, 1, 5);
        assert_eq!(sheet(&r, id).editor().cursor(), Pos { line: 1, at: 5 });
        assert_eq!(r.files.writing, Some(id), "it takes the keyboard");
        r.files.typed(&Typed::Text("x".into()));
        assert_eq!(sheet(&r, id).editor().line(1), "four xfive six");
        r.run(&[], 60);

        // The press may be a little off when the drag begins: it still selects from there.
        aim_cell(&mut r, id, 0, 4);
        down(&mut r);
        rest(&mut r, id, 2, 5, 40);
        r.files.release_bar(0);
        assert_eq!(sheet(&r, id).editor().selected(), "two three\nfour xfive six\nseven", "large: {large}");
        // Back over the start.
        r.run(&[], 60);
        aim_cell(&mut r, id, 1, 4);
        down(&mut r);
        // Only one row, which is little on the small one, but it is meant.
        rest(&mut r, id, 1, 4, 18);
        rest(&mut r, id, 0, 4, 40);
        r.files.release_bar(0);
        assert_eq!(sheet(&r, id).editor().selected(), "two three\nfour", "large: {large}");
        assert!(r.body(id).holder().is_none());
    }
}

#[test]
fn a_shaking_hand_neither_drags_nor_flickers() {
    let (mut r, id) = small(WORDS);
    r.files.toggle_text(0, id);
    let p = face::plan(true);
    let middle = (p.corner(0, 6) + p.corner(1, 6)) * 0.5;
    aim(&mut r, id, middle);
    down(&mut r);
    for k in 0..20 {
        aim(&mut r, id, middle + Vec2::new(if k % 2 == 0 { 6.0 } else { -6.0 }, 4.0));
        r.run(&[], 1);
    }
    assert!(sheet(&r, id).editor().selection().is_none(), "that is a click");
    // Between two rows and two letters.
    let edge = p.corner(2, 8);
    let mut ends = Vec::new();
    for k in 0..90 {
        let shake = if k % 2 == 0 { 2.5 } else { -2.5 };
        aim(&mut r, id, edge + Vec2::splat(shake));
        r.run(&[], 1);
        ends.push(sheet(&r, id).editor().cursor());
    }
    assert!(sheet(&r, id).editor().selection().is_some());
    let changes = ends[45..].windows(2).filter(|w| w[0] != w[1]).count();
    assert!(changes <= 1, "{changes}");
}

#[test]
fn letting_go_of_the_trigger_does_not_move_the_end() {
    let (mut r, id) = small(WORDS);
    r.files.toggle_text(0, id);
    aim_cell(&mut r, id, 0, 0);
    down(&mut r);
    rest(&mut r, id, 0, 7, 60);
    // A twitch in the last three frames.
    let p = face::plan(true);
    for k in 1..=3 {
        aim(&mut r, id, (p.corner(0, 7) + p.corner(1, 7)) * 0.5 + Vec2::new(4.0, 2.0) * k as f32);
        r.run(&[], 1);
    }
    r.files.release_bar(0);
    assert_eq!(sheet(&r, id).editor().selected(), "one two");
}

#[test]
fn a_drag_past_the_edge_scrolls() {
    let (mut r, id) = small(&"line\n".repeat(80));
    r.files.toggle_text(0, id);
    r.files.objects.get_mut(&id).unwrap().sheet_mut().unwrap().scroll_to(0);
    aim_cell(&mut r, id, 3, 0);
    down(&mut r);
    for _ in 0..90 {
        aim(&mut r, id, Vec2::new(60.0, 500.0));
        r.run(&[], 1);
    }
    let s = sheet(&r, id);
    assert!((8..14).contains(&s.top()), "{}", s.top());
    assert_eq!(s.cell_of(s.editor().cursor()).0, s.top() + s.view() - 1);
    let top = s.top();
    r.files.release_bar(0);
    r.run(&[], 30);
    assert_eq!(sheet(&r, id).top(), top);
}

#[test]
fn a_long_press_opens_the_menu() {
    for large in [false, true] {
        let (mut r, id) = small("one two three\n\n\n\n\n");
        if large {
            r.files.toggle_text(0, id);
        }
        // Two clicks: the word.
        click(&mut r, id, 0, 5);
        click(&mut r, id, 0, 5);
        assert_eq!(sheet(&r, id).editor().selected(), "two");
        r.run(&[], 60);
        // On it for a while: it stays selected.
        aim_cell(&mut r, id, 0, 5);
        down(&mut r);
        rest(&mut r, id, 0, 5, 60);
        r.files.release_bar(0);
        assert_eq!(sheet(&r, id).editor().selected(), "two");
        press_on(&mut r, id, On::Cut);
        assert_eq!(r.files.take_copy(), Some((id, "two".into())));
        assert_eq!(sheet(&r, id).editor().line(0), "one  three");
        assert!(r.files.pen.clip.is_none());

        // Beside a selection: only to paste.
        r.run(&[], 60);
        aim_cell(&mut r, id, 0, 0);
        down(&mut r);
        rest(&mut r, id, 0, 0, 60);
        r.files.release_bar(0);
        assert_eq!(r.files.live_face(id).unwrap().clip.unwrap().can, [false, false, true]);
        press_on(&mut r, id, On::Paste);
        assert_eq!(r.files.take_ask(), Some(id));
        r.files.pasted(id, Ok("zero\n".into()));
        assert_eq!((sheet(&r, id).editor().line(0), sheet(&r, id).editor().line(1)), ("zero", "one  three"));

        // Elsewhere: closed, and nothing else.
        r.run(&[], 60);
        aim_cell(&mut r, id, 1, 3);
        down(&mut r);
        rest(&mut r, id, 1, 3, 60);
        r.files.release_bar(0);
        let was = sheet(&r, id).editor().cursor();
        assert!(r.files.pen.clip.is_some());
        aim_cell(&mut r, id, 0, 0);
        if r.files.on_part[0] == Some((id, Part::Sheet(On::Paper))) {
            down(&mut r);
            assert!(r.files.pen.clip.is_none() && sheet(&r, id).editor().cursor() == was);
        }
    }
}

#[test]
fn a_long_press_can_still_become_a_drag() {
    let (mut r, id) = small(WORDS);
    aim_cell(&mut r, id, 0, 0);
    down(&mut r);
    rest(&mut r, id, 0, 0, 60);
    assert!(r.files.pen.clip.is_some());
    rest(&mut r, id, 0, 7, 40);
    r.files.release_bar(0);
    assert!(r.files.pen.clip.is_none());
    assert_eq!(sheet(&r, id).editor().selected(), "one two");
}

#[test]
fn the_clipboard_with_and_without_the_desktop() {
    let (mut r, id) = small("tea");
    let paste = |r: &mut Rig, found: Result<&str, &str>| {
        r.files.typed(&Typed::Do(Shortcut::Paste));
        assert_eq!(r.files.take_ask(), Some(id));
        r.files.pasted(id, found.map(String::from).map_err(String::from));
        r.files.objects[&id].sheet().unwrap().text()
    };
    let copy = |r: &mut Rig| {
        r.files.typed(&Typed::Edit(Key::SelectAll));
        r.files.typed(&Typed::Do(Shortcut::Copy));
        r.files.typed(&Typed::Edit(Key::Go(Go::Bottom, false)));
    };
    copy(&mut r);
    assert_eq!(r.files.take_copy(), Some((id, "tea".into())));
    r.files.copied(id, true);
    assert_eq!(r.note(id), None);
    assert_eq!(paste(&mut r, Ok("pot")), "teapot", "the desktop's is newer");
    assert_eq!(paste(&mut r, Err("no such method")), "teapottea");
    assert!(r.note(id).unwrap().contains("Log out"));
    assert_eq!(paste(&mut r, Ok("")), "teapottea");
    assert!(r.note(id).unwrap().contains("Nothing"));

    // Too long for the desktop: ours counts until something else is copied there.
    r.files.typed(&Typed::Edit(Key::SelectAll));
    r.files.typed(&Typed::Text("y".repeat(DESKTOP_MOST + 1)));
    copy(&mut r);
    assert_eq!((r.files.take_copy(), r.files.take_ask()), (None, Some(LOOK)));
    r.files.pasted(LOOK, Ok("old".into()));
    assert_eq!(paste(&mut r, Ok("old")).len(), 2 * (DESKTOP_MOST + 1));
    assert!(paste(&mut r, Ok("new")).ends_with("ynew"));
    // Not into a sheet that is gone, and not a second time.
    r.files.pasted(id, Ok("again".into()));
    assert!(!sheet(&r, id).text().contains("again"));
}

#[test]
fn keys_and_words_go_to_the_cursor_of_the_open_one() {
    let (mut r, id) = small("one\ntwo");
    r.files.typed(&Typed::Edit(Key::Go(Go::Up, false)));
    r.files.typed(&Typed::Edit(Key::Go(Go::Home, true)));
    aim_cell(&mut r, id, 4, 2);
    let (object, editor) = r.files.aimed_text(0).unwrap();
    assert!(object == id && r.files.said_to_sheet(id, editor, "Three."));
    assert_eq!(sheet(&r, id).text(), "Three.\ntwo");
    r.files.toggle_text(0, id);
    assert!(sheet(&r, id).large() && r.files.text_box() == Some(editor), "the same text, only larger");
    r.files.typed(&Typed::Edit(Key::Undo));
    assert_eq!(sheet(&r, id).text(), "one\ntwo");
    r.files.typed(&Typed::Escape);
    assert_eq!(r.files.text_box(), None);
}

#[test]
fn a_file_opens_keeps_its_edits_and_is_saved() {
    let mut r = Rig::new();
    let dir = std::env::temp_dir().join(format!("halcyon-writing-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("notes");
    std::fs::write(&path, "one\n").unwrap();
    let id = r.real(vec![path.clone()], HAND.0 + Vec3::NEG_Z * 0.7);
    r.files.toggle_text(0, id);
    r.until(|f| f.objects[&id].open_sheet().is_some());
    assert_eq!(r.files.writing, None, "reading stays quiet");
    click(&mut r, id, 0, 3);
    r.files.typed(&Typed::Text("!".into()));
    press_on(&mut r, id, On::Close);
    let o = &r.files.objects[&id];
    assert!(o.open_sheet().is_none() && o.show_save() && o.precious().is_some(), "small again, with its edit");
    r.files.toggle_text(0, id);
    assert_eq!(sheet(&r, id).text(), "one!\n");
    r.files.writing = Some(id);

    // Changed by something else meanwhile.
    std::fs::write(&path, "two\n").unwrap();
    press_on(&mut r, id, On::Save);
    r.until(|f| !f.objects[&id].saving_text);
    assert_eq!((sheet(&r, id).conflict, std::fs::read_to_string(&path).unwrap()), (Some(Conflict::Changed), "two\n".into()));
    press_on(&mut r, id, On::Mine);
    r.until(|f| !f.objects[&id].saving_text);
    assert_eq!((std::fs::read_to_string(&path).unwrap().as_str(), r.files.objects[&id].text_dirty()), ("one!\n", false));
    std::fs::write(&path, "three\n").unwrap();
    r.files.typed(&Typed::Text("?".into()));
    r.files.typed(&Typed::Do(Shortcut::Save));
    r.until(|f| !f.objects[&id].saving_text);
    press_on(&mut r, id, On::Reload);
    r.until(|f| f.objects[&id].loading_text.is_none());
    assert_eq!((sheet(&r, id).text(), sheet(&r, id).conflict), ("three\n".into(), None));
    std::fs::remove_file(&path).unwrap();
    r.files.typed(&Typed::Text("4".into()));
    r.files.typed(&Typed::Do(Shortcut::Save));
    r.until(|f| !f.objects[&id].saving_text);
    assert_eq!(sheet(&r, id).conflict, Some(Conflict::Gone));
    press_on(&mut r, id, On::Mine);
    r.until(|f| !f.objects[&id].saving_text);
    assert!(path.exists());

    // Not everything is a text.
    std::fs::write(dir.join("data"), b"a\0b").unwrap();
    let other = r.real(vec![dir.join("data")], HAND.0 + Vec3::new(1.0, 0.0, -0.7));
    r.files.toggle_text(0, other);
    r.until(|f| f.objects[&other].loading_text.is_none());
    assert!(!r.files.objects[&other].expanded && r.note(other).unwrap().contains("no text"));
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn the_button_makes_it_large_and_small() {
    let (mut r, id) = small("a prompt");
    let o = &r.files.objects[&id];
    let at = o.body.place(look::expand_center(o.body.half, o.body.gap), r.files.eye);
    r.point(at);
    assert_eq!(r.files.on_part[0], Some((id, Part::Expand)));
    down(&mut r);
    assert!(sheet(&r, id).large());
    press_on(&mut r, id, On::Close);
    assert!(!sheet(&r, id).large() && sheet(&r, id).text() == "a prompt");
    // The line at the top moves it.
    r.files.toggle_text(0, id);
    aim(&mut r, id, Vec2::new(200.0, 20.0));
    assert_eq!((r.files.on_part[0], r.files.on_node[0], r.files.over[0], r.files.grip[0]), (None, None, Some(id), Some(id)));
    assert!(!r.files.press(0));
    r.files.hands[0] = Some(HAND);
    assert!(r.files.take_with_laser(0));
}

#[test]
fn the_drawing_has_what_it_should() {
    let (mut r, id) = small(WORDS);
    r.files.typed(&Typed::Edit(Key::SelectAll));
    let mut look = Look::new();
    for large in [false, true] {
        let mut view = r.files.objects[&id].view(false, [Glow::Idle; 2], Dots::Idle, None);
        view.sheet = r.files.live_face(id);
        let [_, middle, _] = look.sheets(&view);
        let glyphs: usize = middle.prims.iter().map(|p| if let Primitive::Text(t) = p { t.glyphs.len() } else { 0 }).sum();
        assert!(glyphs >= WORDS.chars().filter(|c| !c.is_whitespace()).count(), "large: {large}");
        r.files.toggle_text(0, id);
    }
}
