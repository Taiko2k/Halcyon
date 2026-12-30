//! The file manager page of the dashboard. The page itself is drawn by the dashboard's module, which
//! never sees a path: it gets names and pictures of the few files in view (the [`SIGNAL`]) and
//! answers with places in the list. Which folder is shown, what is in it and what a drop on it means
//! is decided here.
//!
//! A press on a file in it takes that file out, as from a window: while the laser is on the page the
//! file hangs at its end, and past the border it is an object in the hand. Let go over the page it
//! goes into the folder under the laser, let go in the air it is an object of its own.
//!
//! A click on a file selects it: the large preview comes to the middle, over the page, and the next
//! click beside it, wherever, does nothing but send it back ([`Files::leave_enlarged`]). There it has
//! controls of its own for a film, and the right thumbstick goes from file to file, in the order of
//! the page, and turns those of a document ([`Files::preview_stick`]).
//!
//! Also the large preview in front of the system icons ([`PREVIEW_SIGNAL`]), which others may
//! use while any page is open.

use std::cmp::Reverse;
use std::collections::HashMap;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, mpsc};
use std::time::SystemTime;

use halcyon_dnd::Action;
use halcyon_proto::PanelId;
use halcyon_proto::display::Rgba;
use glam::{Quat, Vec3};
use serde_json::{Value as Json, json};

use crate::film::{Hover, Shown, Stores};
use super::drag::{Carry, NodeDrag};
use super::folder::Picture;
use super::gizmo::Goal;
use super::gizmos::CLOSE;
use super::look::{FULL_FOLDER, Kind};
use super::object::Node;
use super::preview::{self, Entry, Found, Loader, What};
use super::reader::{self, Reader};
use super::wire::{Fit, Over};
use super::{Feel, Files, REPEAT, State, Stuff, follow};
use crate::gfx::icons::Icons;

/// The page, a panel of the dashboard.
pub const PANEL: PanelId = PanelId(22);
/// The large preview.
pub const PREVIEW: PanelId = PanelId(33);
pub const SIGNAL: &str = "Files";
pub const TEXT_SIGNAL: &str = "PreviewText";
pub const PREVIEW_SIGNAL: &str = "Preview";
/// The dashboard is to open the page.
pub const OPEN_SIGNAL: &str = "OpenFiles";
/// Stands for the page where an object's number is asked for: no object has it.
pub(super) const PAGE: u32 = 0;
/// So far in front of the page stands the menu of a file, m.
const MENU_FRONT: f32 = 0.22;

/// The page asks for no more files at once.
const MOST: usize = 200;
/// So many are told of before it has asked.
const FIRST: usize = 48;
/// Pictures are kept for this many files before and after those in view.
const KEEP: usize = 150;
/// A press that moves this far on the page drags, px: about a quarter of a file's cell, as a laser
/// is not still while the trigger is pulled.
const DRAG_PX: f32 = 40.0;
/// After a click has opened a folder, a press this soon is the second one of a double click, and not
/// meant for what is there now, s.
const SECOND_CLICK: f64 = 0.4;
/// A held object no further ahead than this is at the hand, and not out on its laser, m.
const IN_HAND: f32 = 0.3;
/// Pictures that have come in are shown this often, s, and so many at once: each costs a frame a little.
const REVEAL_S: f64 = 0.06;
const REVEAL: usize = 2;
/// A folder that changes is read again after this time, s, and not more often than that.
const SETTLE_S: f64 = 0.15;
const AGAIN_S: f64 = 0.5;
/// Reading takes this long before the page says so, s.
const SLOW_S: f64 = 0.4;
/// The preview stays while the laser goes from one file to the next, s.
const BETWEEN_S: f64 = 0.15;
/// It swings back to the side in this time, and shows the same file until it is there, s (`SWING_MS` in
/// the dashboard's files.rs).
const BACK_S: f64 = 0.35;
/// The large picture is read once the laser stays on a file, s.
const LARGE_S: f64 = 0.12;
/// Pictures are dropped once the page no longer shows them, s.
const LINGER_S: f64 = 1.0;
/// The same for a result that a newer one has taken the place of: many of them come while one pulls.
const MADE_S: f64 = 0.2;
/// Folders that can be gone back to.
const HISTORY: usize = 60;

/// Who shows a file in the large preview. The first one wins.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PreviewOwner {
    /// The file that the sort gun has loaded.
    Gun,
    /// The one under a laser on the page, or in an open folder in the room.
    Browser,
}

/// Something for the large preview that is no file yet: what the crop gizmo in use would write. Files
/// go before it.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Made {
    pub name: String,
    pub pixels: String,
    pub format: &'static str,
    /// Image id and size, px; none: it is on its way.
    pub image: Option<Shot>,
}

/// What a laser is on, on the page.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum On {
    /// By its place in the list.
    Item(usize),
    Crumb(usize),
    Place(usize),
    /// Anywhere else.
    Shown,
}

impl On {
    /// From the id of an object that the page offers: `files:i:<generation>:<n>`, or `c` and `p` with
    /// the number of the visit. Anything old means the page itself.
    fn parse(id: Option<&str>, generation: u64, visit: u64) -> Self {
        let parse = || {
            let mut parts = id?.strip_prefix("files:")?.split(':');
            let (kind, of, n) = (parts.next()?, parts.next()?.parse::<u64>().ok()?, parts.next()?.parse::<usize>().ok()?);
            match kind {
                "i" if of == generation => Some(On::Item(n)),
                "c" if of == visit => Some(On::Crumb(n)),
                "p" if of == visit => Some(On::Place(n)),
                _ => None,
            }
        };
        parse().unwrap_or(On::Shown)
    }

    fn name(self) -> String {
        match self {
            On::Item(n) => format!("i{n}"),
            On::Crumb(n) => format!("c{n}"),
            On::Place(n) => format!("p{n}"),
            On::Shown => "shown".into(),
        }
    }
}

#[derive(Clone, Copy, Debug)]
struct Spot {
    on: On,
    /// On the page, px.
    px: (f32, f32),
    at: Vec3,
    rot: Quat,
}

/// The trigger is held on a file.
struct Press {
    hand: usize,
    entry: Entry,
    px: (f32, f32),
    at: Vec3,
    rot: Quat,
    since: f64,
}

struct Row {
    entry: Entry,
    /// None for a folder.
    bytes: Option<u64>,
    changed: Option<SystemTime>,
    picture: Picture,
}

/// Folders first, and in each group the one that changed last first.
fn sort(rows: &mut [Row]) {
    rows.sort_by_cached_key(|r| (r.entry.kind != Kind::Folder, Reverse(r.changed), r.entry.name.to_lowercase()));
}

/// Without hidden files. Not for a frame loop.
fn read(folder: &Path) -> Result<Vec<Row>, &'static str> {
    let why = |e: std::io::Error| match e.kind() {
        std::io::ErrorKind::NotFound | std::io::ErrorKind::NotADirectory => "This folder is no longer there",
        std::io::ErrorKind::PermissionDenied => "You may not look into this folder",
        _ => "This folder can't be read",
    };
    let mut rows: Vec<Row> = std::fs::read_dir(folder)
        .map_err(why)?
        .flatten()
        .filter_map(|e| {
            let (path, name) = (e.path(), e.file_name().to_string_lossy().into_owned());
            if name.starts_with('.') {
                return None;
            }
            // What a link leads to; of a broken one, the link.
            let meta = std::fs::metadata(&path).or_else(|_| e.metadata()).ok();
            let folder = meta.as_ref().is_some_and(|m| m.is_dir());
            let kind = if folder { Kind::Folder } else { Kind::of(&preview::extension(&path)) };
            Some(Row {
                bytes: meta.as_ref().filter(|m| m.is_file()).map(|m| m.len()),
                changed: meta.and_then(|m| m.modified().ok()),
                entry: Entry { path, name, kind },
                picture: Picture::None,
            })
        })
        .collect();
    sort(&mut rows);
    Ok(rows)
}

/// Tells when something in the folder changes, for as long as it is kept.
fn watch(folder: &Path, changed: Arc<AtomicBool>) -> Option<notify::RecommendedWatcher> {
    use notify::{EventKind, RecursiveMode, Watcher};
    let mut watcher = notify::recommended_watcher(move |e: notify::Result<notify::Event>| {
        // Reading it is an event, too.
        if e.is_ok_and(|e| matches!(e.kind, EventKind::Create(_) | EventKind::Modify(_) | EventKind::Remove(_))) {
            changed.store(true, Ordering::Relaxed);
        }
    })
    .ok()?;
    watcher.watch(folder, RecursiveMode::NonRecursive).ok()?;
    Some(watcher)
}

/// A shortcut.
#[derive(Clone, Debug, PartialEq)]
struct Place {
    name: &'static str,
    icon: &'static str,
    path: PathBuf,
}

/// The usual folders in the home folder that are there, and last the root of the file system. Not for a frame loop.
fn places(env: &dyn Fn(&str) -> Option<String>) -> Vec<Place> {
    let Some(home) = env("HOME").map(PathBuf::from).filter(|h| h.is_absolute()) else { return Vec::new() };
    let mut out = vec![Place { name: "Home", icon: "icon:home", path: home.clone() }];
    for (key, name, icon) in [
        ("DESKTOP", "Desktop", "icon:desktop"),
        ("DOCUMENTS", "Documents", "file:document"),
        ("DOWNLOAD", "Downloads", "file:download"),
        ("MUSIC", "Music", "file:audio"),
        ("PICTURES", "Pictures", "file:image"),
        ("VIDEOS", "Videos", "file:video"),
    ] {
        let Ok(path) = crate::screenshot::user_dir(env, &format!("XDG_{key}_DIR"), name) else { continue };
        if path != home && path.is_dir() {
            out.push(Place { name, icon, path });
        }
    }
    out.push(Place { name: "Root", icon: "file:disk", path: "/".into() });
    out
}

/// The colour of a filled folder: grey, and one of its own for each of the usual folders. Music,
/// pictures and videos have that of their files.
fn folder_color(path: &Path, places: &[Place]) -> Rgba {
    match places.iter().find(|p| p.path == path).map(|p| p.name) {
        Some("Home") => return Rgba::new(111, 168, 245, 255),
        Some("Desktop") => return Rgba::new(98, 205, 221, 255),
        Some("Documents") => return Rgba::new(210, 166, 121, 255),
        Some("Downloads") => return Rgba::new(156, 203, 107, 255),
        Some("Music") => return Kind::Audio.color(),
        Some("Pictures") => return Kind::Image.color(),
        Some("Videos") => return Kind::Video.color(),
        _ => {}
    }
    match path.to_str() {
        Some("/home") => Rgba::new(127, 134, 240, 255),
        Some("/media") => Rgba::new(216, 210, 122, 255),
        Some("/mnt") => Rgba::new(229, 143, 216, 255),
        _ => Rgba::new(150, 147, 158, 255),
    }
}

/// The folders on the way to `folder`: from the home folder if it is in there, else from the top.
fn crumbs(folder: &Path, home: Option<&Path>) -> Vec<(String, PathBuf)> {
    let home = home.filter(|h| folder.starts_with(h));
    let mut out: Vec<(String, PathBuf)> = folder
        .ancestors()
        .take_while(|p| home.is_none_or(|h| p.starts_with(h)))
        .map(|p| {
            let name = if home == Some(p) { "Home".into() } else { p.file_name().map_or("Computer".into(), |n| n.to_string_lossy().into_owned()) };
            (name, p.to_path_buf())
        })
        .collect();
    out.reverse();
    out
}

/// "3 Dec 2026", in local time; with `time` also that.
fn date(t: SystemTime, time: bool) -> String {
    const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
    let s = match t.duration_since(SystemTime::UNIX_EPOCH) {
        Ok(d) => d.as_secs() as libc::time_t,
        Err(e) => -(e.duration().as_secs() as libc::time_t),
    };
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    // SAFETY: both point to values that outlive the call.
    if unsafe { libc::localtime_r(&s, &mut tm) }.is_null() {
        return String::new();
    }
    let day = format!("{} {} {}", tm.tm_mday, MONTHS[tm.tm_mon.clamp(0, 11) as usize], tm.tm_year + 1900);
    if time { format!("{day}, {:02}:{:02}", tm.tm_hour, tm.tm_min) } else { day }
}

fn hex(color: Rgba) -> String {
    let [r, g, b, _] = color.0;
    format!("#{r:02X}{g:02X}{b:02X}")
}

