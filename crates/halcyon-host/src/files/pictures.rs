//! To look at gizmos straight on, in their full size, without a headset:
//! `HALCYON_GIZMO_OUT=DIR HALCYON_GIZMO_VIDEO=FILE cargo test -p halcyon-host gizmo_pictures -- --ignored`

use std::path::{Path, PathBuf};

use halcyon_proto::display::{DisplayList, Fill, GlyphRun, Image, Primitive, Radii, Rect, Rgba, Stop};
use halcyon_ui::Fonts;
use halcyon_ui::render::{GlassView, HeadlessGpu, ImageSource, Renderer};

use super::gizmo::{Bar, Doing, Value};
use super::tests::Rig;
use super::*;

/// Px of the drawing for an em.
const PX: f32 = 10.0;

fn moved(p: Primitive, by: Vec2) -> Primitive {
    let to = |r: Rect| Rect::new(r.x + by.x, r.y + by.y, r.w, r.h);
    match p {
        Primitive::Rect { rect, radii, fill, border, shadow } => Primitive::Rect { rect: to(rect), radii, fill, border, shadow },
        Primitive::Text(run) => Primitive::Text(GlyphRun { origin: [run.origin[0] + by.x, run.origin[1] + by.y], ..run }),
        Primitive::Image(i) => Primitive::Image(Image { rect: to(i.rect), ..i }),
        Primitive::PushClip { rect, radii } => Primitive::PushClip { rect: to(rect), radii },
        Primitive::Line { from, to, width, color } => Primitive::Line { from: [from[0] + by.x, from[1] + by.y], to: [to[0] + by.x, to[1] + by.y], width, color },
        other => other,
    }
}

/// All panels of an object as the middle of its sheet is at `middle`, seen from the front.
fn put(r: &mut Rig, id: u32, middle: Vec2, out: &mut Vec<Primitive>) {
    let mut retained = Retained::default();
    let eye = r.files.eye;
    for o in r.files.objects.values_mut() {
        (o.drawn, o.beside, o.stack, o.flag, o.deck) = (None, [None, None], None, None, None);
    }
    r.files.sync(&mut retained, eye, r.now + 1.0);
    let body = r.body(id).clone();
    let turned = body.shown_rot(eye).inverse();
    let mut panels: Vec<_> = retained.panels.iter().filter(|(k, _)| k.0 == MODULE && k.1.0 / PANELS == id).collect();
    panels.sort_by_key(|(k, _)| k.1.0);
    for (_, p) in panels {
        let Placement::Stage(pose) = p.desc.placement else { continue };
        let at = turned * (Vec3::from(pose.pos) - body.pos) / EM * PX;
        // The sheets behind each other, as from a little to the upper right.
        let depth = at.z / (GAP_EM * PX);
        let list = &p.desc.display;
        let corner = middle + Vec2::new(at.x, -at.y) + Vec2::new(2.4, -4.6) * depth.min(0.0) - Vec2::from(list.size) * 0.5;
        out.extend(list.prims.iter().cloned().map(|p| moved(p, corner)));
    }
}

fn ground(size: Vec2) -> Primitive {
    let stops = [(0.0, Rgba::new(23, 27, 35, 255)), (1.0, Rgba::new(12, 15, 21, 255))].map(|(at, color)| Stop { at, color }).to_vec();
    Primitive::Rect { rect: Rect::new(0.0, 0.0, size.x, size.y), radii: Radii::default(), fill: Fill::Linear { from: [0.0, 0.0], to: [0.0, 1.0], stops }, border: None, shadow: None }
}

fn save(prims: Vec<Primitive>, size: Vec2, icons: &Icons, path: &Path) {
    let mut list = DisplayList::new(size.to_array(), 2.0);
    (list.prims, list.font_table_hash) = (prims, Some(Fonts::embedded().table_info().hash));
    let gpu = HeadlessGpu::new().unwrap();
    // The device outlives the renderer, and nothing else uses its queue.
    let mut r = unsafe { Renderer::new(gpu.ctx.clone(), Fonts::embedded().blobs().to_vec(), Box::new(icons.clone())) }.unwrap();
    let env = r.neutral_environment();
    let (w, h) = Renderer::target_size(&list);
    let mut target = r.create_target(w, h).unwrap();
    r.render(&list, &mut target, env, GlassView::default()).unwrap();
    let pixels = r.read_target(&mut target).unwrap();
    let mut png = png::Encoder::new(std::fs::File::create(path).unwrap(), w, h);
    png.set_color(png::ColorType::Rgba);
    png.write_header().unwrap().write_image_data(&pixels).unwrap();
}

fn from(name: &str) -> PathBuf {
    std::env::var_os(name).unwrap_or_else(|| panic!("{name}")).into()
}

#[test]
#[ignore = "needs a GPU and ffmpeg, and writes pictures"]
fn converter_gizmo_pictures() {
    let (out, video) = (from("HALCYON_GIZMO_OUT"), from("HALCYON_GIZMO_VIDEO"));
    let mut r = Rig::new();
    let config = r.files.cache.join("settings.json");
    r.files.add_maker(Box::new(convert::Converter::new(r.files.temp.clone(), config, halcyon_jobs::link::Launcher::none())));
    let id = r.taken(convert::VIDEO, Vec3::new(0.0, 1.2, -1.0));
    let gizmo = |f: &Files| if let Stuff::Gizmo(g) = &f.objects[&id].stuff { (g.board.clone().unwrap_or_default(), g.picture.is_some()) } else { panic!() };
    r.until(|f| gizmo(f).0.settings.first().is_some_and(|s| !s.choices.is_empty()));
    let icons = r.files.icons.clone();
    let shot = |r: &mut Rig, name: &str, size: Vec2, middle: Vec2| {
        let mut prims = vec![ground(size)];
        put(r, id, middle, &mut prims);
        save(prims, size, &icons, &out.join(format!("converter-{name}.png")));
    };
    // The same pieces as in the concept, where the middle of the sheet is 150, 142.5 from its corner.
    let (small, wide) = (Vec2::new(400.0, 420.0), Vec2::new(780.0, 420.0));
    let middle = Vec2::new(200.0, 182.5);
    shot(&mut r, "empty", small, middle);
    r.files.set_input(id, 0, Value::Files(vec![video]), None);
    r.until(|f| gizmo(f).0.ready && gizmo(f).1);
    shot(&mut r, "closed", small, middle);
    r.files.open_settings(0, id, false);
    for key in [Key::Down, Key::Down, Key::Select, Key::Down] {
        r.files.menu_key(0, id, key);
    }
    shot(&mut r, "size", wide, middle);
    for (keys, name) in [(&[Key::Left, Key::Up, Key::Up, Key::Select, Key::Down][..], "preset"), (&[Key::Left, Key::Down, Key::Down, Key::Down, Key::Down], "more")] {
        keys.iter().for_each(|k| r.files.menu_key(0, id, *k));
        shot(&mut r, name, wide, middle);
    }
    for _ in 0..4 {
        r.files.menu_key(0, id, Key::Up);
    }
    let bar = |id: u64, label: &str, detail: &str, status: &str, doing| Bar { id, label: label.into(), detail: detail.into(), status: status.into(), doing };
    if let Stuff::Gizmo(g) = &mut r.files.objects.get_mut(&id).unwrap().stuff {
        g.bars = vec![
            bar(1, "harbour at dusk.mov", "MP4, 1080p", "62%  ·  9 s left", Doing::Running(Some(62))),
            bar(2, "birds.mp4", "This video is damaged", "", Doing::Failed),
            bar(3, "market stalls.mkv", "MP4, 720p", "Waiting", Doing::Waiting),
            bar(4, "harbour at dusk.mov", "GIF, 480p", "Waiting", Doing::Waiting),
        ];
    }
    shot(&mut r, "run", Vec2::new(780.0, 640.0), Vec2::new(200.0, 400.0));
}