/// What the threads have found.
enum News {
    Folder { visit: u64, rows: Result<Vec<Row>, &'static str>, watcher: Option<notify::RecommendedWatcher> },
    Places(Vec<Place>),
    /// For the preview of a file that is not on the page.
    About { file: PathBuf, about: preview::About, date: String },
}

type Shot = (String, (u32, u32));

/// The file in the large preview.
struct Large {
    file: PathBuf,
    since: f64,
    about: preview::About,
    date: String,
    small: Option<Shot>,
    full: Option<Shot>,
    asked: bool,
    /// The small picture has been looked for, or it takes too long.
    looked: bool,
    /// What is written in it, for the module, with a number of its own.
    text: Option<(u64, preview::TextPage)>,
    film: Option<Playing>,
    /// In the middle, a document: its pages.
    reader: Option<Reader>,
    /// It can't be played.
    failed: bool,
}

/// What the page is told about a film or a song in the preview. A film's picture is laid over the
/// still one.
#[derive(Clone, Debug, PartialEq)]
struct Playing {
    /// None: only sound.
    size: Option<(u32, u32)>,
    seconds: Option<f64>,
    /// How far it is, in steps that can be seen.
    part: f64,
    /// It is not paused.
    runs: bool,
}

/// A picture that takes longer than this gives way to the icon, s.
const LOOK_S: f64 = 0.25;

/// Steps of the line that shows how far a film is, and how often it moves, s.
const LINE: f64 = 280.0;
const LINE_S: f64 = 0.25;

/// Where the user was, and the first file that was in view.
type Stop = (PathBuf, usize);

pub(super) struct Browser {
    /// The page is there.
    open: bool,
    /// The dashboard is to be asked to open the page.
    called: bool,
    folder: PathBuf,
    home: Option<PathBuf>,
    places: Vec<Place>,
    crumbs: Vec<(String, PathBuf)>,
    back: Vec<Stop>,
    forward: Vec<Stop>,
    rows: Vec<Row>,
    problem: Option<&'static str>,
    /// Has not been read since the user came here.
    unread: bool,
    /// Counts the lists, so that a place in an old one means nothing.
    generation: u64,
    /// Counts the folders that were gone to.
    visit: u64,
    /// The file the page is to begin with.
    start: usize,
    /// What the page has in view.
    window: Range<usize>,
    /// When reading began, or last ended; and when the folder was seen to change.
    reading: Option<f64>,
    read_at: f64,
    stale: Option<f64>,
    changed: Arc<AtomicBool>,
    watcher: Option<notify::RecommendedWatcher>,
    tx: mpsc::Sender<News>,
    rx: mpsc::Receiver<News>,
    loader: Loader,
    /// Another one, as it must not wait for the small pictures.
    large_loader: Loader,
    /// So many texts were in the large preview, and the module has yet to get the one that is.
    pages: u64,
    told_parts: usize,
    revealed: f64,
    spots: [Option<Spot>; 2],
    /// A laser is on the drawer of gizmos.
    on_drawer: bool,
    press: Option<Press>,
    /// The file whose preview is in the middle, and one whose preview is on its way back until then.
    selected: Option<PathBuf>,
    returning: Option<(PathBuf, f64)>,
    /// Since then.
    selected_at: f64,
    /// When a click did that: a second one soon after belongs to it.
    clicked_at: f64,
    /// It has been pushed into the page or behind it, which is gone until it goes back.
    behind: bool,
    /// Radius that the dashboard is bent on, m; 0: it is flat.
    curve: f32,
    /// What a drop would go to, and files that have an object in the room, as the page shows them.
    aimed: Option<(On, Action)>,
    out: Vec<PathBuf>,
    dragged: Option<PathBuf>,
    /// A laser is on this file in an open folder in the room.
    in_folder: Option<PathBuf>,
    /// When a click last opened a folder.
    entered: f64,
    /// Hands with a file, whose lasers look at nothing, and one that leaves the page to the other.
    carrying: [bool; 2],
    wanted: [Option<PathBuf>; 2],
    /// Wanted, and in the preview.
    result: Option<Made>,
    /// The wire of an input is out: it may go to any file and folder here, so that nothing made
    /// covers them.
    wired: bool,
    made: Option<Made>,
    /// Nobody has wanted a preview since then.
    unwanted: f64,
    large: Option<Large>,
    /// The pages where the user was in documents, for as long as Halcyon runs.
    marks: HashMap<PathBuf, usize>,
    /// Two pages at a time, in every document.
    two_pages: bool,
    film: Hover,
    /// The dashboard can be seen. Without it there is no preview, whoever wants one.
    seen: bool,
    /// An object in the space can be heard.
    quiet: bool,
    /// The page, and the preview, are to be told.
    news: [bool; 2],
    old: Vec<(f64, String)>,
}

impl Browser {
    pub(super) fn set_media_volume(&mut self, level: f32) {
        self.film.set_volume(level);
    }

    pub fn new() -> Self {
        let (tx, rx) = mpsc::channel();
        let home = std::env::var_os("HOME").map(PathBuf::from).filter(|h| h.is_absolute());
        Self {
            open: false,
            called: false,
            folder: PathBuf::new(),
            home,
            places: Vec::new(),
            crumbs: Vec::new(),
            back: Vec::new(),
            forward: Vec::new(),
            rows: Vec::new(),
            problem: None,
            unread: true,
            generation: 0,
            visit: 0,
            start: 0,
            window: 0..0,
            reading: None,
            read_at: f64::NEG_INFINITY,
            stale: None,
            changed: Arc::default(),
            watcher: None,
            tx,
            rx,
            loader: Loader::spawn(),
            large_loader: Loader::spawn(),
            pages: 0,
            told_parts: 0,
            revealed: 0.0,
            spots: [None; 2],
            on_drawer: false,
            press: None,
            selected: None,
            returning: None,
            selected_at: f64::NEG_INFINITY,
            clicked_at: f64::NEG_INFINITY,
            behind: false,
            curve: 0.0,
            aimed: None,
            out: Vec::new(),
            dragged: None,
            in_folder: None,
            entered: f64::NEG_INFINITY,
            carrying: [false; 2],
            wanted: [None, None],
            result: None,
            wired: false,
            made: None,
            unwanted: 0.0,
            large: None,
            marks: HashMap::new(),
            two_pages: false,
            film: Hover::default(),
            seen: true,
            quiet: false,
            news: [true, true],
            old: Vec::new(),
        }
    }

    fn thread(&self, work: impl FnOnce() -> News + Send + 'static) {
        let tx = self.tx.clone();
        let work = move || drop(tx.send(work()));
        if let Err(e) = std::thread::Builder::new().name("file-manager".into()).spawn(work) {
            log::warn!("[files] no thread: {e}");
        }
    }

    /// Reads the shown folder, and watches it from before that on.
    fn read(&mut self, now: f64) {
        (self.reading, self.stale) = (Some(now), None);
        let (folder, visit, fresh) = (self.folder.clone(), self.visit, self.watcher.is_none());
        self.changed.store(false, Ordering::Relaxed);
        let changed = self.changed.clone();
        self.thread(move || {
            let watcher = if fresh { watch(&folder, changed) } else { None };
            News::Folder { visit, rows: read(&folder), watcher }
        });
    }

    fn forget_pictures(&mut self, now: f64) {
        let ids = self.rows.iter_mut().filter_map(|r| match std::mem::replace(&mut r.picture, Picture::None) {
            Picture::Ready { id, .. } => Some((now, id)),
            _ => None,
        });
        self.old.extend(ids);
        self.loader.want(PAGE, Vec::new());
    }

    fn select(&mut self, file: PathBuf, now: f64) {
        self.selected_at = now;
        (self.selected, self.returning, self.news) = (Some(file), None, [true; 2]);
    }

    /// The file before or after the selected one in the list: folders are not among them.
    fn beside(&self, back: bool) -> Option<&Path> {
        self.neighbor(back, false)
    }

    fn neighbor(&self, back: bool, videos_only: bool) -> Option<&Path> {
        let on = self.selected.as_ref()?;
        let mut files = self.rows.iter()
            .filter(|r| if videos_only { r.entry.kind == Kind::Video } else { r.entry.kind != Kind::Folder })
            .map(|r| r.entry.path.as_path());
        if back { files.take_while(|p| *p != on).last() } else { files.find(|p| *p == on).and_then(|_| files.next()) }
    }

    fn unselect(&mut self, now: f64) {
        self.behind = false;
        if let Some(file) = self.selected.take() {
            (self.returning, self.news) = (Some((file, now + BACK_S)), [true; 2]);
        }
    }

    /// Goes to a folder; where it was before is for the caller to note.
    fn show(&mut self, folder: PathBuf, start: usize, now: f64) {
        self.unselect(now);
        self.forget_pictures(now);
        self.crumbs = crumbs(&folder, self.home.as_deref());
        (self.folder, self.start, self.window) = (folder, start, start..start + FIRST);
        (self.problem, self.unread, self.watcher) = (None, true, None);
        // A flag of its own, as the old watcher may still have something to say.
        self.changed = Arc::default();
        self.rows.clear();
        self.visit += 1;
        self.generation += 1;
        self.news[0] = true;
        self.read(now);
    }

    fn go(&mut self, folder: PathBuf, now: f64) {
        if folder == self.folder {
            return;
        }
        let was = (self.folder.clone(), self.window.start);
        if self.back.len() >= HISTORY {
            self.back.remove(0);
        }
        self.back.push(was);
        self.forward.clear();
        self.show(folder, 0, now);
    }

    /// Shows this folder, and has the dashboard open the page if it is not there.
    pub(super) fn visit(&mut self, folder: PathBuf, now: f64) {
        if self.open {
            self.go(folder, now);
        } else if folder != self.folder {
            if !self.folder.as_os_str().is_empty() {
                self.back.push((std::mem::replace(&mut self.folder, folder), 0));
                self.forward.clear();
            } else {
                self.folder = folder;
            }
        }
        self.called = true;
    }

    /// Of a folder that is on show.
    pub(super) fn visit_here(&mut self, folder: PathBuf, now: f64) {
        self.go(folder, now);
    }

    /// This name, or with a number behind it if something here has it.
    fn free_name(&self, name: &str) -> String {
        let taken = |n: &str| self.rows.iter().any(|r| r.entry.name == n);
        (1..).map(|i| if i == 1 { name.to_string() } else { format!("{name} {i}") }).find(|n| !taken(n)).unwrap()
    }

    fn step(&mut self, back: bool, now: f64) {
        let was = (self.folder.clone(), self.window.start);
        let (from, to) = if back { (&mut self.back, &mut self.forward) } else { (&mut self.forward, &mut self.back) };
        if let Some((folder, start)) = from.pop() {
            to.push(was);
            self.show(folder, start, now);
        }
    }

    /// The page came or went. The folder stays for the next time.
    fn set_open(&mut self, open: bool, now: f64) {
        if open == self.open {
            return;
        }
        self.open = open;
        if !open {
            self.forget_pictures(now);
            self.unselect(now);
            self.returning = None;
            (self.watcher, self.press, self.spots) = (None, None, [None; 2]);
            self.rows.clear();
            return;
        }
        self.thread(|| News::Places(places(&|k| std::env::var(k).ok())));
        let folder = if self.folder.as_os_str().is_empty() { self.home.clone().unwrap_or_else(|| "/".into()) } else { self.folder.clone() };
        self.show(folder, 0, now);
    }

    fn take_rows(&mut self, rows: Result<Vec<Row>, &'static str>, now: f64) {
        let (mut new, problem) = match rows {
            Ok(rows) => (rows, None),
            Err(why) => (Vec::new(), Some(why)),
        };
        let first = std::mem::take(&mut self.unread);
        let same = |a: &Row, b: &Row| a.entry == b.entry && a.bytes == b.bytes && a.changed == b.changed;
        if !first && problem == self.problem && new.len() == self.rows.len() && new.iter().zip(&self.rows).all(|(a, b)| same(a, b)) {
            return;
        }
        // Pictures of files that have not changed stay.
        let on = |rows: &[Row]| self.selected.as_ref().and_then(|s| rows.iter().find(|r| r.entry.path == *s)).map(|r| (r.bytes, r.changed));
        if on(&self.rows) != on(&new) {
            // Another file under its name: it is opened anew, at the same page.
            self.close_reader(now);
        }
        let mut had: HashMap<PathBuf, Row> = std::mem::take(&mut self.rows).into_iter().map(|r| (r.entry.path.clone(), r)).collect();
        for r in &mut new {
            if let Some(old) = had.get_mut(&r.entry.path).filter(|o| o.changed == r.changed) {
                r.picture = std::mem::replace(&mut old.picture, Picture::None);
            }
        }
        self.old.extend(had.into_values().filter_map(|r| if let Picture::Ready { id, .. } = r.picture { Some((now, id)) } else { None }));
        (self.rows, self.problem) = (new, problem);
        if self.selected.as_ref().is_some_and(|s| !self.rows.iter().any(|r| r.entry.path == *s)) {
            self.unselect(now);
            self.returning = None;
        }
        self.generation += 1;
        self.news[0] = true;
        self.want();
    }

    /// Asks for the pictures in view, and forgets those far away.
    fn want(&mut self) {
        let end = self.rows.len();
        let view = self.window.start.min(end)..self.window.end.min(end);
        let wanted = view.clone().filter(|i| self.rows[*i].picture == Picture::None && self.rows[*i].entry.kind.has_picture());
        self.loader.want(PAGE, wanted.map(|i| (i, self.rows[i].entry.path.clone())).collect());
        let keep = view.start.saturating_sub(KEEP)..view.end + KEEP;
        for (_, r) in self.rows.iter_mut().enumerate().filter(|(i, _)| !keep.contains(i)) {
            if let Picture::Ready { id, .. } = std::mem::replace(&mut r.picture, Picture::None) {
                self.old.push((self.read_at, id));
            }
        }
    }

    /// Once per frame.
    fn frame(&mut self, icons: &Icons, stores: &Stores, now: f64) {
        for news in self.rx.try_iter().collect::<Vec<_>>() {
            match news {
                News::Folder { visit, rows, watcher } if visit == self.visit && self.open => {
                    self.watcher = watcher.or(self.watcher.take());
                    (self.reading, self.read_at) = (None, now);
                    self.take_rows(rows, now);
                }
                News::Places(p) => {
                    self.news[0] |= p != self.places;
                    self.places = p;
                }
                News::About { file, about, date } => {
                    if let Some(l) = self.large.as_mut().filter(|l| l.file == file) {
                        (l.about, l.date) = (about, date);
                        self.news[1] = true;
                    }
                }
                _ => {}
            }
        }
        if self.open {
            if self.changed.swap(false, Ordering::Relaxed) {
                self.stale.get_or_insert(now);
            }
            if self.reading.is_none() && self.stale.is_some_and(|t| now - t >= SETTLE_S) && now - self.read_at >= AGAIN_S {
                self.read(now);
            }
            self.news[0] |= self.unread && self.reading.is_some_and(|t| now - t >= SLOW_S && now - t < SLOW_S + 0.1);
        }
        for (_, path, what, found) in self.loader.ready().collect::<Vec<_>>() {
            let What::Entry(i) = what else { continue };
            let Some(r) = self.rows.get_mut(i).filter(|r| r.entry.path == path && r.picture == Picture::None) else { continue };
            r.picture = match found {
                Found::Picture { picture, size } => Picture::Ready { id: icons.add_picture(picture), size, shown: false },
                _ => Picture::Failed,
            };
        }
        if now - self.revealed >= REVEAL_S {
            let end = self.rows.len();
            let view = self.window.start.min(end)..self.window.end.min(end);
            let hidden = self.rows[view].iter_mut().filter_map(|r| if let Picture::Ready { shown, .. } = &mut r.picture { Some(shown).filter(|s| !**s) } else { None });
            for shown in hidden.take(REVEAL) {
                (*shown, self.revealed, self.news[0]) = (true, now, true);
            }
        }
        self.frame_large(icons, stores, now);
        self.old.retain(|(t, id)| {
            let keep = now - t < LINGER_S;
            if !keep {
                icons.drop_cover(id);
            }
            keep
        });
    }