#[test]
#[ignore = "needs a GPU, and writes pictures"]
fn folder_gizmo_pictures() {
    let out = from("HALCYON_GIZMO_OUT");
    let (mut r, dir) = super::tests::open_folder("folder-pictures", 14);
    let icons = r.files.icons.clone();
    let mut prims = vec![ground(Vec2::new(1000.0, 560.0))];
    r.files.node = None;
    r.files.on_node = [None; 2];
    let open = r.body(1).half / EM * PX;
    put(&mut r, 1, Vec2::new(60.0, 60.0) + open, &mut prims);
    r.files.objects.get_mut(&1).unwrap().expanded = false;
    r.files.objects.get_mut(&1).unwrap().reshape();
    put(&mut r, 1, Vec2::new(780.0, 180.0), &mut prims);
    r.files.on_node[0] = Some((1, Node::Contents));
    put(&mut r, 1, Vec2::new(780.0, 420.0), &mut prims);
    save(prims, Vec2::new(1000.0, 560.0), &icons, &out.join("folder.png"));
    std::fs::remove_dir_all(dir).unwrap();
}

/// A text and a folder that are only in memory, at rest and with a node pointed at.
#[test]
#[ignore = "needs a GPU, and writes pictures"]
fn loose_gizmo_pictures() {
    let out = from("HALCYON_GIZMO_OUT");
    let mut r = Rig::new();
    let icons = r.files.icons.clone();
    let size = Vec2::new(900.0, 420.0);
    let mut prims = vec![ground(size)];
    let text = r.taken(gizmos::TEXT, Vec3::new(0.0, 1.2, -1.0));
    let folder = r.taken(gizmos::FOLDER, Vec3::new(0.6, 1.2, -1.0));
    put(&mut r, text, Vec2::new(190.0, 180.0), &mut prims);
    r.files.on_node = [Some((folder, Node::Copy)), None];
    put(&mut r, folder, Vec2::new(480.0, 180.0), &mut prims);
    r.files.on_node = [Some((folder, Node::Move)), None];
    put(&mut r, folder, Vec2::new(740.0, 180.0), &mut prims);
    save(prims, size, &icons, &out.join("loose.png"));
}