    fn frame_large(&mut self, icons: &Icons, stores: &Stores, now: f64) {
        let on = |s: &Option<Spot>| if let Some(Spot { on: On::Item(i), .. }) = s { self.rows.get(*i).filter(|r| r.entry.kind != Kind::Folder).map(|r| r.entry.path.clone()) } else { None };
        // What is dragged stays, whatever it is dragged over.
        let hovered = self.dragged.clone().or_else(|| self.spots.iter().zip(self.carrying).filter(|(_, carrying)| !carrying).find_map(|(s, _)| on(s))).or_else(|| self.in_folder.clone());
        self.wanted[PreviewOwner::Browser as usize] = hovered;
        // Nobody's preview is in front of a drawer that is being used.
        let free = self.seen && (!self.on_drawer || self.dragged.is_some());
        self.returning.take_if(|r| now >= r.1);
        let held = self.selected.as_ref().or(self.returning.as_ref().map(|r| &r.0)).filter(|_| self.seen).cloned();
        let want = held.as_ref().or(self.wanted.iter().flatten().next().filter(|_| free)).cloned();
        self.film.step(want.as_deref().filter(|f| matches!(preview::kind(f), Kind::Video | Kind::Audio)), now, self.quiet, stores);
        self.film.hold(self.selected.is_some() && self.selected == want);
        let files = want.is_some();
        match want {
            Some(file) => {
                self.unwanted = now;
                if self.large.as_ref().is_none_or(|l| l.file != file) {
                    self.end_large(now);
                    self.begin_large(file, now);
                }
            }
            None if self.large.is_some() && now - self.unwanted > BETWEEN_S => self.end_large(now),
            None => {}
        }
        let made = self.result.as_ref().filter(|_| free && !files && self.large.is_none() && !(self.open && self.wired));
        if self.made.as_ref() != made {
            (self.made, self.news[1]) = (made.cloned(), true);
        }
        for (_, path, what, found) in self.large_loader.ready().collect::<Vec<_>>() {
            let Some(l) = self.large.as_mut().filter(|l| l.file == path) else { continue };
            if what == What::Page {
                if let Found::Text(page) = found {
                    self.pages += 1;
                    (l.text, l.looked) = (Some((self.pages, page)), true);
                    (self.news[1], self.told_parts) = (true, 0);
                } else if !l.about.kind.has_picture() {
                    (l.looked, self.news[1]) = (true, true);
                }
                continue;
            }
            l.looked = true;
            self.news[1] = true;
            let Found::Picture { picture, size } = found else { continue };
            let new = Some((icons.add_picture(picture), size));
            let was = if what == What::Full { std::mem::replace(&mut l.full, new) } else { std::mem::replace(&mut l.small, new) };
            self.old.extend(was.map(|w| (now, w.0)));
        }
        if let Some(l) = self.large.as_mut().filter(|l| !l.looked && now - l.since >= LOOK_S) {
            l.looked = true;
            self.news[1] = true;
        }
        if let Some(l) = self.large.as_mut().filter(|l| !l.asked && now - l.since >= LARGE_S && l.about.kind.has_picture()) {
            l.asked = true;
            self.large_loader.ask(PAGE, &l.file, What::Full);
        }
        let shown = self.large.as_ref().filter(|l| held.as_ref() == Some(&l.file)).map(|l| (l.file.clone(), now - l.since.max(self.selected_at) >= LARGE_S));
        match shown {
            Some((file, rests)) if rests && self.selected.is_some() && reader::reads(&file) => {
                let at = self.marks.get(&file).copied().unwrap_or(0);
                self.large.as_mut().unwrap().reader.get_or_insert_with(|| Reader::open(&file, at, self.two_pages));
            }
            Some(_) => {}
            // It is at the side again.
            None => self.close_reader(now),
        }
        if let Some(r) = self.large.as_mut().and_then(|l| l.reader.as_mut()) {
            let mut old = Vec::new();
            self.news[1] |= r.frame(icons, &mut old);
            self.old.extend(old.into_iter().map(|id| (now, id)));
        }
        if let Some(l) = &mut self.large {
            let playing = self.film.plays().then(|| {
                let seconds = self.film.length();
                let step = seconds.map_or(1.0, |s| LINE_S / s).max(1.0 / LINE);
                Playing { size: self.film.shown().map(|s| s.size), seconds, part: (self.film.part() / step).floor() * step, runs: self.film.wanted() }
            });
            if l.film != playing || l.failed != self.film.failed() {
                (l.film, l.failed) = (playing, self.film.failed());
                self.news[1] = true;
            }
        }
    }

    fn begin_large(&mut self, file: PathBuf, now: f64) {
        let mut about = preview::at_first(std::slice::from_ref(&file), None);
        let mut day = String::new();
        if let Some(r) = self.rows.iter().find(|r| r.entry.path == file) {
            about.size = r.bytes.map(preview::human).unwrap_or_default();
            day = r.changed.map(|t| date(t, true)).unwrap_or_default();
        } else {
            let file = file.clone();
            self.thread(move || {
                let day = std::fs::metadata(&file).and_then(|m| m.modified()).map(|t| date(t, true)).unwrap_or_default();
                News::About { about: preview::about(std::slice::from_ref(&file)), date: day, file }
            });
        }
        if matches!(about.kind, Kind::Document | Kind::Code) && !reader::reads(&file) {
            self.large_loader.ask(PAGE, &file, What::Page);
        }
        if about.kind.has_picture() {
            self.large_loader.ask(PAGE, &file, What::Small);
        }
        self.large = Some(Large { file, since: now, about, date: day, small: None, full: None, asked: false, looked: false, text: None, film: None, reader: None, failed: false });
        self.news[1] = true;
    }

    fn close_reader(&mut self, now: f64) {
        if let Some((file, r)) = self.large.as_mut().and_then(|l| Some((l.file.clone(), l.reader.take()?))) {
            self.old.extend(r.images().map(|id| (now, id)));
            self.marks.insert(file, r.at());
            self.news[1] = true;
        }
    }

    fn end_large(&mut self, now: f64) {
        self.close_reader(now);
        if let Some(l) = self.large.take() {
            self.large_loader.forget(PAGE);
            self.old.extend(l.small.into_iter().chain(l.full).map(|p| (now, p.0)));
            self.news[1] = true;
        }
    }

    pub(super) fn show_made(&mut self, made: Option<Made>) {
        self.result = made;
    }

    /// It is what the preview shows.
    pub(super) fn shows_made(&self) -> bool {
        self.made.is_some()
    }

    /// An image that the preview showed until now.
    pub(super) fn retire(&mut self, id: String, now: f64) {
        self.old.push((now - LINGER_S + MADE_S, id));
    }

    fn message(&self, now: f64) -> &'static str {
        match self.problem {
            Some(why) => why,
            None if self.unread => if self.reading.is_some_and(|t| now - t >= SLOW_S) { "Reading the folder…" } else { "" },
            None if self.rows.is_empty() => "This folder is empty",
            None => "",
        }
    }

    fn page_json(&self, now: f64) -> Json {
        let end = self.rows.len();
        let view = self.window.start.min(end)..self.window.end.min(end);
        let items: Vec<Json> = self.rows[view.clone()].iter().map(|r| {
            let image = if let Picture::Ready { id, shown: true, .. } = &r.picture { Some(id) } else { None };
            let sub = r.bytes.map(preview::human).or_else(|| r.changed.map(|t| date(t, false))).unwrap_or_default();
            let folder = r.entry.kind == Kind::Folder;
            let (icon, tint) = if folder { (FULL_FOLDER, folder_color(&r.entry.path, &self.places)) } else { (r.entry.kind.icon(), r.entry.kind.color()) };
            json!({
                "name": r.entry.name, "sub": sub, "folder": folder, "icon": icon, "tint": hex(tint),
                "image": image, "out": self.out.contains(&r.entry.path), "selected": self.selected.as_ref() == Some(&r.entry.path),
            })
        }).collect();
        json!({
            "gen": self.generation, "visit": self.visit, "start": self.start,
            "crumbs": self.crumbs.iter().map(|c| &c.0).collect::<Vec<_>>(),
            "places": self.places.iter().map(|p| json!({ "name": p.name, "icon": p.icon })).collect::<Vec<_>>(),
            "place": self.places.iter().position(|p| p.path == self.folder),
            "back": !self.back.is_empty(), "forward": !self.forward.is_empty(),
            "total": self.rows.len(), "folders": self.rows.iter().take_while(|r| r.entry.kind == Kind::Folder).count(),
            "first": view.start, "items": items, "message": self.message(now),
            "target": self.aimed.map(|(on, _)| on.name()), "moves": self.aimed.is_none_or(|a| a.1 == Action::Move),
        })
    }

    /// The still picture of the file in the preview.
    fn still(&self) -> Option<Shot> {
        let l = self.large.as_ref()?;
        let own = || self.rows.iter().find(|r| r.entry.path == l.file).and_then(|r| if let Picture::Ready { id, size, .. } = &r.picture { Some((id.clone(), *size)) } else { None });
        l.reader.as_ref().and_then(|r| r.shown().into_iter().next()).or_else(|| l.full.clone()).or_else(|| l.small.clone()).or_else(own)
    }

    /// What marks the place of the picture on the panel. A film without a still one takes the
    /// file's icon for it.
    fn mark(&self) -> Option<Shot> {
        let l = self.large.as_ref()?;
        self.still().or_else(|| Some((l.about.kind.icon().into(), l.film.as_ref()?.size?)))
    }

    fn large_json(&self) -> Json {
        if let Some(m) = &self.made {
            return json!({
                "name": m.name, "label": m.pixels, "size": m.format, "icon": Kind::Image.icon(), "tint": hex(Kind::Image.color()),
                "image": m.image.as_ref().map(|(id, (w, h))| json!({ "id": id, "w": w, "h": h })), "pending": m.image.is_none(),
            });
        }
        let Some(l) = &self.large else { return json!({}) };
        // Nothing may look out from behind the film, and the place is that of the film: a still picture can
        // have another shape.
        let other = l.film.as_ref().and_then(|f| f.size).filter(|size| self.still().is_none_or(|(_, s)| {
            let shape = |s: (u32, u32)| s.0 as f32 / s.1.max(1) as f32;
            (shape(s) / shape(*size) - 1.0).abs() > 0.02
        }));
        let hidden = other.is_some();
        let center = self.selected.as_ref() == Some(&l.file);
        let opens = center && reader::reads(&l.file) && l.reader.as_ref().is_none_or(|r| !r.ready());
        json!({
            "name": l.about.name, "label": l.about.label, "size": l.about.size, "date": l.date,
            "icon": l.about.kind.icon(), "tint": hex(l.about.kind.color()),
            "text": l.text.as_ref().map(|t| t.0),
            "image": self.mark().filter(|_| l.text.is_none()).map(|(id, still)| (id, other.unwrap_or(still))).map(|(id, (w, h))| json!({ "id": id, "w": w, "h": h, "hidden": hidden })),
            "center": center, "curve": self.curve,
            "reads": l.reader.as_ref().map(Reader::says), "two": l.reader.as_ref().and_then(Reader::two),
            "pages": l.reader.as_ref().map(Reader::shown).unwrap_or_default().into_iter().map(|(id, (w, h))| json!({ "id": id, "w": w, "h": h })).collect::<Vec<_>>(),
            "previous": self.beside(true).is_some(), "next": self.beside(false).is_some(),
            "seconds": l.film.as_ref().and_then(|f| f.seconds), "runs": l.film.as_ref().is_none_or(|f| f.runs),
            "film": matches!(l.about.kind, Kind::Video | Kind::Audio), "part": l.film.as_ref().map_or_else(|| l.reader.as_ref().map_or(0.0, |r| f64::from(r.part())), |f| f.part),
            // Empty: it will never be known.
            "length": l.film.as_ref().map(|f| f.seconds.map(super::look::player::time).unwrap_or_default()).or_else(|| l.failed.then(String::new)),
            "pending": (opens || !l.looked && (l.about.kind.has_picture() || l.about.kind == Kind::Code)) && self.mark().is_none(),
        })
    }

    /// The folder that a spot means.
    fn folder_at(&self, on: On) -> Option<&Path> {
        match on {
            On::Item(i) => match self.rows.get(i) {
                Some(r) if r.entry.kind == Kind::Folder => Some(r.entry.path.as_path()),
                _ => Some(self.folder.as_path()),
            },
            On::Crumb(i) => self.crumbs.get(i).map(|c| c.1.as_path()),
            On::Place(i) => self.places.get(i).map(|p| p.path.as_path()),
            On::Shown => Some(self.folder.as_path()),
        }
        // Nothing goes into a folder that can't be read.
        .filter(|f| *f != self.folder || self.problem.is_none())
    }

    pub(super) fn touch(&mut self) {
        self.changed.store(true, Ordering::Relaxed);
    }

    /// The shown folder, or one it is in, has another path.
    pub(super) fn now_at(&mut self, from: &Path, to: &Path, now: f64) {
        for p in self.back.iter_mut().chain(&mut self.forward).map(|s| &mut s.0) {
            if let Some(new) = follow::rebased(p, from, to) {
                *p = new;
            }
        }
        if let Some(new) = follow::rebased(&self.folder, from, to) {
            if self.open { self.show(new, 0, now) } else { self.folder = new }
        }
    }

    pub(super) fn drop_press(&mut self) {
        (self.press, self.spots) = (None, [None; 2]);
    }
}

impl Files {
    // ---- for the frame loop

    /// Whether the page is there. Before the lasers.
    pub fn show_page(&mut self, open: bool) {
        self.browser.set_open(open, self.now);
        // Nor does the menu of one of its files stay without it.
        if !open && self.menu.as_ref().is_some_and(|m| self.objects.get(&m.0).is_some_and(|o| o.menu_proxy && o.source.as_ref().is_some_and(|s| s.0 == PAGE))) {
            self.close_menu();
        }
        self.browser.spots = [None; 2];
        self.browser.on_drawer = false;
    }

    /// Whether the dashboard can be seen, and the headset is worn.
    pub fn show_large(&mut self, seen: bool) {
        self.browser.seen = seen;
    }

    /// A laser is on the drawer of gizmos, which the large preview would cover.
    pub fn on_drawer(&mut self) {
        self.browser.on_drawer = true;
    }

    /// A hand's laser is on the page here; `object`: the id of what it is on there.
    pub fn on_page(&mut self, hand: usize, object: Option<&str>, px: (f32, f32), at: Vec3, rot: Quat) {
        let b = &mut self.browser;
        // What is behind the preview in the middle can't be meant.
        let object = object.filter(|_| b.selected.is_none());
        b.spots[hand] = b.open.then(|| Spot { on: On::parse(object, b.generation, b.visit), px, at, rot });
    }

    /// Whether what this hand's laser is on lights up there. With both on the page only one does:
    /// the one that was clicked with last.
    /// Nothing does while a preview is in the middle.
    pub fn has_page(&self, hand: usize) -> bool {
        let other = 1 - hand;
        !self.enlarged() && (self.clicked != other || self.browser.spots[other].is_none() || self.carries(other))
    }

    /// Only a selected video stays when the dashboard goes away.
    pub fn centered_video(&self) -> bool {
        self.browser.selected.as_deref().is_some_and(|path| preview::kind(path) == Kind::Video)
    }

    /// The large preview is in the middle, and the page behind it is to be dim.
    pub fn enlarged(&self) -> bool {
        self.browser.selected.is_some()
    }

    /// It is where the page is, or behind that: the page is not to be seen.
    pub fn page_gives_way(&self) -> bool {
        self.enlarged() && self.browser.behind
    }