#[test]
#[ignore = "needs a GPU, and writes pictures"]
fn object_gizmo_pictures() {
    let out = from("HALCYON_GIZMO_OUT");
    let mut r = Rig::new();
    let dir = r.files.cache.join("objects");
    std::fs::create_dir_all(dir.join("Garden plans")).unwrap();
    for (name, w, h) in [("evening.jpg", 1600, 1000), ("panorama.jpg", 3000, 700), ("tall.jpg", 600, 1500)] {
        hills(w, h).save(dir.join(name)).unwrap();
    }
    for name in ["notes about the greenhouse and the pond.txt", "song.flac", "all.zip"] {
        std::fs::write(dir.join(name), "x").unwrap();
    }
    let size = Vec2::new(1080.0, 900.0);
    let icons = r.files.icons.clone();
    let mut prims = vec![ground(size)];
    let names = ["evening.jpg", "panorama.jpg", "tall.jpg", "notes about the greenhouse and the pond.txt", "song.flac", "all.zip", "Garden plans"];
    let mut ids: Vec<u32> = names.iter().enumerate().map(|(i, n)| r.real(vec![dir.join(n)], Vec3::new(i as f32 * 0.5, 1.4, -1.0))).collect();
    ids.push(r.real(names[..3].iter().map(|n| dir.join(n)).collect(), Vec3::new(4.0, 1.4, -1.0)));
    let start = std::time::Instant::now();
    while start.elapsed().as_secs_f32() < 2.0 {
        r.run(&[], 1);
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    for (i, id) in ids.iter().enumerate() {
        put(&mut r, *id, Vec2::new(150.0 + 260.0 * (i % 4) as f32, 130.0 + 230.0 * (i / 4) as f32), &mut prims);
    }
    let head = (Vec3::new(0.0, 1.6, 0.0), Quat::IDENTITY);
    let links = [
        ("https://www.herbs.example/kitchen/thyme?from=tea", Some("Thyme")),
        ("https://herbs.example/a/rather/long/path/to/one/of/many/pages/about/tea.html", Some("Everything about growing herbs on a balcony that has little sun")),
        ("https://herbs.example/kitchen", None),
        ("https://herbs.example/", None),
    ];
    let mut links = links.map(|(a, t)| r.files.new_link(0, a.into(), t.map(Into::into), Vec3::ZERO, head)).to_vec();
    r.run(&[], 300);
    for (i, id) in links.iter().enumerate() {
        put(&mut r, *id, Vec2::new(200.0 + 320.0 * (i % 3) as f32, 570.0 + 130.0 * (i / 3) as f32), &mut prims);
    }
    let id = links.remove(0);
    r.files.open_menu(0, id);
    r.run(&[], 40);
    put(&mut r, id, Vec2::new(520.0, 790.0), &mut prims);
    save(prims, size, &icons, &out.join("objects.png"));
}

/// A made-up view over hills: bright and dark parts, and something to see everywhere.
pub(super) fn hills(w: u32, h: u32) -> image::RgbImage {
    let (wf, hf) = (w as f32, h as f32);
    let mix = |a: [f32; 3], b: [f32; 3], t: f32| [0, 1, 2].map(|i| a[i] + (b[i] - a[i]) * t.clamp(0.0, 1.0));
    let ridge = |x: f32, k: f32| 0.42 + 0.13 * k + 0.05 * (x * (5.0 + k * 3.0) + k * 1.7).sin() + 0.02 * (x * (17.0 + k * 5.0) + k).sin();
    image::RgbImage::from_fn(w, h, |px, py| {
        // Repeated, not stretched, in very long ones.
        let (x, y) = if w > h * 3 { (px as f32 / hf, py as f32 / hf) } else { (px as f32 / wf, py as f32 / wf.min(hf * 1.5) % 1.0) };
        let mut c = mix([58.0, 96.0, 160.0], [250.0, 196.0, 142.0], y * 2.1);
        let sun = (x % 2.0 - 0.68).hypot(y - 0.27);
        c = mix(c, [255.0, 240.0, 205.0], (0.075 - sun) * 90.0);
        for k in 0..4 {
            if y > ridge(x, k as f32) {
                let deep = k as f32 / 3.0;
                c = mix([126.0, 128.0, 150.0], [24.0, 52.0, 46.0], deep);
                c = mix(c, [235.0, 170.0, 90.0], if (x * 61.0 + y * 13.0).sin() * (y * 83.0).sin() > 0.93 { 0.5 * deep } else { 0.0 });
            }
        }
        image::Rgb(c.map(|v| v as u8))
    })
}

#[test]
#[ignore = "needs a GPU, and writes pictures"]
fn cropper_gizmo_pictures() {
    use super::crop::{CROP, CONTROLS, Control, Cropper, Turn};
    let out = from("HALCYON_GIZMO_OUT");
    let size = Vec2::new(720.0, 640.0);
    let shot = |r: &mut Rig, id: u32, name: &str| {
        // Everything that comes and goes has done so.
        r.run(&[], 40);
        let mut prims = vec![ground(size)];
        put(r, id, size * 0.5, &mut prims);
        save(prims, size, &r.files.icons.clone(), &out.join(format!("cropper-{name}.png")));
    };
    let press = |r: &mut Rig, id: u32, control| r.files.press_button(0, id, CONTROLS.iter().position(|c| *c == control).unwrap());
    for (name, w, h) in [("photo", 4000, 3000), ("wide", 6000, 500), ("tall", 700, 5000), ("small", 48, 40)] {
        let mut r = Rig::new();
        r.files.add_maker(Box::new(Cropper::new(r.files.temp.clone(), None)));
        std::fs::create_dir_all(&r.files.cache).unwrap();
        let file = r.files.cache.join(format!("evening {name}.jpg"));
        hills(w, h).save(&file).unwrap();
        let id = r.taken(CROP, Vec3::new(0.0, 1.4, -0.8));
        if name == "photo" {
            shot(&mut r, id, "empty");
        }
        r.files.set_input(id, 0, Value::Files(vec![file]), None);
        r.until(|f| f.has_crop(id));
        r.run(&[], 300);
        shot(&mut r, id, &format!("{name}-idle"));
        let hand = (r.body(id).pos + Vec3::Z * 0.1, Quat::IDENTITY);
        r.files.objects.get_mut(&id).unwrap().body.grip(0, hand);
        shot(&mut r, id, &format!("{name}-held"));
        r.files.pull_corner(id, [0.22, 0.12]);
        shot(&mut r, id, &format!("{name}-pulling"));
        r.files.drop_handle(1);
        shot(&mut r, id, &format!("{name}-cropped"));
        if name != "photo" {
            continue;
        }
        r.files.open_settings(0, id, false);
        r.files.menu_key(0, id, Key::Select);
        shot(&mut r, id, "photo-settings");
        r.files.close_menu();
        press(&mut r, id, Control::Turn(Turn::RIGHT));
        shot(&mut r, id, "photo-turned");
        press(&mut r, id, Control::Switch);
        shot(&mut r, id, "photo-off");
        if let Stuff::Gizmo(g) = &mut r.files.objects.get_mut(&id).unwrap().stuff {
            g.busy = Some((None, "Converting".into()));
        }
        shot(&mut r, id, "photo-busy");
    }
}

/// A file with some of everything: text in several scripts, zeros and noise.
pub(super) fn mixture(path: &Path, parts: usize) {
    let mut bytes = Vec::new();
    let mut noise = 0x2F6E_2B1u32;
    let lines = ["name: Grüße aus Köln, 12 °C\n", "title=北極光 (aurora) ✦ night 04\n", "label: Полярное сияние / north\n"];
    for part in 0..parts {
        match part % 7 {
            1 | 2 => (0..220).for_each(|k| bytes.extend(lines[k % 3].bytes())),
            5 => bytes.resize(bytes.len() + 6000, 0),
            _ => bytes.extend((0..8000).map(|_| {
                noise ^= noise << 13;
                noise ^= noise >> 17;
                noise ^= noise << 5;
                noise as u8
            })),
        }
    }
    std::fs::write(path, bytes).unwrap();
}

#[test]
#[ignore = "needs a GPU, and writes pictures"]
fn hex_viewer_pictures() {
    use super::hex::{HEX, Reader};
    let out = from("HALCYON_GIZMO_OUT");
    let size = Vec2::new(860.0, 600.0);
    let mut r = Rig::new();
    r.files.add_maker(Box::new(Reader::new()));
    std::fs::create_dir_all(&r.files.cache).unwrap();
    let file = r.files.cache.join("aurora.pak");
    mixture(&file, 28);
    let id = r.taken(HEX, Vec3::new(0.0, 1.4, -0.8));
    let shot = |r: &mut Rig, name: &str| {
        let mut prims = vec![ground(size)];
        put(r, id, size * 0.5, &mut prims);
        save(prims, size, &r.files.icons.clone(), &out.join(format!("hex-{name}.png")));
    };
    let point = |r: &mut Rig, at: Vec3, frames: usize| {
        for _ in 0..frames {
            r.files.point(0, super::tests::front(at), 9.0);
            r.run(&[], 1);
        }
        r.files.point(0, super::tests::front(at), 9.0);
    };
    shot(&mut r, "empty");
    r.files.set_input(id, 0, Value::Files(vec![file]), None);
    r.until(|f| f.hex_ready(id));
    r.files.go_hex(id, 8000 + 40);
    r.run(&[], 2);
    shot(&mut r, "small");
    let at = r.files.aim_byte(0, 22).unwrap();
    point(&mut r, at, 3);
    shot(&mut r, "small-pointed");
    let at = r.files.aim_button(0, 60).unwrap();
    point(&mut r, at, 2);
    r.files.press(0);
    point(&mut r, at, 2);
    shot(&mut r, "small-scrubbing");
    r.files.release_bar(0);
    r.files.press_button(0, id, 0);
    r.files.go_hex(id, 8000 + 48);
    r.run(&[], 30);
    shot(&mut r, "wide");
    for (k, name) in [(83, "wide-pointed"), (6, "wide-start")] {
        let at = r.files.aim_byte(0, k).unwrap();
        point(&mut r, at, 3);
        shot(&mut r, name);
    }
    let at = r.files.aim_button(0, 45).unwrap();
    point(&mut r, at, 2);
    r.files.press(0);
    point(&mut r, at - Vec3::X * 0.09, 2);
    shot(&mut r, "wide-scrubbing");
}

/// Only with `--release` it says something.
#[test]
#[ignore = "needs a GPU, and only measures"]
fn cost_of_the_live_preview() {
    use super::crop::{CROP, Cropper};
    let ms = |t: &mut Vec<f64>| {
        t.sort_by(f64::total_cmp);
        format!("median {:.3} ms, 99 % {:.3} ms, most {:.3} ms, of {}", t[t.len() / 2], t[t.len() * 99 / 100], t[t.len() - 1], t.len())
    };
    let mut r = Rig::new();
    r.files.add_maker(Box::new(Cropper::new(r.files.temp.clone(), None)));
    std::fs::create_dir_all(&r.files.cache).unwrap();
    let file = r.files.cache.join("large.jpg");
    hills(6000, 4000).save(&file).unwrap();
    let id = r.taken(CROP, Vec3::new(0.0, 1.4, -0.8));
    r.files.set_input(id, 0, Value::Files(vec![file]), None);
    r.until(|f| f.has_crop(id));
    let mut images = Vec::new();
    for seen in [false, true] {
        r.files.show_large(seen);
        let mut times = Vec::new();
        for i in 0..900 {
            // To and fro, in every frame a little.
            let to = 0.0005 * (i % 300).min(300 - i % 300) as f32;
            r.files.pull_corner(id, [to, to]);
            let start = std::time::Instant::now();
            r.run(&[], 1);
            r.files.frame_page();
            for (_, json) in r.files.page_signals() {
                let json: serde_json::Value = serde_json::from_str(&json).unwrap();
                images.extend(json["image"]["id"].as_str().map(str::to_owned));
            }
            times.push(start.elapsed().as_secs_f64() * 1e3);
            std::thread::sleep(std::time::Duration::from_millis(11).saturating_sub(start.elapsed()));
        }
        println!("frame, live preview {seen}: {}", ms(&mut times));
    }
    images.dedup();
    println!("{} updates in {:.1} s", images.len(), 900.0 / 90.0);

    // Drawn as large as in the dashboard, each time another one.
    let mut icons = r.files.icons.clone();
    images.retain(|i| icons.picture(i).is_some());
    let gpu = HeadlessGpu::new().unwrap();
    // The device outlives the renderer, and nothing else uses its queue.
    let mut draw = unsafe { Renderer::new(gpu.ctx.clone(), Fonts::embedded().blobs().to_vec(), Box::new(icons.clone())) }.unwrap();
    let env = draw.neutral_environment();
    let pixels = icons.picture(&images[0]).unwrap();
    let (w, h) = pixels.size().into();
    let mut target = None;
    let (mut new, mut same) = (Vec::new(), Vec::new());
    for i in 0..60 {
        let id = icons.add_picture(pixels.clone());
        for times in [&mut new, &mut same] {
            let mut list = DisplayList::new([722.0, 802.0], 2.0);
            list.font_table_hash = Some(Fonts::embedded().table_info().hash);
            list.prims = vec![ground(Vec2::new(722.0, 802.0)), Primitive::Image(Image { id: id.clone(), rect: Rect::new(25.0, 18.0, 672.0, 552.0), tint: None })];
            let (tw, th) = Renderer::target_size(&list);
            let target = target.get_or_insert_with(|| draw.create_target(tw, th).unwrap());
            let start = std::time::Instant::now();
            draw.render(&list, target, env, GlassView::default()).unwrap();
            if i > 5 {
                times.push(start.elapsed().as_secs_f64() * 1e3);
            }
        }
        icons.drop_cover(&id);
    }
    println!("drawing the panel with a new image of {w} x {h}: {}", ms(&mut new));
    println!("the same panel again: {}", ms(&mut same));
}

#[test]
#[ignore = "needs a GPU, and writes pictures"]
fn unpacking_pictures() {
    use halcyon_jobs::unpack::{LOCKED, Step};
    let out = from("HALCYON_GIZMO_OUT");
    let mut r = Rig::new();
    let icons = r.files.icons.clone();
    let size = Vec2::new(960.0, 480.0);
    let mut prims = vec![ground(size)];
    let step = |part, files, of| Some(Step { part, files, of });
    let shows = [
        (None, None, 0),
        (step(Some(0.45), 96, Some(214)), None, 0),
        (step(Some(0.72), 1312, None), None, 0),
        (step(Some(0.0), 0, None), Some(LOCKED), 0),
        (step(Some(0.6), 31, Some(214)), Some("Not enough space on the disk"), 0),
        (step(Some(1.0), 214, Some(214)), None, 3),
        (step(Some(1.0), 214, Some(214)), None, 7),
        (step(Some(1.0), 214, Some(214)), None, 11),
        (step(Some(1.0), 214, Some(214)), None, 14),
    ];
    for (n, (step, trouble, fold)) in shows.into_iter().enumerate() {
        let id = r.files.unpacking_shown("holiday pictures 2026.zip", step, trouble, fold);
        put(&mut r, id, Vec2::new(170.0 + 310.0 * (n % 3) as f32, 80.0 + 150.0 * (n / 3) as f32), &mut prims);
        r.files.objects.clear();
    }
    save(prims, size, &icons, &out.join("unpacking.png"));
}

/// An open text, small and large, with what can lie over it.
#[test]
#[ignore = "needs a GPU, and writes pictures"]
fn text_sheet_pictures() {
    use super::name::{Shortcut, Typed};
    use super::text::{Go, Key};
    let out = from("HALCYON_GIZMO_OUT");
    let mut r = Rig::new();
    let icons = r.files.icons.clone();
    let (small, large) = (Vec2::new(420.0, 420.0), Vec2::new(800.0, 620.0));
    let shot = |r: &mut Rig, name: &str, size: Vec2, id: u32| {
        let mut prims = vec![ground(size)];
        put(r, id, size * 0.5 - Vec2::new(0.0, 30.0), &mut prims);
        save(prims, size, &icons, &out.join(format!("text-{name}.png")));
    };
    let id = r.taken(gizmos::TEXT, Vec3::new(0.0, 1.2, -1.0));
    shot(&mut r, "small-empty", small, id);
    r.files.typed(&Typed::Text("A quiet harbour at dusk, painted in oil, soft light on the water, two small boats, no people".into()));
    shot(&mut r, "small", small, id);
    r.files.typed(&Typed::Edit(Key::Go(Go::WordLeft, true)));
    shot(&mut r, "small-selected", small, id);
    let text: String = (1..60).map(|i| if i % 7 == 0 { "\n".into() } else { format!("{i}. Water the beds by the wall, e\u{301}t\u{e9} 漢字 👩‍🌾 and look after the pond\n") }).collect();
    r.files.toggle_text(0, id);
    r.files.typed(&Typed::Text(text));
    shot(&mut r, "large", large, id);
    // A long press on what is selected.
    let hold = |r: &mut Rig, size: bool| {
        let p = look::text::plan(size);
        let on = p.m((p.corner(5, 12) + p.corner(6, 12)) * 0.5);
        let at = r.body(id).place(on.extend(0.0), r.files.eye);
        r.point(at);
        assert!(r.files.press(0));
        for _ in 0..60 {
            r.point(at);
            r.run(&[], 1);
        }
        r.files.release_bar(0);
    };
    for size in [true, false] {
        r.files.typed(&Typed::Edit(Key::Go(Go::Up, true)));
        hold(&mut r, size);
        shot(&mut r, if size { "large-menu" } else { "small-menu" }, if size { large } else { small }, id);
        r.files.toggle_text(0, id);
        r.files.writing = Some(id);
    }
    let dir = r.files.cache.join("texts");
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("garden plans.md");
    std::fs::write(&path, "# Garden\n\n- beds by the *wall*\n- pond\n\nMore of it later.\n").unwrap();
    let file = r.real(vec![path.clone()], Vec3::new(0.0, 1.2, -1.0));
    shot(&mut r, "file-closed", small, file);
    r.files.toggle_text(0, file);
    r.until(|f| f.objects[&file].open_sheet().is_some());
    r.files.writing = Some(file);
    r.files.typed(&Typed::Text("!".into()));
    r.files.typed(&Typed::Edit(Key::Go(Go::Down, false)));
    r.files.typed(&Typed::Edit(Key::Go(Go::Down, true)));
    r.files.typed(&Typed::Edit(Key::Go(Go::End, true)));
    shot(&mut r, "file", large, file);
    std::fs::write(&path, "else").unwrap();
    r.files.typed(&Typed::Do(Shortcut::Save));
    r.until(|f| !f.objects[&file].saving_text);
    shot(&mut r, "file-conflict", large, file);
}

#[test]
#[ignore = "needs a GPU, and writes pictures"]
fn track_list_pictures() {
    use super::look::tracks::{Line, On, Songs, Tracks};
    let out = from("HALCYON_GIZMO_OUT");
    let names = ["Lanterns on the Breakwater", "Slow Light", "Everything the Tide Returned to Us in Autumn", "Cartographer", "Low Sun, Long Wake", "Salt Almanac", "The Ferryman Counts in Sevens", "Glass Buoys", "Half-Remembered Radio", "Morning, Unmoored"];
    let songs = |n: usize| Songs::Here(std::sync::Arc::new((0..n).map(|i| Line::Song { number: (i + 1).to_string(), title: names[i % 10].into(), artist: (i % 10 == 4).then(|| "Vesper Array & Maren Holt".into()), length: if i == 7 { 0 } else { 166 + 37 * i as u32 }, track: i as i64 }).collect()));
    let base = Tracks { title: "Harbour of Slow Light".into(), artist: "Vesper Array".into(), songs: songs(10), first: 0, on: Some(On::Line(3)), pressed: false, now: Some((1, true)), waits: Some(5), refused: Some(8) };
    let all = [
        base.clone(),
        Tracks { songs: songs(42), first: 18, on: Some(On::Strip(true)), now: Some((20, false)), ..base.clone() },
        Tracks { songs: Songs::Waiting, ..base.clone() },
        Tracks { songs: Songs::Failed, ..base },
    ];
    let size = Vec2::new(1350.0, 410.0);
    let mut prims = vec![ground(size)];
    let mut look = look::Look::new();
    for (i, t) in all.iter().enumerate() {
        prims.extend(look.tracks(t).prims.into_iter().map(|p| moved(p, Vec2::new(20.0 + 332.0 * i as f32, 20.0))));
    }
    save(prims, size, &Rig::new().files.icons, &out.join("tracks.png"));
}

#[test]
#[ignore = "needs a GPU, and writes pictures"]
fn records_gizmo_pictures() {
    use super::record_player::Player;
    use crate::records::{Shown, tauon::{Link, Now}};
    let out = from("HALCYON_GIZMO_OUT");
    let size = Vec2::new(1100.0, 342.0);
    let mut prims = vec![ground(size)];
    let now = Now { playing: true, title: "Slow Light".into(), artist: "Vesper Array".into(), album: "Harbour of Slow Light".into(), length: 338.0, at: 61.0, ..Default::default() };
    let shown = Shown { link: Link::Here(now), there: 100, loose: 100, ..Default::default() };
    let all = [(shown.clone(), None), (Shown { loose: 0, ..shown.clone() }, Some(10)), (Shown { waiting: 900, ..shown }, None)];
    let mut look = look::Look::new();
    for (i, (shown, lit)) in all.into_iter().enumerate() {
        look.records(&Player { shown, cover: None, playlist: None, spot: false }, lit, Vec2::new(20.0 + 360.0 * i as f32, 20.0), &mut prims);
    }
    save(prims, size, &Rig::new().files.icons, &out.join("records.png"));
}