    /// A click beside the preview in the middle: it goes back. The second one of a double click doesn't
    /// mean that.
    pub fn leave_enlarged(&mut self, hand: usize) {
        if self.now - self.browser.clicked_at >= SECOND_CLICK {
            self.browser.unselect(self.now);
            self.feel.push(Feel::Click(hand));
        }
    }

    /// A thumbstick to the side with the preview in the middle: the file before (left) or after it;
    /// held there it goes on. Back and forward of the right one turn the pages of a document in the
    /// same way.
    /// True: the stick is ours.
    pub(super) fn preview_stick(&mut self, hand: usize, was: (i8, i8), now: (i8, i8), videos_only: bool) -> bool {
        if !self.enlarged() {
            return false;
        }
        let reader = self.browser.large.as_mut().and_then(|l| l.reader.as_mut());
        let (was, now, reader) = match now {
            (0, 0) => return false,
            (0, y) if reader.is_some() && hand == 1 => (was.1, y, reader),
            (0, _) => return false,
            (x, _) => (was.0, x, None),
        };
        if now != was || self.now >= self.repeat[hand] {
            self.repeat[hand] = self.now + REPEAT[usize::from(now == was)];
            if let Some(r) = reader {
                if r.turn(now < 0) {
                    self.browser.news[1] = true;
                    self.feel.push(Feel::Hover(hand));
                }
            } else if let Some(to) = self.browser.neighbor(now < 0, videos_only).map(Path::to_path_buf) {
                self.browser.select(to, self.now);
                self.feel.push(Feel::Hover(hand));
            }
        }
        true
    }

    /// The radius that the dashboard is bent on, m.
    pub fn set_curve(&mut self, radius: f32) {
        if self.browser.curve != radius {
            (self.browser.curve, self.browser.news[1]) = (radius, true);
        }
    }

    /// Once per frame, after the lasers: what is dragged follows, and the page learns what a drop
    /// would do.
    pub fn frame_page(&mut self) {
        self.drag_from_page();
        let aimed = [0, 1].into_iter().find_map(|h| match self.page_input(h) {
            Some((.., on, found)) => found.is_ok().then_some((on, Action::Copy)),
            // On a file it goes into the folder that is shown.
            None => Some((self.browser.spots[h].map(|s| if self.item_on_page(h) == Some(false) { On::Shown } else { s.on })?, self.page_drop(h)?.1)),
        });
        let was = std::mem::replace(&mut self.browser.aimed, aimed);
        if self.browser.aimed != was {
            self.browser.news[0] = true;
        }
        self.browser.carrying = [0, 1].map(|h| self.carries(h) || !self.has_page(h));
        self.browser.wired = self.node.as_ref().is_some_and(|n| matches!(n.node, Node::Input(_)));
        let out: Vec<PathBuf> = self.objects.values().filter(|o| !o.menu_proxy && (o.body.real() || matches!(o.body.state, State::Transient { .. }))).flat_map(|o| o.files.iter().cloned()).collect();
        if self.browser.open && out != self.browser.out {
            self.browser.out = out;
            self.browser.news[0] = true;
        }
        let dragged = self.node.as_ref().and_then(|n| self.objects.get(&n.out?));
        self.browser.dragged = dragged.filter(|o| o.about.kind != Kind::Folder).and_then(|o| o.files.first().cloned());
        self.browser.in_folder = self.file_in_folder();
        self.browser.quiet = self.objects.values().filter_map(|o| o.show.as_ref()).any(|s| s.sounds());
        let (now, b) = (self.now, &mut self.browser);
        b.frame(&self.icons, &self.stage.stores, now);
    }

    /// The file under a laser, or taken hold of, in an open folder in the room.
    fn file_in_folder(&self) -> Option<PathBuf> {
        let held = self.tile_drag.as_ref().map(|d| &d.entry);
        let entry = held.or_else(|| [self.clicked, 1 - self.clicked].into_iter().filter(|h| !self.carries(*h)).find_map(|h| {
            let (id, tile) = self.on_tile[h]?;
            Some(&self.objects.get(&id)?.open_folder()?.files.get(tile)?.entry)
        }))?;
        (entry.kind != Kind::Folder).then(|| entry.path.clone())
    }

    /// The ids of what stands for this file or folder on the page, the best first: itself, then the
    /// way to it. Whether they are in view is for the page to say.
    pub fn on_page_as(&self, path: &Path) -> Vec<String> {
        let b = &self.browser;
        if !b.open {
            return Vec::new();
        }
        let item = b.rows.iter().position(|r| r.entry.path == path).map(|i| format!("files:i:{}:{i}", b.generation));
        let crumb = b.crumbs.iter().rposition(|c| c.1 == path).map(|i| format!("files:c:{}:{i}", b.visit));
        let place = b.places.iter().position(|p| p.path == path).map(|i| format!("files:p:{}:{i}", b.visit));
        [item, crumb, place].into_iter().flatten().collect()
    }

    /// What the dashboard's module is to be told, if that has changed.
    pub fn page_signals(&mut self) -> Vec<(&'static str, String)> {
        let b = &mut self.browser;
        let [page, large] = std::mem::take(&mut b.news);
        let mut out = Vec::new();
        if std::mem::take(&mut b.called) {
            out.push((OPEN_SIGNAL, String::new()));
        }
        if page && b.open {
            out.push((SIGNAL, b.page_json(self.now).to_string()));
        }
        // One part in each frame. At the side only the first one can be seen.
        if let Some((id, text)) = b.large.as_ref().and_then(|l| l.text.as_ref())
            && let Some(part) = text.parts.get(b.told_parts).filter(|_| b.told_parts == 0 || b.selected.is_some())
        {
            let more = if b.told_parts + 1 == text.parts.len() { json!(text.more) } else { Json::Null };
            out.push((TEXT_SIGNAL, format!(r#"{{"id":{id},"part":{},"blocks":{part},"more":{more}}}"#, b.told_parts)));
            b.told_parts += 1;
        }
        if large {
            out.push((PREVIEW_SIGNAL, b.large_json().to_string()));
        }
        out
    }

    /// The module is new and knows nothing yet.
    pub fn retell_page(&mut self) {
        self.browser.news = [true, true];
        self.browser.told_parts = 0;
    }

    /// A call from the module. It only says places in lists: the paths are ours.
    pub fn page_call(&mut self, name: &str, args: &str) -> Result<String, String> {
        #[derive(serde::Deserialize)]
        struct View {
            r#gen: u64,
            first: usize,
            count: usize,
        }
        #[derive(serde::Deserialize)]
        struct Go {
            visit: u64,
            to: String,
        }
        #[derive(serde::Deserialize)]
        struct New {
            visit: u64,
            hand: usize,
        }
        let (now, b) = (self.now, &mut self.browser);
        if !b.open {
            return Err("the page is not open".into());
        }
        match name {
            "files.view" => {
                let v: View = serde_json::from_str(args).map_err(|e| e.to_string())?;
                if v.r#gen != b.generation {
                    return Err("that is an old list".into());
                }
                let first = v.first.min(b.rows.len());
                let window = first..first + v.count.min(MOST);
                if window != b.window {
                    b.window = window;
                    b.news[0] = true;
                    b.want();
                }
            }
            "files.preview" => {
                #[derive(serde::Deserialize)]
                #[serde(rename_all = "lowercase")]
                enum Do {
                    Toggle,
                    Restart,
                    Previous,
                    Next,
                    /// One page of a document, or two side by side.
                    Pages,
                    /// Without a part the bar is let go.
                    Scrub,
                    /// To the side again.
                    Back,
                    Behind,
                }
                #[derive(serde::Deserialize)]
                struct Control {
                    r#do: Do,
                    part: Option<f32>,
                }
                let c: Control = serde_json::from_str(args).map_err(|e| e.to_string())?;
                if b.selected.is_none() {
                    return Err("no preview is in the middle".into());
                }
                match c.r#do {
                    Do::Toggle => b.film.toggle(&self.stage.stores),
                    Do::Restart => b.film.restart(),
                    Do::Scrub => b.film.scrub(c.part),
                    Do::Back if now - b.clicked_at >= SECOND_CLICK => b.unselect(now),
                    Do::Back => {}
                    Do::Behind => b.behind = true,
                    Do::Pages => {
                        b.two_pages = !b.two_pages;
                        if let Some(r) = b.large.as_mut().and_then(|l| l.reader.as_mut()) {
                            r.set_two(b.two_pages);
                        }
                        b.news[1] = true;
                    }
                    Do::Previous | Do::Next => {
                        let to = b.beside(matches!(c.r#do, Do::Previous)).ok_or("there is no other file")?.to_path_buf();
                        b.select(to, now);
                    }
                }
            }
            "files.new" => {
                let n: New = serde_json::from_str(args).map_err(|e| e.to_string())?;
                if n.visit != b.visit {
                    return Err("that is an old page".into());
                }
                let hand = n.hand.min(1);
                let at = b.spots[hand].ok_or("no laser is on the page")?.at;
                let (folder, name) = (b.folder.clone(), b.free_name("New Folder"));
                let at = self.before_page(at);
                self.ask_folder(hand, folder, &name, at);
            }
            "files.go" => {
                let g: Go = serde_json::from_str(args).map_err(|e| e.to_string())?;
                if g.visit != b.visit {
                    return Err("that is an old page".into());
                }
                match g.to.as_str() {
                    "back" => b.step(true, now),
                    "forward" => b.step(false, now),
                    to => {
                        let on = to.split_at_checked(1).and_then(|(kind, n)| match (kind, n.parse().ok()?) {
                            ("c", n) => Some(On::Crumb(n)),
                            ("p", n) => Some(On::Place(n)),
                            _ => None,
                        });
                        let folder = match on.ok_or("no such place")? {
                            On::Crumb(n) => b.crumbs.get(n).map(|c| c.1.clone()),
                            On::Place(n) => b.places.get(n).map(|p| p.path.clone()),
                            _ => None,
                        };
                        b.go(folder.ok_or("no such place")?, now);
                    }
                }
                // It would be made where the user no longer is.
                if self.menu.as_ref().is_some_and(|m| m.1.makes_folder()) {
                    self.close_menu();
                }
            }
            _ => return Err(format!("unknown call {name}")),
        }
        Ok(String::new())
    }

    // ---- for others

    /// The folder that this hand's laser means in the file manager page: the folder under it (a tile,
    /// one on the way to the shown one, a shortcut), else the shown one. None off the page.
    pub fn browser_target(&self, hand: usize) -> Option<PathBuf> {
        let on = self.browser.spots.get(hand)?.as_ref()?.on;
        self.browser.folder_at(on).map(Path::to_path_buf)
    }

    /// For an agent: the file under this hand's laser and the folder on show, or only that folder.
    pub(super) fn on_shown_page(&self, hand: usize) -> Option<crate::agent::sight::Subject> {
        let b = &self.browser;
        let on = b.spots.get(hand)?.as_ref()?.on;
        let item = match on {
            On::Item(i) => b.rows.get(i).map(|r| r.entry.path.clone()),
            On::Shown => None,
            On::Crumb(_) | On::Place(_) => b.folder_at(on).filter(|f| *f != b.folder).map(Path::to_path_buf),
        };
        Some(crate::agent::sight::Subject::Page { folder: b.folder.clone(), item })
    }

    /// Shows a file in the large preview in front of the system icons, or takes it away. The gun's
    /// file wins over the one under the laser.
    pub fn show_preview(&mut self, owner: PreviewOwner, file: Option<PathBuf>) {
        self.browser.wanted[owner as usize] = file;
    }

    /// The film in the large preview, and the image on that panel that it covers.
    pub fn preview_film(&self) -> Option<(String, Shown)> {
        let b = &self.browser;
        b.large.as_ref()?.film.as_ref()?;
        Some((b.mark()?.0, b.film.shown()?))
    }

    /// The preview is out of sight.
    pub fn stop_preview_film(&mut self) {
        self.browser.film.stop();
    }

    // ---- dragging

    /// The trigger went down: true if that was on a file of the page.
    pub(super) fn press_page(&mut self, hand: usize) -> bool {
        // The trigger is for what the hand holds: a shot of the sort gun opens no folder.
        if self.holding(hand) {
            return false;
        }
        let since = self.now;
        let b = &mut self.browser;
        let Some(Spot { on: On::Item(i), px, at, rot }) = b.spots[hand] else { return false };
        if since - b.entered < SECOND_CLICK {
            return false;
        }
        let Some(entry) = b.rows.get(i).map(|r| r.entry.clone()) else { return false };
        b.press = Some(Press { hand, entry, px, at, rot, since });
        true
    }

    /// The laser is on a file of the page, which nothing else is in front of: whether it is a folder.
    pub(super) fn item_on_page(&self, hand: usize) -> Option<bool> {
        let Some(Spot { on: On::Item(i), .. }) = self.browser.spots[hand] else { return None };
        self.browser.rows.get(i).map(|r| r.entry.kind == Kind::Folder)
    }

    /// The same for one that the trigger is held on, and that is not dragged yet.
    pub(super) fn pressed_on_page(&self, hand: usize) -> Option<bool> {
        self.browser.press.as_ref().filter(|p| p.hand == hand).map(|p| p.entry.kind == Kind::Folder)
    }

    /// What the trigger is held on in the page, before it is dragged.
    pub(super) fn take_press(&mut self) -> Option<(PathBuf, Vec3)> {
        self.browser.press.take().map(|p| (p.entry.path, p.at))
    }

    /// Where the menu for this point of the page stands: in front of it, as it is curved.
    fn before_page(&self, at: Vec3) -> Vec3 {
        at + (self.eye - at).normalize_or_zero() * MENU_FRONT
    }

    /// The file or folder that the trigger has been held on since then or longer, and where its menu
    /// stands. The press is over with that.
    pub(super) fn open_held_page_menu(&mut self, since: f64) -> bool {
        let Some(p) = self.browser.press.take_if(|p| p.since <= since) else { return false };
        self.open_page_entry_menu(p.hand, p.entry, p.at, p.rot);
        true
    }

    pub fn open_page_menu(&mut self, hand: usize, object: Option<&str>, at: Vec3, rot: Quat) -> bool {
        let b = &self.browser;
        if !b.open || b.selected.is_some() || self.holding(hand) {
            return false;
        }
        let On::Item(i) = On::parse(object, b.generation, b.visit) else { return false };
        let Some(entry) = b.rows.get(i).map(|row| row.entry.clone()) else { return false };
        self.open_page_entry_menu(hand, entry, at, rot);
        true
    }

    fn open_page_entry_menu(&mut self, hand: usize, entry: Entry, at: Vec3, rot: Quat) {
        self.open_proxy(hand, entry.path, entry.kind, self.before_page(at), PAGE, Some(rot));
    }

    fn drag_from_page(&mut self) {
        if let Some(p) = &self.browser.press {
            let spot = self.browser.spots[p.hand];
            let far = spot.is_none_or(|s| (s.px.0 - p.px.0).hypot(s.px.1 - p.px.1) > DRAG_PX);
            if far {
                let p = self.browser.press.take().unwrap();
                self.lift(p.hand, p.entry.path, p.at);
            }
        }
        // It hangs at the laser's end for as long as that is on the page.
        let Some(n) = self.node.as_mut().filter(|n| n.object == PAGE) else { return };
        let (hand, tip) = (n.hand, self.browser.spots[n.hand].map(|s| s.at));
        let Some(o) = n.out.and_then(|id| self.objects.get_mut(&id)) else { return };
        if let State::Transient { tip: t, .. } = &mut o.body.state {
            *t = tip;
        }
        if tip.is_none() && matches!(n.carry, Carry::Nothing) {
            // From here on it may go into a window.
            let files = o.files.clone();
            let n = self.node.take().unwrap();
            self.node = Some(n.offers());
            if self.open {
                self.arm(files, Action::Copy);
            }
            self.feel.push(Feel::Click(hand));
        }
    }

    fn lift(&mut self, hand: usize, path: PathBuf, at: Vec3) {
        self.armed = None;
        self.end_pull(0.0);
        let out = self.add(vec![path.clone()], at, Some(self.eye), State::Transient { hand, tip: Some(at) }, self.now, Some((PAGE, path)));
        self.node = Some(NodeDrag { out: Some(out), carry: Carry::Nothing, ..NodeDrag::new(hand, PAGE, Node::Copy, self.now) });
        self.feel.push(Feel::Click(hand));
        log::info!("[files] object {out} comes out of the file manager");
    }

    /// The trigger came up without a drag: a folder opens, and the preview of a file comes to the middle.
    /// A file has its menu only when it is held.
    /// False: it was not pressed on the page.
    pub(super) fn click_page(&mut self) -> bool {
        let Some(p) = self.browser.press.take() else { return false };
        if p.entry.kind != Kind::Folder {
            self.browser.select(p.entry.path, self.now);
            self.browser.clicked_at = self.now;
            self.feel.push(Feel::Click(p.hand));
        } else {
            self.browser.go(p.entry.path, self.now);
            self.browser.entered = self.now;
            self.feel.push(Feel::Click(p.hand));
        }
        true
    }

    /// The hand itself has brought this object to the page. That its laser is on the page only counts
    /// once the object has been sent there.
    fn held_at_page(&self, hand: usize, id: u32) -> bool {
        let (Some(o), Some(s)) = (self.objects.get(&id), &self.browser.spots[hand]) else { return false };
        o.body.ahead() <= IN_HAND && o.body.distance(s.at) <= CLOSE
    }

    /// What a hand would let go over the page, and what that does.
    fn page_item(&self, hand: usize) -> Option<(u32, Action)> {
        if self.caught[hand].is_some() || self.meets[hand].is_some() {
            return None;
        }
        if let Some(id) = self.held_by(hand).filter(|_| !self.solo(hand)) {
            return self.held_at_page(hand, id).then_some((id, Action::Move));
        }
        if let Some(s) = &self.handoff.sent[hand] {
            return (s.to == Some(super::Surface::Page)).then_some((s.object, Action::Move));
        }
        if let Some(n) = self.node.as_ref().filter(|n| n.hand == hand) {
            return Some(match n.out {
                Some(id) => (id, Action::Move),
                None => (n.object, if matches!(n.node, Node::Move | Node::Contents) { Action::Move } else { Action::Copy }),
            });
        }
        let pull = self.pull.as_ref().filter(|p| p.hand == hand && p.folder.is_none())?;
        Some((pull.object?, Action::Move))
    }

    /// The object that would go into a folder if the hand let go now, how, and into which. Of a gun
    /// it is what a shot would do.
    pub(super) fn page_drop(&self, hand: usize) -> Option<(u32, Action, PathBuf)> {
        if self.gun_in(hand).is_some() {
            return self.gun_page(hand).map(|(id, moved, folder)| (id, if moved { Action::Move } else { Action::Copy }, folder));
        }
        let folder = self.browser_target(hand)?;
        let (id, action) = self.page_item(hand)?;
        let o = self.objects.get(&id)?;
        let wire = self.node.as_ref().filter(|n| n.hand == hand && n.out.is_none());
        let fits = match (&o.stuff, wire) {
            (Stuff::Files, Some(_)) if action == Action::Copy => !o.busy,
            (Stuff::Files, Some(n)) => !o.busy && !o.files.iter().any(|f| folder.starts_with(f) || n.node != Node::Contents && f.parent() == Some(&folder)),
            (Stuff::Files, None) => self.may_move(id, &folder),
            (Stuff::Folder(_) | Stuff::Text(_), Some(_)) => !o.busy,
            (Stuff::Gizmo(_), Some(n)) => n.node == Node::Output,
            _ => false,
        };
        fits.then_some((id, action, folder))
    }

    /// The wire of a gizmo's input is on the page: the gizmo and the input, what there glows, and
    /// what it gets, or why nothing. That is the file or folder under the laser, or else the folder
    /// that is shown.
    pub(super) fn page_input(&self, hand: usize) -> Option<(u32, usize, On, Result<PathBuf, String>)> {
        self.wire_input(hand, self.node.as_ref().filter(|n| n.hand == hand && self.caught[hand].is_none())?)
    }

    pub(super) fn wire_input(&self, hand: usize, n: &NodeDrag) -> Option<(u32, usize, On, Result<PathBuf, String>)> {
        let Node::Input(i) = n.node else { return None };
        let (b, on) = (&self.browser, self.browser.spots[hand]?.on);
        let design = &self.objects.get(&n.object)?.input(n.node)?.design;
        let item = if let On::Item(k) = on { b.rows.get(k).map(|r| &r.entry) } else { None };
        let found = match item.filter(|e| design.accepts(e.kind, &e.path)) {
            Some(e) => (on, Ok(e.path.clone())),
            None => match b.folder_at(on).filter(|f| design.accepts(Kind::Folder, f)) {
                Some(f) => (if item.is_some() { On::Shown } else { on }, Ok(f.to_path_buf())),
                None => (on, Err(design.wants())),
            },
        };
        Some((n.object, i, found.0, found.1))
    }

    /// A held object is let go at the page. False: not to go into it.
    pub(super) fn drop_on_page(&mut self, hand: usize) -> bool {
        if !self.holding(hand) || self.gun_in(hand).is_some() {
            return false;
        }
        let Some((id, action, folder)) = self.page_drop(hand) else { return false };
        self.objects.get_mut(&id).unwrap().body.state = State::Resting;
        self.put_files(id, folder, action == Action::Move, true);
        self.feel.push(Feel::Click(hand));
        true
    }

    /// A wire was let go over the page: like over a folder object.
    pub(super) fn wire_to_page(&mut self, id: u32, node: Node, folder: PathBuf) {
        match self.objects.get(&id).map(|o| &o.stuff) {
            _ if node == Node::Contents => self.empty_into(id, folder),
            Some(Stuff::Files) => self.put_files(id, folder, node == Node::Move, false),
            Some(Stuff::Folder(_) | Stuff::Text(_)) => self.write_into(id, folder, node == Node::Move),
            Some(Stuff::Gizmo(_)) => self.set_goal(id, Goal::Folder(folder)),
            Some(Stuff::Link(_) | Stuff::Unpacking(_)) | None => {}
        }
    }

    /// A file that was dragged out of the page, or a folder, was let go. True: it has gone somewhere.
    pub(super) fn drop_out(&mut self, hand: usize, from: u32, id: u32, over: Option<&Over>) -> bool {
        let now = self.now;
        if let Some(o) = over {
            // Straight from the page into the object of a folder.
            if from != PAGE || o.fit != Fit::Yes || self.move_target(id, o.object).is_none() {
                return false;
            }
            self.objects.get_mut(&id).unwrap().body.state = State::Resting;
            self.move_drop(id, o.object, now);
            self.feel.push(Feel::Click(hand));
            return true;
        }
        if self.browser.spots[hand].is_none() {
            return false;
        }
        // The hand's drag is over by now, so the object is asked about itself.
        let folder = self.browser_target(hand).filter(|f| self.may_move(id, f));
        match folder {
            Some(folder) => {
                self.objects.get_mut(&id).unwrap().body.state = State::Resting;
                self.put_files(id, folder, true, true);
                self.feel.push(Feel::Click(hand));
                true
            }
            // Back where it was: nothing happens.
            None if from == PAGE => {
                if let Some(o) = self.objects.get_mut(&id) {
                    o.body.vanish(now);
                }
                true
            }
            None => false,
        }
    }
}

/// For the tests of what other features do with the page.
#[cfg(test)]
impl Browser {
    pub(super) fn go_home(&mut self, home: PathBuf) {
        self.home = Some(home);
    }

    pub(super) fn lists(&self, name: &str) -> bool {
        self.rows.iter().any(|r| r.entry.name == name)
    }

    /// What the page calls a file.
    pub(super) fn item(&self, name: &str) -> String {
        format!("files:i:{}:{}", self.generation, self.rows.iter().position(|r| r.entry.name == name).unwrap())
    }

    pub(super) fn last_crumb(&self) -> String {
        format!("files:c:{}:{}", self.visit, self.crumbs.len() - 1)
    }

    /// The tile or place that glows, and whether the file moves there.
    pub(super) fn glows(&self) -> Option<(String, bool)> {
        self.aimed.map(|(on, action)| (on.name(), action == Action::Move))
    }

    pub(super) fn previewed(&self) -> Option<PathBuf> {
        self.large.as_ref().map(|l| l.file.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    use crate::files::name::Typed;
    use glam::Quat;

    const HAND: super::super::Pose = (Vec3::new(0.2, 1.2, -0.3), Quat::IDENTITY);
    const TIP: Vec3 = Vec3::new(0.0, 1.2, -1.5);

    /// A made-up home folder, and the page open on it.
    struct Rig {
        files: Files,
        dir: PathBuf,
        now: f64,
        /// What the right laser is on, on the page.
        on: Option<String>,
        px: f32,
    }

    impl Rig {
        fn new(name: &str) -> Self {
            let dir = std::env::temp_dir().join(format!("halcyon-browser-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            for d in ["home/Music/Live", "home/Pictures", "cache"] {
                std::fs::create_dir_all(dir.join(d)).unwrap();
            }
            for (f, age) in [("old.txt", 900), ("new.txt", 10), (".hidden", 1)] {
                write(&dir.join("home").join(f), age);
            }
            let mut files = Files::with_cache(Icons::default(), false, dir.join("cache"));
            files.browser.home = Some(dir.join("home"));
            let mut r = Self { files, dir, now: 1.0, on: None, px: 100.0 };
            // The usual places of whoever runs this come in, and make way for made-up ones.
            r.until(|f| !f.browser.places.is_empty() && !f.browser.unread);
            r.files.browser.places = vec![Place { name: "Music", icon: "file:audio", path: r.home("Music") }];
            r
        }

        fn home(&self, name: &str) -> PathBuf {
            self.dir.join("home").join(name)
        }

        fn frame(&mut self) {
            self.now += 1.0 / 90.0;
            self.files.frame(self.now, 1.0 / 90.0, [None, Some(HAND)], Some(Vec3::new(0.0, 1.6, 0.0)), None);
            self.files.show_page(true);
            if let Some(on) = &self.on {
                self.files.on_page(1, Some(on), (self.px, 100.0), TIP, glam::Quat::IDENTITY);
            }
            self.files.frame_page();
        }

        fn until(&mut self, done: impl Fn(&Files) -> bool) {
            for _ in 0..3000 {
                self.frame();
                if done(&self.files) {
                    return;
                }
                std::thread::sleep(Duration::from_millis(1));
            }
            panic!("it never came to that");
        }

        fn names(&self) -> Vec<&str> {
            self.files.browser.rows.iter().map(|r| r.entry.name.as_str()).collect()
        }

        fn item(&self, name: &str) -> String {
            format!("files:i:{}:{}", self.files.browser.generation, self.names().iter().position(|n| *n == name).unwrap())
        }

        fn point(&mut self, on: Option<String>) {
            self.on = on;
            self.frame();
        }

        fn press(&mut self, name: &str) {
            self.point(Some(self.item(name)));
            assert!(self.files.start_drag(1, self.now));
            self.frame();
        }

        /// Until the menu is there.
        fn hold(&mut self, name: &str) {
            self.press(name);
            for _ in 0..60 {
                self.frame();
            }
            self.release();
        }

        fn release(&mut self) {
            self.files.released(self.now, false, Some(HAND));
            self.frame();
        }

        fn page(&self) -> Json {
            self.files.browser.page_json(self.now)
        }
    }

    impl Drop for Rig {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }

    fn write(path: &Path, age: u64) {
        let f = std::fs::File::create(path).unwrap();
        f.set_modified(SystemTime::now() - Duration::from_secs(age)).unwrap();
    }

    fn row(name: &str, kind: Kind, changed: u64) -> Row {
        let entry = Entry { path: name.into(), name: name.into(), kind };
        Row { entry, bytes: None, changed: Some(SystemTime::UNIX_EPOCH + Duration::from_secs(changed)), picture: Picture::None }
    }

    #[test]
    fn either_stick_can_skip_videos_with_the_dashboard_hidden() {
        let mut r = Rig::new("video-stick");
        let files = &mut r.files;
        files.browser.rows = vec![row("one.mp4", Kind::Video, 3), row("two.png", Kind::Image, 2), row("three.mp4", Kind::Video, 1)];
        files.browser.select("one.mp4".into(), 0.0);
        assert!(files.centered_video());
        assert!(files.video_stick(0, (1.0, 0.0), 1.0));
        assert_eq!(files.browser.selected.as_deref(), Some(Path::new("three.mp4")));
        assert!(files.video_stick(1, (-1.0, 0.0), 2.0));
        assert_eq!(files.browser.selected.as_deref(), Some(Path::new("one.mp4")));
    }

    #[test]
    fn folders_come_first_and_then_what_changed_last() {
        let mut rows = vec![row("a", Kind::Image, 5), row("b", Kind::Folder, 1), row("c", Kind::Code, 9), row("d", Kind::Folder, 3), row("B", Kind::Image, 5)];
        rows.push(Row { changed: None, ..row("unknown", Kind::Document, 0) });
        sort(&mut rows);
        assert_eq!(rows.iter().map(|r| r.entry.name.as_str()).collect::<Vec<_>>(), ["d", "b", "c", "a", "B", "unknown"]);
    }

    #[test]
    fn crumbs_begin_at_home_or_at_the_top() {
        let of = |p: &str| crumbs(Path::new(p), Some(Path::new("/h/me"))).into_iter().map(|c| (c.0, c.1.display().to_string())).collect::<Vec<_>>();
        let s = |a: &str, b: &str| (a.to_string(), b.to_string());
        assert_eq!(of("/h/me"), [s("Home", "/h/me")]);
        assert_eq!(of("/h/me/a/b"), [s("Home", "/h/me"), s("a", "/h/me/a"), s("b", "/h/me/a/b")]);
        assert_eq!(of("/h/merry"), [s("Computer", "/"), s("h", "/h"), s("merry", "/h/merry")]);
    }

    #[test]
    fn only_the_usual_places_that_exist_are_shown() {
        let r = Rig::new("places");
        let home = r.dir.join("home").display().to_string();
        std::fs::create_dir_all(r.dir.join("config")).unwrap();
        std::fs::write(r.dir.join("config/user-dirs.dirs"), "XDG_VIDEOS_DIR=\"$HOME/Pictures\"\nXDG_DESKTOP_DIR=\"$HOME\"\n").unwrap();
        let config = r.dir.join("config").display().to_string();
        let found = places(&|k| match k {
            "HOME" => Some(home.clone()),
            "XDG_CONFIG_HOME" => Some(config.clone()),
            _ => None,
        });
        assert_eq!(found.iter().map(|p| p.name).collect::<Vec<_>>(), ["Home", "Music", "Pictures", "Videos", "Root"]);
        assert_eq!(found[4].path, Path::new("/"));
        assert!(super::super::look::icon_svg(found[4].icon).is_some());
        assert_eq!(found[3].path, r.home("Pictures"));
    }

    #[test]
    fn the_usual_folders_have_colours_of_their_own() {
        let home = Path::new("/home/me");
        let names = ["Home", "Desktop", "Documents", "Downloads", "Music", "Pictures", "Videos"];
        let places: Vec<Place> = names.iter().map(|&name| Place { name, icon: "", path: if name == "Home" { home.into() } else { home.join(name) } }).collect();
        let of = |p: &Path| folder_color(p, &places);
        let grey = of(&home.join("code"));
        let special: Vec<PathBuf> = places.iter().map(|p| p.path.clone()).chain(["/home", "/media", "/mnt"].map(PathBuf::from)).collect();
        let mut colors: Vec<_> = special.iter().map(|p| of(p).0).chain([grey.0]).collect();
        colors.sort();
        colors.dedup();
        assert_eq!(colors.len(), special.len() + 1);
        for p in ["/usr", "/home/me/code/Music", "/srv/mnt"] {
            assert_eq!(of(Path::new(p)), grey, "{p}");
        }
    }

    #[test]
    fn folders_on_the_page_are_filled() {
        let mut r = Rig::new("filled");
        r.files.browser.places.push(Place { name: "Pictures", icon: "file:image", path: r.home("Pictures") });
        let page = r.files.browser.page_json(r.now);
        let of = |name: &str| page["items"].as_array().unwrap().iter().find(|i| i["name"] == name).map(|i| (i["icon"].as_str().unwrap().to_string(), i["tint"].as_str().unwrap().to_string())).unwrap();
        assert_eq!(of("Music"), (FULL_FOLDER.into(), hex(Kind::Audio.color())));
        assert_eq!(of("Pictures"), (FULL_FOLDER.into(), hex(Kind::Image.color())));
        assert_eq!(of("old.txt").0, "file:document");
    }

    #[test]
    fn only_what_was_listed_can_be_named() {
        assert_eq!(On::parse(Some("files:i:3:7"), 3, 1), On::Item(7));
        assert_eq!(On::parse(Some("files:i:2:7"), 3, 1), On::Shown, "an old list");
        assert_eq!(On::parse(Some("files:p:1:0"), 3, 1), On::Place(0));
        for bad in [None, Some("rail-home"), Some("files:back"), Some("files:i:3:-1"), Some("files:x:3:1")] {
            assert_eq!(On::parse(bad, 3, 1), On::Shown);
        }
        let mut r = Rig::new("calls");
        let visit = r.files.browser.visit;
        for to in ["c9", "p9", "i0", "", "é", "/etc", "c-1"] {
            assert!(r.files.page_call("files.go", &json!({ "visit": visit, "to": to }).to_string()).is_err(), "{to}");
        }
        assert!(r.files.page_call("files.go", &json!({ "visit": visit + 1, "to": "c0" }).to_string()).is_err());
        assert!(r.files.page_call("files.view", r#"{"gen":999,"first":0,"count":9}"#).is_err());
        let g = r.files.browser.generation;
        r.files.page_call("files.view", &json!({ "gen": g, "first": 99999, "count": 99999 }).to_string()).unwrap();
        assert!(r.page()["items"].as_array().unwrap().is_empty());
        r.press("new.txt");
        r.files.released(r.now, false, None);
        r.files.browser.unselect(r.now);
        r.on = Some(format!("files:i:{}:4000", r.files.browser.generation));
        r.frame();
        assert!(!r.files.start_drag(1, r.now), "there is no such file");
    }

    #[test]
    fn a_click_opens_a_folder_and_crumbs_and_back_lead_out_again() {
        let mut r = Rig::new("walk");
        assert_eq!(r.names()[2..], ["new.txt", "old.txt"], "and nothing hidden");
        r.press("Music");
        r.release();
        r.until(|f| !f.browser.unread);
        assert_eq!((r.names(), r.page()["crumbs"].clone()), (vec!["Live"], json!(["Home", "Music"])));
        assert_eq!(r.page()["place"], json!(0));
        assert!(r.files.objects.is_empty());
        let go = |r: &mut Rig, to: &str| {
            let visit = r.files.browser.visit;
            r.files.page_call("files.go", &json!({ "visit": visit, "to": to }).to_string()).unwrap();
            r.until(|f| !f.browser.unread);
        };
        go(&mut r, "c0");
        assert_eq!(r.names().len(), 4);
        go(&mut r, "back");
        assert_eq!(r.names(), ["Live"]);
        go(&mut r, "forward");
        assert_eq!(r.names().len(), 4);
        go(&mut r, "p0");
        assert_eq!(r.names(), ["Live"]);
        r.now += 0.5;
        r.press("Live");
        r.release();
        r.until(|f| !f.browser.unread);
        assert_eq!(r.page()["message"], json!("This folder is empty"));
    }

    #[test]
    fn a_file_has_its_menu_after_a_hold_and_not_after_a_click() {
        let mut r = Rig::new("menu");
        r.press("new.txt");
        r.release();
        assert!(r.files.menu.is_none() && r.files.objects.is_empty(), "a click opens no menu");
        assert!(r.files.enlarged());
        r.files.browser.unselect(r.now);
        r.hold("new.txt");
        let (id, _) = r.files.menu.as_ref().unwrap();
        let o = &r.files.objects[id];
        assert!(o.menu_proxy && o.body.pos.z > TIP.z + 0.1, "it stands clear of the page");
        assert!(r.home("new.txt").exists());
    }

    #[test]
    fn a_new_folder_gets_its_name_first() {
        let mut r = Rig::new("new-folder");
        let ask = |r: &mut Rig| {
            r.point(Some("files:new".into()));
            let visit = r.files.browser.visit;
            r.files.page_call("files.new", &json!({ "visit": visit, "hand": 1 }).to_string()).unwrap();
        };
        let text = |r: &Rig| r.files.menu.as_ref().and_then(|m| m.1.text.clone()).unwrap();
        ask(&mut r);
        let id = r.files.menu.as_ref().unwrap().0;
        let o = &r.files.objects[&id];
        let [None, Some((side, center, _))] = o.beside(r.files.menu.as_ref().map(|m| &m.1)) else { panic!() };
        let box_at = o.body.place(center, r.files.eye);
        let button = r.files.before_page(TIP);
        let inv = o.body.shown_rot(r.files.eye).inverse();
        let edge = inv * (box_at - button) + side.half_m().extend(0.0);
        assert!(edge.y < 0.0 && edge.x.abs() < 0.02, "below the button, and not beyond it: {edge}");
        assert!(r.files.text_box().is_some() && text(&r).selected && text(&r).text() == "New Folder");
        (0..300).for_each(|_| r.frame());
        assert!(r.files.menu.is_some() && !r.home("New Folder").exists(), "nothing before the name");
        r.files.typed(&Typed::Enter);
        r.until(|f| f.menu.is_none());
        assert!(r.home("New Folder").is_dir());
        r.until(|f| f.browser.rows.iter().any(|r| r.entry.name == "New Folder"));
        assert_eq!(r.names()[0], "New Folder", "the newest comes first");

        // Another one: a name of its own, and one that is taken or not allowed is refused.
        ask(&mut r);
        assert_eq!(text(&r).text(), "New Folder 2");
        for (name, why) in [("Music", "This name is taken"), ("a/b", "A name can't contain /")] {
            let editor = r.files.text_box().unwrap();
            assert!(r.files.said(editor, name));
            r.files.typed(&Typed::Enter);
            r.until(|f| f.menu.as_ref().unwrap().1.text.as_ref().unwrap().message.as_ref().is_some_and(|m| m.1));
            assert_eq!(text(&r).message.unwrap().0, why);
        }
        r.files.typed(&Typed::Escape);
        assert!(r.files.menu.is_none());
        // The button again, and another folder, take the box away.
        ask(&mut r);
        ask(&mut r);
        assert!(r.files.menu.is_none());
        ask(&mut r);
        let visit = r.files.browser.visit;
        r.files.page_call("files.go", &json!({ "visit": visit, "to": "p0" }).to_string()).unwrap();
        assert!(r.files.menu.is_none() && !r.home("New Folder 2").exists());
        r.until(|f| f.objects.is_empty());
    }

    #[test]
    fn the_menu_goes_when_the_laser_has_left_it() {
        let mut r = Rig::new("menu-leaves");
        // For some frames the laser goes through this point, in the plane of the menu.
        let aim = |r: &mut Rig, to: Vec3, frames: usize| {
            for _ in 0..frames {
                let rot = Quat::from_rotation_arc(Vec3::NEG_Z, (to - HAND.0).normalize());
                r.files.point(1, (HAND.0, rot), 5.0);
                r.frame();
            }
            r.files.menu.is_some()
        };
        let open = |r: &mut Rig| {
            r.hold("new.txt");
            r.on = None;
            let (id, m) = r.files.menu.as_ref().unwrap();
            let o = &r.files.objects[id];
            let (side, center, _) = o.beside(Some(m))[0].take().unwrap();
            let at = |x: f32| o.body.place(center + Vec3::X * x, r.files.eye);
            let half = side.half_m().x;
            // On the file, on the menu, and further and further beside that.
            [o.body.pos, at(0.0), at(half + 0.03), at(half + 0.08), at(half + 0.6)]
        };
        let [file, menu, near, far, further] = open(&mut r);
        assert!(aim(&mut r, file, 20) && aim(&mut r, menu, 900), "it stays while the laser is on it, for longer than it does by itself");
        assert!(aim(&mut r, near, 60), "a little beside it is not away");
        assert!(aim(&mut r, far, 5) && aim(&mut r, menu, 20), "nor is a slip");
        assert!(!aim(&mut r, far, 20));

        // From far away towards it, however long that takes.
        let [_, menu, _, far, further_] = open(&mut r);
        assert_eq!(further, further_);
        for i in 0..=90 {
            assert!(aim(&mut r, further.lerp(menu, i as f32 / 90.0), 1), "on the way to it");
        }
        // Without a laser it isn't away; nor when a name is typed.
        r.until(|_| true);
        assert!(r.files.menu.is_some());
        r.files.menu.as_mut().unwrap().1.text = Some(super::super::name::TextBox::new("new.txt", false));
        assert!(aim(&mut r, far, 60));
        r.files.menu.as_mut().unwrap().1.text = None;
        assert!(!aim(&mut r, far, 20));
    }

    /// Aims the right laser at an item of the open menu, with something else in front of that.
    fn on_row(r: &mut Rig, id: &str) {
        let (object, m) = r.files.menu.as_ref().unwrap();
        let o = &r.files.objects[object];
        let (side, center, _) = o.beside(Some(m))[0].take().unwrap();
        let row = side.center(m.items.iter().position(|i| i.id == id).unwrap()).unwrap();
        let to = o.body.place(center + row.extend(0.0), r.files.eye);
        let rot = Quat::from_rotation_arc(Vec3::NEG_Z, (to - HAND.0).normalize());
        r.files.point(1, (HAND.0, rot), 0.2);
    }

    #[test]
    fn a_panel_in_front_does_not_keep_the_laser_off_the_menu() {
        let mut r = Rig::new("menu-behind");
        r.hold("new.txt");
        on_row(&mut r, super::super::menu::TRASH);
        assert!(r.files.press(1));
        assert!(r.files.menu.as_ref().unwrap().1.second.is_some(), "it asks first");
    }

    #[test]
    fn a_press_elsewhere_or_no_page_closes_the_menu() {
        let mut r = Rig::new("menu-press");
        let open = |r: &mut Rig| {
            r.hold("new.txt");
            assert!(r.files.menu.is_some());
        };
        open(&mut r);
        r.files.menu.as_mut().unwrap().1.text = Some(super::super::name::TextBox::new("new.txt", false));
        assert!(!r.files.press(1) && r.files.menu.is_some(), "a key of the keyboard");
        r.files.menu.as_mut().unwrap().1.text = None;
        assert!(!r.files.press(0), "it still does what it is for");
        assert!(r.files.menu.is_none());
        open(&mut r);
        r.files.show_page(false);
        assert!(r.files.menu.is_none());
    }

    #[test]
    fn the_other_laser_does_not_keep_the_menu() {
        let mut r = Rig::new("menu-other");
        r.hold("new.txt");
        r.on = None;
        for _ in 0..30 {
            // The one that opened it goes away; the other one rests a little beside it.
            r.files.menu_off = [Some(0.02), Some(0.3)];
            if let Some((_, m)) = &mut r.files.menu {
                m.nearest = m.nearest.min(0.05);
            }
            r.frame();
        }
        assert!(r.files.menu.is_none());
    }

    #[test]
    fn of_two_lasers_the_one_that_clicked_last_has_the_page() {
        let mut r = Rig::new("two");
        let (old, new) = (r.item("old.txt"), r.item("new.txt"));
        let aim = |r: &mut Rig, left: bool| {
            r.files.show_page(true);
            if left {
                r.files.on_page(0, Some(&old), (300.0, 100.0), TIP, glam::Quat::IDENTITY);
            }
            r.files.on_page(1, Some(&new), (100.0, 100.0), TIP, glam::Quat::IDENTITY);
            r.files.frame_page();
            [0, 1].map(|h| r.files.has_page(h))
        };
        assert_eq!(aim(&mut r, true), [false, true]);
        assert!(!r.files.press(0));
        assert_eq!(aim(&mut r, true), [true, false]);
        assert_eq!(r.files.browser.wanted[PreviewOwner::Browser as usize], Some(r.home("old.txt")));
        assert!(aim(&mut r, false)[1], "alone it has it");
        r.files.press(1);
        assert_eq!(aim(&mut r, true), [false, true]);
        assert_eq!(r.files.browser.wanted[PreviewOwner::Browser as usize], Some(r.home("new.txt")));
    }

    #[test]
    fn what_has_an_object_in_the_room_is_marked_until_that_is_gone() {
        let mut r = Rig::new("marked");
        let marked = |r: &Rig| r.page()["items"].as_array().unwrap().iter().filter(|i| i["out"] == json!(true)).map(|i| i["name"].as_str().unwrap().to_string()).collect::<Vec<_>>();
        r.hold("new.txt");
        r.frame();
        assert!(marked(&r).is_empty(), "a menu is no object");
        r.files.close_menu();
        r.press("new.txt");
        r.point(None);
        assert_eq!(marked(&r), ["new.txt"], "on its way out");
        r.release();
        r.until(|f| f.objects.values().all(|o| o.body.state == State::Resting) && f.objects.len() == 1);
        assert_eq!(marked(&r), ["new.txt"], "let go in the room");
        let now = r.now;
        r.files.objects.values_mut().for_each(|o| o.body.vanish(now));
        r.frame();
        assert!(marked(&r).is_empty());
    }

    #[test]
    fn a_long_press_on_a_folder_opens_its_menu() {
        let mut r = Rig::new("folder-menu");
        r.press("Music");
        r.px += 20.0;
        for _ in 0..60 {
            r.frame();
        }
        let ids = |r: &Rig| r.files.menu.as_ref().unwrap().1.items.iter().map(|i| i.id.clone()).collect::<Vec<_>>();
        use super::super::menu::{OPEN, TRASH};
        assert!(ids(&r).contains(&TRASH.to_string()));
        let folder = r.files.browser.folder.clone();
        r.release();
        assert!(r.files.menu.is_some() && r.files.browser.folder == folder, "letting go does nothing more");
        r.on = None;
        on_row(&mut r, OPEN);
        assert!(r.files.press(1));
        r.until(|f| f.browser.folder.ends_with("Music") && f.objects.is_empty());
    }

    #[test]
    fn changes_on_the_disk_show_up_and_a_vanished_folder_says_so() {
        let mut r = Rig::new("disk");
        write(&r.home("later.txt"), 0);
        r.until(|f| f.browser.rows.iter().any(|r| r.entry.name == "later.txt"));
        assert_eq!(r.names()[2], "later.txt");
        std::fs::remove_dir_all(r.dir.join("home")).unwrap();
        r.until(|f| f.browser.problem.is_some());
        assert_eq!((r.page()["message"].as_str(), r.page()["total"].as_u64()), (Some("This folder is no longer there"), Some(0)));
        r.on = Some("shown".into());
        r.frame();
        assert_eq!(r.files.browser_target(1), None, "nothing goes in there");
    }

    #[test]
    fn a_drag_within_the_page_moves_into_the_folder_under_the_laser() {
        let mut r = Rig::new("within");
        write(&r.home("Music/new.txt"), 5);
        r.press("new.txt");
        r.px += 60.0;
        r.frame();
        assert!(matches!(r.files.objects.values().next().unwrap().body.state, State::Transient { tip: Some(TIP), .. }));
        assert_eq!(r.page()["target"], Json::Null, "it is in the shown folder already");
        r.point(Some(r.item("Music")));
        assert_eq!((r.page()["target"].clone(), r.page()["moves"].clone()), (json!("i0"), json!(true)).clone());
        r.release();
        r.until(|f| f.objects.is_empty());
        assert!(!r.home("new.txt").exists());
        assert!(r.home("Music/new 2.txt").exists(), "the taken name got a number");
        assert_eq!(std::fs::read_dir(r.home("Music")).unwrap().count(), 3);
        r.until(|f| f.browser.rows.len() == 3);

        // On a shortcut.
        r.press("old.txt");
        r.px += 60.0;
        let visit = r.files.browser.visit;
        r.point(Some(format!("files:p:{visit}:0")));
        r.release();
        r.until(|f| f.objects.is_empty());
        assert!(r.home("Music/old.txt").exists());
    }

    #[test]
    fn a_crumb_takes_files_and_folders_from_the_page_and_from_the_room() {
        let mut r = Rig::new("crumb");
        for f in ["one.txt", "two.txt"] {
            write(&r.home("Music").join(f), 5);
        }
        let home = |r: &Rig| Some(format!("files:c:{}:0", r.files.browser.visit));
        r.files.browser.go(r.home("Music"), r.now);
        r.until(|f| f.browser.lists("two.txt"));
        // Dragged within the page: a file, and a folder.
        for name in ["one.txt", "Live"] {
            r.press(name);
            r.px += 60.0;
            r.point(home(&r));
            assert_eq!((r.page()["target"].clone(), r.page()["moves"].clone()), (json!("c0"), json!(true)), "{name}: it glows");
            r.release();
            r.until(|f| f.objects.is_empty());
            assert!(r.home(name).exists() && !r.home("Music").join(name).exists(), "{name}");
        }
        // Out in the room first, then sent to the page.
        r.until(|f| f.browser.lists("two.txt") && !f.browser.lists("Live"));
        r.press("two.txt");
        r.point(None);
        r.release();
        r.until(|f| f.objects.values().all(|o| o.body.state == State::Resting));
        let id = *r.files.objects.keys().next().unwrap();
        r.files.grip[1] = Some(id);
        assert!(r.files.grip_down(1, Some(HAND)));
        r.point(home(&r));
        assert!(r.files.aim_held(1, HAND, Some((1.2, Some(super::super::Surface::Page)))).is_some());
        assert!(r.files.stick(1, (0.0, 1.0)) && r.files.sent(1));
        r.point(home(&r));
        assert_eq!(r.page()["target"], json!("c0"));
        r.files.grip_up(1);
        r.until(|f| f.objects.is_empty());
        assert!(r.home("two.txt").exists() && !r.home("Music/two.txt").exists());
    }

    #[test]
    fn a_path_is_known_on_the_page_as_itself_and_as_a_crumb() {
        let mut r = Rig::new("known");
        let (home, music, file) = (r.home(""), r.home("Music"), r.home("new.txt"));
        let home = PathBuf::from(home.to_str().unwrap().trim_end_matches('/'));
        let b = |r: &Rig| (r.files.browser.generation, r.files.browser.visit);
        let (list, visit) = b(&r);
        let i = r.names().iter().position(|n| *n == "new.txt").unwrap();
        assert_eq!(r.files.on_page_as(&file), [format!("files:i:{list}:{i}")]);
        assert_eq!(r.files.on_page_as(&home)[0], format!("files:c:{visit}:0"));
        assert!(r.files.on_page_as(&music)[0].starts_with("files:i:"));
        r.press("Music");
        r.release();
        r.until(|f| !f.browser.unread);
        assert_eq!(r.files.on_page_as(&music)[0], format!("files:c:{}:1", b(&r).1), "the folder that is shown");
        assert!(r.files.on_page_as(&file).is_empty());
        r.files.browser.open = false;
        assert!(r.files.on_page_as(&music).is_empty());
    }

    #[test]
    fn a_double_click_opens_one_folder_only() {
        let mut r = Rig::new("double");
        r.press("Music");
        r.release();
        r.until(|f| f.browser.folder.ends_with("Music") && f.browser.lists("Live"));
        r.files.browser.entered = r.now;
        r.point(Some(r.item("Live")));
        assert!(!r.files.start_drag(1, r.now), "the second click");
        r.release();
        assert!(r.files.browser.folder.ends_with("Music"));
        r.now += 0.5;
        r.press("Live");
        r.release();
        r.until(|f| f.browser.folder.ends_with("Live"));
    }

    #[test]
    fn a_laser_that_shakes_still_clicks() {
        let mut r = Rig::new("shakes");
        r.press("Music");
        r.px += 30.0;
        r.frame();
        assert!(r.files.objects.is_empty(), "not a drag yet");
        r.release();
        r.until(|f| f.browser.folder.ends_with("Music"));
    }

    #[test]
    fn let_go_where_it_was_nothing_happens() {
        let mut r = Rig::new("back");
        r.press("new.txt");
        r.point(None);
        assert!(r.files.take_grab(), "off the page it may go into a window");
        r.point(Some("files:back".into()));
        r.release();
        r.until(|f| f.objects.is_empty());
        assert!(r.home("new.txt").exists());
        // Nor does a folder go into itself.
        r.press("Music");
        r.px += 60.0;
        r.frame();
        assert_eq!(r.files.page_drop(1), None);
        r.release();
        r.until(|f| f.objects.is_empty());
        assert!(r.home("Music/Live").exists());
    }

    #[test]
    fn past_the_border_it_is_an_object_and_that_goes_back_in_with_a_push() {
        let mut r = Rig::new("out");
        r.press("new.txt");
        r.point(None);
        assert_eq!(r.files.objects.values().map(|o| o.body.state).collect::<Vec<_>>(), [State::Transient { hand: 1, tip: None }]);
        r.release();
        r.until(|f| f.objects.values().all(|o| o.body.state == State::Resting));
        assert!(r.home("new.txt").exists());
        // Held, with the laser on a folder of the page.
        let id = *r.files.objects.keys().next().unwrap();
        r.files.grip[1] = Some(id);
        assert!(r.files.grip_down(1, Some(HAND)));
        r.point(Some(r.item("Music")));
        assert_eq!((r.files.browser_target(1), r.files.page_drop(1)), (Some(r.home("Music")), None), "the laser alone does nothing");
        assert!(r.files.aim_held(1, HAND, Some((1.2, Some(super::super::Surface::Page)))).is_some());
        assert!(r.files.stick(1, (0.0, 1.0)) && r.files.sent(1));
        r.point(Some("shown".into()));
        assert_eq!(r.files.page_drop(1), None, "it is there already");
        r.point(Some(r.item("Music")));
        assert!(r.files.page_drop(1).is_some());
        r.files.grip_up(1);
        r.until(|f| f.objects.is_empty());
        assert!(r.home("Music/new.txt").exists() && !r.home("new.txt").exists());
    }

    #[test]
    fn straight_into_a_folder_object_it_moves_and_into_one_in_memory_it_is_remembered() {
        for (disk, name) in [(true, "straight"), (false, "stamp")] {
            let mut r = Rig::new(name);
            let at = Vec3::new(0.6, 1.2, -1.0);
            let folder = r.files.next;
            if disk {
                r.files.add(vec![r.home("Pictures")], at, None, State::Resting, r.now, None);
                r.until(|f| f.objects[&folder].is_folder());
            } else {
                r.files.take(super::super::gizmos::FOLDER, 0, at, None).unwrap();
            }
            r.press("new.txt");
            r.on = None;
            r.frame();
            r.frame();
            let aim = (Vec3::new(at.x, at.y, 0.5), Quat::IDENTITY);
            assert!(r.files.catch_wire(1, aim, 9.0).is_some());
            r.files.released(r.now, false, Some(HAND));
            r.until(|f| f.objects.len() == 1);
            assert_eq!((r.home("new.txt").exists(), r.home("Pictures/new.txt").exists()), (!disk, disk));
            let remembered = if let Stuff::Folder(files) = &r.files.objects[&folder].stuff { files.len() } else { 0 };
            assert_eq!(remembered, usize::from(!disk));
        }
    }

    #[test]
    fn the_preview_follows_the_laser_and_the_gun_wins() {
        let mut r = Rig::new("preview");
        let name = |r: &Rig| r.files.browser.large_json()["name"].as_str().unwrap_or("").to_string();
        r.point(Some(r.item("new.txt")));
        assert_eq!(name(&r), "new.txt");
        r.point(Some(r.item("Music")));
        assert_eq!(name(&r), "new.txt", "for a moment between two files");
        (0..20).for_each(|_| r.frame());
        assert_eq!(name(&r), "", "a folder has none");
        r.point(Some(r.item("new.txt")));
        // A frame of all objects asks the guns, and there is none.
        for (ready, wanted) in [(Some(r.home("old.txt")), "old.txt"), (None, "new.txt")] {
            r.files.show_preview(PreviewOwner::Gun, ready);
            let (now, icons, stores) = (r.now, r.files.icons.clone(), r.files.stage.stores.clone());
            r.files.browser.frame_large(&icons, &stores, now);
            assert_eq!(name(&r), wanted);
        }
    }

    #[test]
    fn a_click_brings_the_preview_to_the_middle_and_another_one_sends_it_back() {
        let mut r = Rig::new("select");
        let shown = |r: &Rig| (r.files.browser.large_json()["name"].as_str().unwrap_or("").to_string(), r.files.browser.large_json()["center"] == json!(true));
        let marked = |r: &Rig| r.page()["items"].as_array().unwrap().iter().filter(|i| i["selected"] == json!(true)).count();
        r.press("new.txt");
        r.release();
        assert_eq!((shown(&r), marked(&r)), (("new.txt".into(), true), 1));
        // Whatever the laser is on, and a loaded gun, change nothing.
        r.point(Some(r.item("old.txt")));
        r.files.show_preview(PreviewOwner::Gun, Some(r.home("old.txt")));
        r.point(None);
        (0..40).for_each(|_| r.frame());
        assert_eq!(shown(&r), ("new.txt".into(), true));
        assert!(!r.files.has_page(1) && !r.files.press_page(1), "off the page a press is for others");
        r.files.show_preview(PreviewOwner::Gun, None);

        // Nothing on the page can be pressed; a click beside the preview sends it back.
        let folder = r.files.browser.folder.clone();
        let music = r.item("Music");
        r.point(Some(music.clone()));
        assert!(!r.files.open_page_menu(1, Some(&music), TIP, Quat::IDENTITY) && !r.files.start_drag(1, r.now));
        r.files.leave_enlarged(1);
        assert_eq!((r.files.enlarged(), &r.files.browser.folder), (false, &folder));
        assert_eq!((shown(&r), marked(&r)), (("new.txt".into(), false), 0), "the same file on its way back");
        r.point(Some(r.item("old.txt")));
        (0..40).for_each(|_| r.frame());
        assert_eq!(shown(&r), ("old.txt".into(), false), "as before");
        r.press("Music");
        r.release();
        assert!(r.files.browser.folder.ends_with("Music"));
    }

    #[test]
    fn the_second_press_of_a_double_click_does_not_send_it_back() {
        let mut r = Rig::new("select-twice");
        r.press("new.txt");
        r.release();
        r.files.leave_enlarged(1);
        let back = r#"{"do":"back"}"#;
        r.files.page_call("files.preview", back).unwrap();
        assert!(r.files.enlarged());
        (0..40).for_each(|_| r.frame());
        r.files.page_call("files.preview", back).unwrap();
        assert!(!r.files.enlarged());
        assert!(r.files.page_call("files.preview", back).is_err(), "it is at the side");
    }

    #[test]
    fn a_text_is_told_once_and_all_of_it_in_the_middle() {
        let mut r = Rig::new("text-preview");
        let long = "a line of some length\n".repeat(5000);
        for (name, bytes) in [("read.md", b"# Tea\n\nHot **water**".as_slice()), ("long.log", long.as_bytes()), ("noname", b"key = 1\n"), ("raw", b"a\0b"), ("none.txt", b"")] {
            std::fs::write(r.home(name), bytes).unwrap();
        }
        r.until(|f| f.browser.rows.iter().filter(|r| ["read.md", "long.log", "noname", "raw", "none.txt"].contains(&&r.entry.name[..])).count() == 5);
        let mut rest = Vec::new();
        let mut show = |name: &str| {
            r.press(name);
            r.release();
            r.until(|f| f.browser.large.as_ref().is_some_and(|l| l.text.is_some() || name == "raw" && l.looked));
            let news = r.files.page_signals();
            let of = |s: &str| news.iter().find(|n| n.0 == s).map(|n| serde_json::from_str::<Json>(&n.1).unwrap());
            let (text, told) = (of(TEXT_SIGNAL), r.files.browser.large_json());
            assert_eq!(told["text"], text.as_ref().map_or(Json::Null, |t| t["id"].clone()), "{name}");
            // What there is more of it comes in other parts, each once.
            rest.clear();
            while let Some(t) = r.files.page_signals().into_iter().find(|s| s.0 == TEXT_SIGNAL) {
                rest.push(serde_json::from_str::<Json>(&t.1).unwrap());
            }
            assert!(rest.iter().enumerate().all(|(i, t)| t["part"] == json!(i + 1) && t["id"] == told["text"]));
            r.on = None;
            (0..60).for_each(|_| r.frame());
            r.files.leave_enlarged(1);
            assert!(!r.files.enlarged());
            r.until(|f| f.browser.large.is_none());
            text.map(|mut t| {
                for more in &rest {
                    t["blocks"].as_array_mut().unwrap().extend(more["blocks"].as_array().unwrap().iter().cloned());
                    t["more"] = more["more"].clone();
                }
                t["parts"] = json!(rest.len() + 1);
                t
            })
        };
        let t = show("read.md").unwrap();
        assert!(t["blocks"][0]["kind"]["Heading"].is_array() && t["more"].is_null());
        let t = show("long.log").unwrap();
        let lines = t["blocks"].as_array().unwrap();
        assert!(lines.len() == 5000 && t["more"].is_null() && t["parts"].as_u64() > Some(1), "{}", lines.len());
        assert_eq!(show("noname").unwrap()["blocks"][0]["kind"]["Line"], json!("key = 1"));
        assert_eq!(show("raw"), None);
        assert_eq!(show("none.txt").unwrap()["blocks"], json!([]));
    }

    #[test]
    fn next_and_previous_go_through_the_files_by_age_and_past_no_end() {
        let mut r = Rig::new("select-next");
        write(&r.home("oldest.png"), 5000);
        r.until(|f| f.browser.rows.iter().any(|r| r.entry.name == "oldest.png"));
        r.press("new.txt");
        r.release();
        let mut go = |to: &str| {
            let ok = r.files.page_call("files.preview", &json!({ "do": to }).to_string()).is_ok();
            r.frame();
            let j = r.files.browser.large_json();
            (ok, j["name"].as_str().unwrap().to_string(), j["previous"] == json!(true), j["next"] == json!(true), j["center"] == json!(true))
        };
        assert_eq!(go("previous"), (false, "new.txt".into(), false, true, true), "the newest, after the folders");
        assert_eq!(go("next"), (true, "old.txt".into(), true, true, true));
        assert_eq!(go("next"), (true, "oldest.png".into(), true, false, true));
        assert_eq!(go("next"), (false, "oldest.png".into(), true, false, true));
        assert_eq!(go("previous"), (true, "old.txt".into(), true, true, true));
        assert!(r.files.page_call("files.preview", r#"{"do":"delete"}"#).is_err());
    }

    #[test]
    fn a_thumbstick_goes_from_file_to_file_of_any_kind() {
        let mut r = Rig::new("select-stick");
        write(&r.home("oldest.png"), 5000);
        r.until(|f| f.browser.rows.iter().any(|r| r.entry.name == "oldest.png"));
        const REST: (f32, f32) = (0.0, 0.0);
        const RIGHT: (f32, f32) = (1.0, 0.1);
        const LEFT: (f32, f32) = (-1.0, 0.1);
        assert!(!r.files.stick(1, RIGHT) && !r.files.enlarged(), "nothing is selected");
        r.files.stick(1, REST);
        r.press("new.txt");
        r.release();
        let on = |r: &Rig| r.files.browser.selected.as_ref().unwrap().file_name().unwrap().to_string_lossy().into_owned();
        assert!(!r.files.stick(1, (0.1, 1.0)), "forward and back are for a held preview");
        r.files.stick(1, REST);
        assert_eq!(on(&r), "new.txt");
        let mut flick = |to| {
            let ours = r.files.stick(1, to);
            // Still there in the next frame: one flick, one file.
            r.frame();
            r.files.stick(1, to);
            r.files.stick(1, REST);
            assert!(ours);
            on(&r)
        };
        assert_eq!([flick(LEFT), flick(RIGHT), flick(RIGHT), flick(RIGHT), flick(LEFT)], ["new.txt", "old.txt", "oldest.png", "oldest.png", "old.txt"]);
        flick(LEFT);
        // Pushed behind the page, that is gone for all files until the preview goes back.
        assert!(!r.files.page_gives_way());
        r.files.page_call("files.preview", r#"{"do":"behind"}"#).unwrap();
        // The left one does the same.
        for (to, name) in [(RIGHT, "old.txt"), (LEFT, "new.txt")] {
            assert!(r.files.stick(0, to));
            r.files.stick(0, REST);
            assert_eq!(on(&r), name);
        }
        // A click beside it counts at once after that: only a click has a second one.
        (0..40).for_each(|_| r.frame());
        r.files.stick(0, RIGHT);
        r.files.stick(0, REST);
        assert!(r.files.page_gives_way());
        r.files.leave_enlarged(1);
        assert!(!r.files.enlarged() && !r.files.page_gives_way());
        (0..60).for_each(|_| r.frame());
        r.press("new.txt");
        r.release();
        assert!(!r.files.page_gives_way());
        // Held to the side it goes on, to the end.
        for _ in 0..200 {
            r.files.stick(1, RIGHT);
            r.frame();
        }
        assert_eq!(on(&r), "oldest.png");
    }

    #[test]
    fn the_thumbstick_turns_the_pages_of_a_document_in_the_middle() {
        let mut r = Rig::new("select-pages");
        std::fs::write(r.home("paper.pdf"), crate::files::reader::tests::pdf(&[(200, 300); 5])).unwrap();
        r.until(|f| f.browser.rows.iter().any(|r| r.entry.name == "paper.pdf"));
        r.point(Some(r.item("paper.pdf")));
        (0..40).for_each(|_| r.frame());
        assert!(r.files.browser.large.as_ref().is_some_and(|l| l.reader.is_none()), "at the side it is not opened");
        let shows = |f: &Files, says: &str| {
            let j = f.browser.large_json();
            j["reads"] == json!(says) && j["pages"].as_array().unwrap().len() == if says.starts_with("Pages") { 2 } else { 1 } && f.browser.large.as_ref().unwrap().reader.as_ref().unwrap().ready()
        };
        r.press("paper.pdf");
        r.release();
        r.until(|f| shows(f, "Page 1 of 5"));
        assert_eq!(r.files.browser.large_json()["two"], json!(false));
        let flick = |r: &mut Rig, y: f32| {
            assert!(r.files.stick(1, (0.1, y)));
            r.frame();
            r.files.stick(1, (0.0, 0.0));
        };
        flick(&mut r, -1.0);
        r.until(|f| shows(f, "Page 2 of 5"));
        r.files.page_call("files.preview", r#"{"do":"pages"}"#).unwrap();
        r.until(|f| shows(f, "Pages 2–3 of 5"));
        flick(&mut r, -1.0);
        r.until(|f| shows(f, "Pages 4–5 of 5"));
        flick(&mut r, 1.0);
        r.until(|f| shows(f, "Pages 2–3 of 5"));
        // Put away and taken up again, it is open at the same page.
        (0..40).for_each(|_| r.frame());
        r.files.leave_enlarged(1);
        r.on = None;
        r.until(|f| f.browser.large.is_none());
        r.press("paper.pdf");
        r.release();
        r.until(|f| f.browser.large.as_ref().is_some_and(|l| l.reader.is_some()) && shows(f, "Pages 2–3 of 5"));
    }

    #[test]
    fn a_selected_file_that_goes_takes_its_preview_with_it() {
        let mut r = Rig::new("select-gone");
        r.press("new.txt");
        r.release();
        r.on = None;
        std::fs::remove_file(r.home("new.txt")).unwrap();
        r.until(|f| !f.enlarged() && f.browser.large.is_none());
        r.press("old.txt");
        r.release();
        assert!(r.files.enlarged());
        let visit = r.files.browser.visit;
        r.files.page_call("files.go", &json!({ "visit": visit, "to": "p0" }).to_string()).unwrap();
        assert!(!r.files.enlarged(), "another folder");
        r.until(|f| !f.browser.unread);
        r.files.show_page(false);
        assert!(!r.files.enlarged());
    }

    #[test]
    fn a_player_in_the_space_silences_the_preview_until_it_pauses() {
        let mut r = Rig::new("preview-quiet");
        let song = r.home("song.wav");
        std::fs::write(&song, [7; 4000]).unwrap();
        r.files.add(vec![song], Vec3::new(0.6, 1.2, -1.0), None, State::Resting, r.now, None);
        let id = *r.files.objects.keys().next().unwrap();
        r.frame();
        assert!(!r.files.browser.quiet, "it is closed");
        r.files.toggle_player(1, id);
        r.files.frame_page();
        assert!(r.files.browser.quiet);
        r.files.objects.get_mut(&id).unwrap().show.as_mut().unwrap().pause();
        r.files.frame_page();
        assert!(!r.files.browser.quiet);
        // A dashboard that can't be seen has no preview, even for a gun.
        r.files.show_preview(PreviewOwner::Gun, Some(r.home("old.txt")));
        r.files.show_large(false);
        let (now, icons, stores) = (r.now, r.files.icons.clone(), r.files.stage.stores.clone());
        r.files.browser.frame_large(&icons, &stores, now);
        assert!(r.files.browser.large.is_none());
    }

    #[test]
    fn a_song_under_the_laser_plays_in_the_preview() {
        let mut r = Rig::new("preview-song");
        let made = crate::film::tests::Folder::new("preview-song");
        let Some(p) = made.make("a.wav", "-f lavfi -i sine=d=2") else { return };
        let frame = |r: &mut Rig, file: Option<PathBuf>| {
            r.now += 1.0 / 90.0;
            r.files.browser.dragged = file;
            let (now, icons, stores) = (r.now, r.files.icons.clone(), r.files.stage.stores.clone());
            r.files.browser.frame_large(&icons, &stores, now);
            std::thread::sleep(Duration::from_millis(2));
        };
        for _ in 0..4000 {
            frame(&mut r, Some(p.clone()));
            if r.files.browser.large_json()["part"].as_f64() > Some(0.2) {
                break;
            }
        }
        let j = r.files.browser.large_json();
        assert!(j["film"] == true && j["part"].as_f64() > Some(0.2) && j["image"].is_null() && j["length"] == "0:02", "{j}");
        assert!(r.files.preview_film().is_none(), "nothing is laid over the icon");
        (0..60).for_each(|_| frame(&mut r, None));
        assert!(!r.files.browser.film.plays() && r.files.browser.large.is_none());
    }

    #[test]
    fn a_video_plays_in_the_preview_for_both_owners() {
        let mut r = Rig::new("preview-film");
        let made = crate::film::tests::Folder::new("preview-film");
        let Some(p) = made.make("a.mp4", "-f lavfi -i testsrc2=s=960x540:r=25:d=2 -c:v mpeg4") else { return };
        let bad = r.home("bad.mp4");
        std::fs::write(&bad, [7; 4000]).unwrap();
        for owner in [PreviewOwner::Gun, PreviewOwner::Browser] {
            let show = |r: &mut Rig, p: Option<PathBuf>| match owner {
                PreviewOwner::Gun => r.files.show_preview(PreviewOwner::Gun, p),
                PreviewOwner::Browser => r.files.browser.dragged = p,
            };
            // `frame_page` works out anew what is dragged.
            let frame = |r: &mut Rig, p: &Path| {
                r.now += 1.0 / 90.0;
                show(r, Some(p.into()));
                let (now, icons, stores) = (r.now, r.files.icons.clone(), r.files.stage.stores.clone());
                r.files.browser.frame_large(&icons, &stores, now);
                std::thread::sleep(Duration::from_millis(2));
            };
            frame(&mut r, &p);
            let j = r.files.browser.large_json();
            assert!(j["film"] == true && j["image"].is_null() && j["length"].is_null(), "{j}");
            let started = r.now;
            for _ in 0..4000 {
                frame(&mut r, &p);
                if r.files.preview_film().is_some() && r.files.browser.large_json()["part"].as_f64() > Some(0.2) {
                    break;
                }
            }
            assert!(r.now - started > 0.4);
            let j = r.files.browser.large_json();
            assert_eq!((j["length"].as_str(), j["image"]["id"].as_str(), j["image"]["hidden"].as_bool()), (Some("0:02"), Some("file:video"), Some(true)));
            assert_eq!(r.files.preview_film().unwrap().1.size, (768, 432));
            // A still picture of another shape keeps no place of its own, and one of this shape does.
            for (still, place, hidden) in [((500, 500), (768, 432), true), ((1920, 1080), (1920, 1080), false)] {
                r.files.browser.large.as_mut().unwrap().small = Some(("cover:77".into(), still));
                let j = r.files.browser.large_json();
                assert_eq!((&j["image"]["w"], &j["image"]["h"], &j["image"]["hidden"]), (&json!(place.0), &json!(place.1), &json!(hidden)));
            }
            r.files.browser.large.as_mut().unwrap().small = None;
            (0..600).for_each(|_| frame(&mut r, &bad));
            assert!(r.files.preview_film().is_none());
            assert!(r.files.browser.large_json()["image"].is_null(), "the icon, and not a word");
            show(&mut r, None);
        }
    }
}
