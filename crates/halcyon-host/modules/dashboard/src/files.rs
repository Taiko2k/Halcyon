//! The file manager page, and the large preview beside the file grid. The host keeps the
//! folder: its `Files` signal brings the names and pictures of the files in view, and this asks for
//! others as it scrolls (`files.view`) and for other folders (`files.go`). It never sees a path.
//!
//! What is on the page is offered as objects, so that the host knows what a laser is on. A press on
//! a file goes to the host, which opens it or takes it out; the rest is clicked here.

use halcyon_layout::spec::FILE_SHORTCUTS_RIGHT_PX;
use serde::Deserialize;
use serde_json::json;
use halcyon_proto::{Button, Command, CommandId, CommandKind, Hand, ObjectKind, ObjectRef, Output, PanelDesc, PanelId, PanelUpdate, Placement, PointerKind, Pose, SoundCue};
use halcyon_proto::Poses;
use halcyon_proto::display::{Fill, Primitive, Radii, Rect, Rgba, Shadow};
use halcyon_proto::object::ObjectUpdate;
use halcyon_ui::doc::{self, Block, Doc};
use halcyon_ui::{AlignItemsReexport as Align, Div, Fonts, Id, PanelSize, TextStyle, Theme, Ui, shorten};

use crate::drag::{Drag, Tilt, in_anchor};
use crate::model::MainFrame;

pub const PANEL: PanelId = PanelId(22);
pub const PREVIEW: PanelId = PanelId(33);
pub const SIGNAL: &str = "Files";
pub const PREVIEW_SIGNAL: &str = "Preview";
/// The text of a file, once for each; the other signal tells which one belongs to it.
pub const TEXT_SIGNAL: &str = "PreviewText";
/// The host shows a folder on the page.
pub const OPEN_SIGNAL: &str = "OpenFiles";

const MM: f32 = 0.001;
/// The preview has no plate, and that of the page (`files_plate` in the theme) is very faint: this
/// shadow in the shape of letters and symbols, its colour and blur in px, keeps them legible over a
/// bright sky or window. On the page its colour is `files_halo`.
pub(crate) const HALO: (Rgba, f32) = (Rgba([0, 0, 0, 225]), 3.6);
/// What is closest to the edge of the page has room for its shadow, px.
const EDGE: f32 = 10.0;
/// A shortcut, the bar with the way to the folder, and the line below the files, px.
const PLACE: f32 = FILE_SHORTCUTS_RIGHT_PX - EDGE;
const PLACE_ICON: f32 = 30.0;
const PLACE_GAP: f32 = 6.0;
/// Beside the shortcut of the folder that is shown, as in the system rail.
const MARKER: [f32; 2] = [4.0, 20.0];
const BAR_H: f32 = 48.0;
const FOOT_H: f32 = 26.0;
/// The button for a new folder, at the right end of the bar.
const NEW_W: f32 = 146.0;
const PILL_CHARS: usize = 20;
/// So wide is a character of a pill, at most, and its padding; pills that don't fit are left out.
const PILL_CHAR_W: f32 = 10.0;
const PILL_PAD: f32 = 16.0;

/// A file: the cell is never narrower than this, px.
const CELL_W: f32 = 148.0;
const CELL_H: f32 = 174.0;
const CELL_GAP: f32 = 4.0;
/// Files fade out over so much where there are more above or below, px.
const FADE: f32 = 44.0;
/// How much is left of a file that has an object out in the room.
const OUT: f32 = 0.25;
const PICTURE: f32 = 100.0;
const ICON: f32 = 66.0;
const NAME_CHARS: usize = 16;
/// Rows that are asked for above and below those in view.
const AHEAD: usize = 2;
const BAR_W: f32 = 6.0;
/// Where a drop would go, in the colours that file objects have for it.
const MOVES: &str = "#FF5C54";
const COPIES: &str = "#FFB86B";

/// The thumbstick held for longer than this, s, scrolls faster: by this much with each second, and
/// at most so much. A pause starts over.
const FASTER_AFTER: f32 = 0.7;
const FASTER: f32 = 1.8;
const FASTEST: f32 = 12.0;
const PAUSE_NS: u64 = 120_000_000;

/// The preview floats: there is no plate behind it. Its panel never changes its size, px. The picture
/// stands on a line that is always at the same height, with the name and the facts below, so these
/// stay where they are whatever the file is.
const LARGE: [f32; 2] = [LARGE_PICTURE[0] + 100.0, LARGE_PICTURE[1] + 250.0];
/// The one size to change. The host decodes for it (`FULL` in files/preview.rs, `LARGEST` in
/// film/hover.rs).
const LARGE_SIZE: f32 = 1.2;
const LARGE_PICTURE: [f32; 2] = [560.0 * LARGE_SIZE, 460.0 * LARGE_SIZE];
/// It grows upwards as much as downwards, px.
const LARGE_RISE: f32 = 460.0 * (LARGE_SIZE - 1.0) * 0.5;
/// From the panel's right edge, where the slider for its size has room, and its top.
const LARGE_PAD: [f32; 2] = [75.0, 18.0];
const LARGE_ICON: f32 = 150.0 * LARGE_SIZE;
/// Between picture, line and name: once above the line, once below.
const LARGE_STEP: f32 = 12.0;
/// Of the corners, for each px of the picture's longer side: the host cuts those of a film too.
const LARGE_CORNER: f32 = 0.022;
/// The text may be this wide beside a narrow picture.
const LARGE_TEXT: f32 = 380.0;
/// Sizes of the name and the facts, px.
const LARGE_NAME: f32 = 20.5;
const LARGE_FACTS: f32 = 15.5;
/// The same below a video in the middle, and how much of their light is left.
const FILM_TEXT: [f32; 2] = [13.0, 11.5];
const FILM_LIGHT: [f32; 2] = [0.55, 0.45];
/// It is turned to the user about its right edge, rad.
const LARGE_YAW: f32 = 0.35;
/// How far the preview's content edge stands in front of the shortcuts, m.
const LARGE_NEAR: f32 = 0.025;
/// From the head to the dashboard's curve, about: what is nearer is made smaller, to look the same.
const LARGE_FROM: f32 = 1.5;
const LARGE_SMALLER: f32 = 1.0 - LARGE_NEAR / LARGE_FROM;
/// In the middle it is further away or nearer than at the side, and still to look that much larger.
const CENTER_SCALE: f32 = CENTER_SIZE * CENTER_FROM / LARGE_FROM;
/// In the middle it looks so much larger than at the side, at first, and is so far from the eyes, m.
const CENTER_SIZE: f32 = 1.3;
const CENTER_FROM: f32 = 1.35;
/// The slider makes it this small and this large, for as long as Halcyon runs.
const SIZES: [f32; 2] = [0.6, 1.9];
/// The slider beside the lower end of the picture, px: its line from the picture's edge, how long that
/// is, and how far around it a laser still shows it.
const SIZE_X: f32 = 36.0;
const SIZE_H: f32 = 180.0;
const SIZE_HOLD: f32 = 24.0;
/// A press is meant for the slider only this close to its line, px, and for a button only this close
/// to that. Elsewhere there it is one beside the preview.
const SIZE_CLICK: f32 = 14.0;
const KEY_CLICK: f32 = 6.0;
/// It shows while the laser is so close to it, over the picture, and comes and goes in this time, ms.
const SIZE_NEAR: f32 = 110.0;
const SIZE_FADE_MS: f32 = 180.0;
/// The controls in the middle: small, between the line and the name. Their size, what is between them,
/// and between them and the line.
const KEY: f32 = 28.0;
const KEY_ICON: f32 = 15.0;
const KEY_GAP: f32 = 6.0;
const KEYS_STEP: f32 = 10.0;
const KEYS_TOP: f32 = LARGE_PAD[1] + LARGE_PICTURE[1] + LARGE_STEP + 3.0 + KEYS_STEP;
/// The line of a film can be taken hold of so far above and below it, px.
const LINE_HOLD: f32 = 10.0;
/// The trigger, held on the picture, moves the preview from here on, px.
const DRAG_FROM: f32 = 12.0;
/// The thumbstick moves a held preview by about this factor in a second (the host sends 900 px in
/// that time).
const PUSH: f32 = 2.2;
/// So long is the way there (`BACK_S` in the host's files/browser.rs).
const SWING_MS: f32 = 350.0;
/// When a picture of another shape comes in, it moves to the middle by this part each ms.
const SETTLE: f32 = 0.012;
/// The dashboard's height that is level with the eyes, m.
const EYES: f32 = 0.28;

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
struct Item {
    name: String,
    /// Size of a file, date of a folder.
    sub: String,
    folder: bool,
    icon: String,
    tint: String,
    image: Option<String>,
    /// It is in a hand.
    out: bool,
    /// Its preview is in the middle.
    #[serde(default)]
    selected: bool,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
struct Place {
    name: String,
    icon: String,
}

/// The host's `Files` signal.
#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
struct Listing {
    r#gen: u64,
    visit: u64,
    /// The file to begin with, after a visit.
    start: usize,
    crumbs: Vec<String>,
    places: Vec<Place>,
    place: Option<usize>,
    back: bool,
    forward: bool,
    total: usize,
    folders: usize,
    /// Place of the first of `items` in the folder.
    first: usize,
    items: Vec<Item>,
    message: String,
    /// What a drop would go to: `i3`, `c1`, `p0`, `shown`.
    target: Option<String>,
    moves: bool,
}

impl Listing {
    fn item(&self, i: usize) -> Option<&Item> {
        self.items.get(i.checked_sub(self.first)?)
    }

    /// "3 folders, 12 files".
    fn count(&self) -> String {
        let part = |n: usize, one: &str| match n {
            0 => None,
            1 => Some(format!("1 {one}")),
            n => Some(format!("{n} {one}s")),
        };
        [part(self.folders, "folder"), part(self.total - self.folders.min(self.total), "file")].into_iter().flatten().collect::<Vec<_>>().join(", ")
    }
}

/// How many crumbs are left out after the first one, so that the rest fits into `room` px.
fn left_out(crumbs: &[String], room: f32) -> usize {
    let width = |name: &String| name.chars().count().min(PILL_CHARS + 1) as f32 * PILL_CHAR_W + 2.0 * PILL_PAD + 6.0;
    let mut all: f32 = crumbs.iter().map(width).sum();
    let mut out = 0;
    // The first and the last always stay.
    while all > room && out + 2 < crumbs.len() {
        all -= width(&crumbs[out + 1]);
        if out == 0 {
            all += width(&"…".into());
        }
        out += 1;
    }
    out
}

/// Where the files are, px. The grid never has more nodes than are in view.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Grid {
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    columns: usize,
    cell_w: f32,
}

impl Grid {
    fn new(x: f32, y: f32, w: f32, h: f32) -> Self {
        let w = w.max(CELL_W);
        let columns = (((w - BAR_W) / (CELL_W + CELL_GAP)) as usize).max(1);
        let cell_w = (w - BAR_W - CELL_GAP) / columns as f32 - CELL_GAP;
        Self { x, y, w, h: h.max(1.0), columns, cell_w }
    }

    fn height(&self, total: usize) -> f32 {
        total.div_ceil(self.columns) as f32 * (CELL_H + CELL_GAP)
    }

    fn most(&self, total: usize) -> f32 {
        (self.height(total) - self.h).max(0.0)
    }

    /// Top left corner of a file in the grid's own px, before scrolling.
    fn at(&self, i: usize) -> [f32; 2] {
        [(i % self.columns) as f32 * (self.cell_w + CELL_GAP), (i / self.columns) as f32 * (CELL_H + CELL_GAP)]
    }

    /// The files in view, with `ahead` more rows on both sides.
    fn view(&self, scroll: f32, total: usize, ahead: usize) -> std::ops::Range<usize> {
        let row = CELL_H + CELL_GAP;
        let first = ((scroll / row).floor() as usize).saturating_sub(ahead);
        let end = ((scroll + self.h) / row).ceil() as usize + ahead;
        (first * self.columns).min(total)..(end * self.columns).min(total)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Target {
    Item(usize),
    Crumb(usize),
    Place(usize),
    Back,
    Forward,
    New,
}

pub struct FilePage {
    ui: Ui,
    list: Listing,
    targets: Vec<(Id, Target)>,
    /// Moves the files, as they are only built again when others come into view.
    sheet: Option<Id>,
    knob: Option<Id>,
    /// Shows the files, and lets them fade out at its edges.
    port: Option<Id>,
    /// The name of the shortcut that is pointed at.
    tag: Option<(usize, Id)>,
    built: std::ops::Range<usize>,
    grid: Grid,
    scroll: f32,
    /// The visit whose first file was gone to.
    started: u64,
    /// Since when the thumbstick scrolls, and when it last did, ns.
    held: Option<(u64, u64)>,
    pub now_ns: u64,
    asked: Option<(u64, usize, usize)>,
    pointer: Option<(Hand, f32, f32)>,
    offered: Vec<ObjectUpdate>,
    size_px: [f32; 2],
    rebuild: bool,
    sent: Option<(Pose, [f32; 2])>,
}

fn call(name: &str, args: serde_json::Value) -> Command {
    Command { id: CommandId(0), kind: CommandKind::Host { name: name.into(), args_json: args.to_string() } }
}

impl FilePage {
    pub fn new() -> Self {
        Self {
            ui: Ui::new(Theme::default(), Fonts::embedded(), PanelSize::Fit),
            list: Listing::default(),
            targets: Vec::new(),
            sheet: None,
            knob: None,
            port: None,
            tag: None,
            built: 0..0,
            grid: Grid::new(0.0, 0.0, CELL_W, CELL_H),
            scroll: 0.0,
            started: 0,
            held: None,
            now_ns: 0,
            asked: None,
            pointer: None,
            offered: Vec::new(),
            size_px: [0.0; 2],
            rebuild: true,
            sent: None,
        }
    }

    pub fn set_theme(&mut self, toml: &str) {
        let changed = if toml.trim().is_empty() { self.ui.set_theme(Theme::default()) } else { self.ui.reload_theme(toml).unwrap_or(false) };
        if changed {
            self.targets.clear();
            (self.sheet, self.knob, self.port, self.tag, self.rebuild) = (None, None, None, None, true);
        }
    }

    pub fn advance_motion(&mut self, dt_ms: f32) {
        self.ui.advance_motion(dt_ms);
    }

    /// The host forgot everything: it is all sent again.
    pub fn resend(&mut self) {
        (self.sent, self.asked, self.rebuild) = (None, None, true);
        self.offered.clear();
    }

    pub fn set_list(&mut self, json: &str) -> Result<(), String> {
        let new: Listing = serde_json::from_str(json).map_err(|e| format!("{SIGNAL}: {e}"))?;
        if new == self.list {
            return Ok(());
        }
        let visited = new.visit != self.list.visit;
        self.list = new;
        if visited {
            (self.scroll, self.held) = (0.0, None);
        }
        // The folder is read a little after it was gone to: go to the start once there is one.
        if self.started != self.list.visit && self.list.total > 0 {
            self.started = self.list.visit;
            self.scroll = self.grid.at(self.list.start)[1];
        }
        self.scroll = self.scroll.clamp(0.0, self.grid.most(self.list.total));
        self.rebuild = true;
        Ok(())
    }

    fn scroll_by(&mut self, dy: f32) {
        let began = self.held.filter(|h| self.now_ns.saturating_sub(h.1) < PAUSE_NS).map_or(self.now_ns, |h| h.0);
        self.held = Some((began, self.now_ns));
        let long = self.now_ns.saturating_sub(began) as f32 * 1e-9 - FASTER_AFTER;
        let faster = (1.0 + long.max(0.0) * FASTER).min(FASTEST);
        let to = (self.scroll + dy * faster).clamp(0.0, self.grid.most(self.list.total));
        if to != self.scroll {
            self.scroll = to;
            if self.grid.view(self.scroll, self.list.total, 0) == self.built { self.slide() } else { self.rebuild = true }
        }
    }

    fn knob_place(&self) -> Option<(f32, f32)> {
        let most = self.grid.most(self.list.total);
        let long = (self.grid.h * self.grid.h / self.grid.height(self.list.total)).max(36.0);
        (most > 0.0).then(|| (self.scroll / most * (self.grid.h - long), long))
    }

    /// The same files, further up or down.
    fn slide(&mut self) {
        if let Some(sheet) = self.sheet {
            self.ui.set_top(sheet, -self.scroll);
        }
        if let (Some(knob), Some((y, _))) = (self.knob, self.knob_place()) {
            self.ui.set_top(knob, y);
        }
        if let Some(port) = self.port {
            self.ui.set_fade(port, self.fade());
        }
        self.point();
    }

    /// Nothing fades at an end of the folder.
    fn fade(&self) -> [f32; 2] {
        [self.scroll, self.grid.most(self.list.total) - self.scroll].map(|more| more.clamp(0.0, FADE))
    }

    /// The name beside the shortcut that is pointed at. It takes no laser itself.
    fn name_place(&mut self) {
        let want = self.ui.hovered().and_then(|id| self.targets.iter().find(|t| t.0 == id)).and_then(|t| if let Target::Place(i) = t.1 { Some((i, t.0)) } else { None });
        if self.tag.map(|t| t.0) == want.map(|w| w.0) {
            return;
        }
        if let Some((_, tag)) = self.tag.take() {
            self.ui.remove(tag);
        }
        let Some((i, id)) = want else { return };
        self.ui.layout();
        let (r, root) = (self.ui.rect(id), self.ui.root());
        let place = Div::new().abs(Some(r.x + r.w + PLACE_GAP), Some(r.y + (r.h - crate::TIP_H) * 0.5), None, None);
        self.tag = Some((i, crate::tooltip(&mut self.ui, root, place, &self.list.places[i].name)));
    }

    /// Other things are under a laser that hasn't moved.
    fn point(&mut self) {
        if let Some((_, x, y)) = self.pointer {
            self.ui.layout();
            self.ui.pointer_move(x, y);
        }
    }

    fn lit(&self, name: &str) -> bool {
        self.list.target.as_deref() == Some(name)
    }

    fn build(&mut self) {
        self.rebuild = false;
        self.targets.clear();
        let [w, h] = self.size_px;
        let glow = self.ui.color(if self.list.moves { MOVES } else { COPIES });
        let gap = self.ui.dim("space.md");
        let left = EDGE + PLACE + gap;
        let top = EDGE + BAR_H + gap * 0.5;
        self.grid = Grid::new(left, top, w - left - EDGE, h - top - FOOT_H - gap * 0.5 - EDGE);
        self.scroll = self.scroll.clamp(0.0, self.grid.most(self.list.total));
        let (grid, scroll) = (self.grid, self.scroll);
        let (shown_lit, fade) = (self.lit("shown"), self.fade());
        self.tag = None;
        let ui = &mut self.ui;
        ui.set_halo(Some((ui.color("files_halo"), HALO.1)));
        ui.clear();
        let root = ui.root();
        // One faint sheet behind all of it. Not of glass: that is drawn again whenever the head moves.
        // It comes first and is as large as the page, so that it stays when the shortcuts fade.
        let (rim, color) = if shown_lit { (2.0, glow) } else { (1.0, ui.color("files_plate_rim")) };
        let plate = Div::new().size(w, h).radius(ui.dim("radius.lg")).fill(ui.fill("files_plate")).border(rim, color);
        let page = ui.add(root, plate);

        // Shortcuts.
        let side = ui.add(page, Div::new().abs(Some(EDGE), Some(EDGE), None, None).col().w(PLACE).gap(PLACE_GAP));
        for (i, p) in self.list.places.iter().enumerate() {
            let active = self.list.place == Some(i);
            let mut spot = Div::new().size(PLACE, PLACE).no_shrink().center().radius(PLACE * 0.5)
                .hover(ui.fill("hover_fill")).press(ui.fill("press_fill")).lift(crate::LIFT);
            if self.list.target.as_deref() == Some(&format!("p{i}")[..]) {
                spot = spot.border(3.0, glow);
            }
            let spot = ui.add(side, spot);
            ui.icon(spot, &p.icon, PLACE_ICON, Some(if active { "rail_icon_active" } else { "rail_icon" }));
            if active {
                let mark = Div::new().abs(None, Some((PLACE - MARKER[1]) * 0.5), Some(0.0), None).size(MARKER[0], MARKER[1]).radius(MARKER[0] * 0.5);
                ui.add(spot, mark.fill(ui.fill("rail_icon_active")));
            }
            self.targets.push((spot, Target::Place(i)));
        }

        // Back, forward, and the way here.
        let bar = ui.add(page, Div::new().abs(Some(grid.x), Some(EDGE), None, None).row().items(Align::CENTER).size(grid.w, BAR_H).gap(6.0));
        for (icon, target, on) in [("icon:chevron-left", Target::Back, self.list.back), ("icon:chevron-right", Target::Forward, self.list.forward)] {
            let mut b = Div::new().size(BAR_H, BAR_H).no_shrink().center().radius(BAR_H * 0.5);
            if on {
                b = b.hover(ui.fill("hover_fill")).press(ui.fill("press_fill"));
            }
            let b = ui.add(bar, b);
            ui.icon(b, icon, 24.0, Some(if on { "text" } else { "#E9EEF566" }));
            if on {
                self.targets.push((b, target));
            }
        }
        let out = left_out(&self.list.crumbs, grid.w - 2.0 * (BAR_H + 6.0) - NEW_W - 6.0);
        for (i, name) in self.list.crumbs.iter().enumerate() {
            // The dots stand for the last one that is left out.
            if i > 0 && i < out {
                continue;
            }
            let name = if out > 0 && i == out { "…".to_string() } else { shorten(name, PILL_CHARS) };
            let last = i + 1 == self.list.crumbs.len();
            let mut pill = Div::new().row().items(Align::CENTER).h(40.0).no_shrink().pad_xy(PILL_PAD, 0.0).radius(20.0)
                .fill(ui.fill(if last { "hover_fill_strong" } else { "hover_fill" })).hover(ui.fill("press_fill")).press(ui.fill("press_fill"));
            if self.list.target.as_deref() == Some(&format!("c{i}")[..]) || last && shown_lit {
                pill = pill.border(3.0, glow);
            }
            let pill = ui.add(bar, pill);
            ui.label(pill, &name, if last { "label_selected" } else { "label" });
            self.targets.push((pill, Target::Crumb(i)));
        }
        let new = Div::new().abs(None, Some(4.0), Some(0.0), None).row().center().gap(8.0).size(NEW_W, 40.0).radius(20.0)
            .fill(ui.fill("hover_fill")).hover(ui.fill("press_fill")).press(ui.fill("press_fill"));
        let new = ui.add(bar, new);
        ui.icon(new, "file:folder-new", 22.0, Some("text"));
        ui.label(new, "New folder", "label");
        self.targets.push((new, Target::New));

        // The files: only those in view.
        let port = ui.add(page, Div::new().abs(Some(grid.x), Some(grid.y), None, None).size(grid.w, grid.h).clip());
        ui.set_fade(port, fade);
        self.port = Some(port);
        (self.sheet, self.knob) = (None, None);
        self.built = grid.view(scroll, self.list.total, 0);
        if self.list.total > 0 {
            let sheet = ui.add(port, Div::new().abs(Some(0.0), Some(-scroll), None, None).size(grid.w, grid.height(self.list.total)));
            self.sheet = Some(sheet);
            // Lighter than on a card.
            let quiet = TextStyle { color: ui.color("secondary"), ..ui.text_style("media_time") };
            for i in self.built.clone() {
                let [x, y] = grid.at(i);
                let mut cell = Div::new().abs(Some(x), Some(y), None, None).col().items(Align::CENTER).size(grid.cell_w, CELL_H).pad_xy(4.0, 6.0).gap(1.0).radius(ui.dim("radius.lg"));
                let Some(item) = self.list.item(i) else {
                    // Its name is on its way.
                    ui.add(sheet, cell);
                    continue;
                };
                cell = cell.hover(ui.fill("hover_fill")).press(ui.fill("press_fill"));
                if self.list.target.as_deref() == Some(&format!("i{i}")[..]) {
                    cell = cell.border(3.0, glow).fill(ui.fill("hover_fill"));
                }
                if item.selected {
                    cell = cell.border(2.0, ui.color("rail_icon_active")).fill(ui.fill("hover_fill_strong"));
                }
                let cell = ui.add(sheet, cell);
                let top = ui.add(cell, Div::new().size(PICTURE, PICTURE).no_shrink().center());
                let left = if item.out { OUT } else { 1.0 };
                let faint = |c: Rgba| { let [r, g, b, a] = c.with_alpha(left).0; format!("#{r:02X}{g:02X}{b:02X}{a:02X}") };
                match &item.image {
                    // A tint only makes a picture see-through.
                    Some(id) => ui.icon(top, id, PICTURE, item.out.then(|| faint(Rgba([255; 4]))).as_deref()),
                    None => {
                        let tint = faint(ui.color(&item.tint));
                        ui.icon(top, &item.icon, ICON, Some(&tint))
                    }
                };
                let (name, sub) = (ui.text_style("app_name"), quiet.clone());
                let name = TextStyle { color: name.color.with_alpha(left), ..name };
                let sub = TextStyle { color: sub.color.with_alpha(left), ..sub };
                for line in crate::pages::two_lines(&item.name, NAME_CHARS).iter().filter(|l| !l.is_empty()) {
                    ui.label_styled(cell, line, name.clone(), 0.0, false);
                }
                ui.label_styled(cell, &item.sub, sub, 0.0, false);
                self.targets.push((cell, Target::Item(i)));
            }
        } else if !self.list.message.is_empty() {
            let middle = ui.add(port, Div::new().size(grid.w, grid.h).col().center().gap(14.0));
            ui.icon(middle, "file:folder-full", 64.0, Some("secondary"));
            ui.label(middle, &self.list.message, "help");
        }
        if let Some((y, long)) = self.knob_place() {
            let fill = self.ui.fill("scrollbar");
            let track = self.ui.add(page, Div::new().abs(Some(grid.x + grid.w - BAR_W), Some(grid.y), None, None).size(BAR_W, grid.h));
            self.knob = Some(self.ui.add(track, Div::new().abs(None, Some(y), Some(0.0), None).size(BAR_W, long).radius(BAR_W * 0.5).fill(fill)));
        }
        let ui = &mut self.ui;
        let foot = ui.add(page, Div::new().abs(Some(grid.x), None, None, Some(EDGE)).row().items(Align::CENTER).size(grid.w, FOOT_H));
        let quiet = TextStyle { color: ui.color("secondary"), ..ui.text_style("media_time") };
        ui.label_styled(foot, &self.list.count(), quiet, 0.0, false);
        self.point();
    }

    fn target_at(&self, id: Option<Id>) -> Option<Target> {
        self.targets.iter().find(|t| Some(t.0) == id).map(|t| t.1)
    }

    pub fn pointer(&mut self, hand: Hand, x: f32, y: f32, kind: PointerKind, out: &mut Output) {
        let events = match kind {
            PointerKind::Enter | PointerKind::Move => {
                self.pointer = Some((hand, x, y));
                self.ui.pointer_move(x, y)
            }
            PointerKind::Leave if self.pointer.is_none_or(|p| p.0 == hand) => {
                self.pointer = None;
                self.ui.pointer_leave()
            }
            PointerKind::Down(Button::Primary) => {
                self.pointer = Some((hand, x, y));
                let mut events = self.ui.pointer_move(x, y);
                events.extend(self.ui.pointer_down());
                events
            }
            PointerKind::Up(Button::Primary) => {
                let mut events = if x >= 0.0 { self.ui.pointer_move(x, y) } else { self.ui.pointer_leave() };
                events.extend(self.ui.pointer_up());
                events
            }
            PointerKind::Scroll { dy, .. } => return self.scroll_by(dy),
            _ => return,
        };
        let sound = |out: &mut Output, cue| out.commands.push(Command { id: CommandId(0), kind: CommandKind::Sound { hand, cue } });
        for e in events {
            match e {
                halcyon_ui::Event::Click(id) => {
                    let to = match self.target_at(Some(id)) {
                        Some(Target::Back) => "back".into(),
                        Some(Target::Forward) => "forward".into(),
                        Some(Target::Crumb(i)) => format!("c{i}"),
                        Some(Target::Place(i)) => format!("p{i}"),
                        Some(Target::New) => {
                            sound(out, SoundCue::Click);
                            let hand = if hand == Hand::Left { 0 } else { 1 };
                            out.commands.push(call("files.new", json!({ "visit": self.list.visit, "hand": hand })));
                            continue;
                        }
                        // The host sees to those.
                        Some(Target::Item(_)) | None => continue,
                    };
                    sound(out, SoundCue::Click);
                    out.commands.push(call("files.go", json!({ "visit": self.list.visit, "to": to })));
                }
                halcyon_ui::Event::HoverChanged(Some(id)) if self.target_at(Some(id)).is_some() => sound(out, SoundCue::Hover),
                _ => {}
            }
        }
    }

    /// The parts of the page that a laser can be on. Names are not in there: context goes to agents.
    fn objects(&mut self) -> Vec<ObjectUpdate> {
        self.ui.layout();
        let g = self.grid;
        self.targets.iter().filter_map(|(id, target)| {
            let r = self.ui.rect(*id);
            let (mut top, mut bottom) = (r.y, r.y + r.h);
            let (id, label) = match target {
                Target::Item(i) => {
                    // Only the part in view.
                    (top, bottom) = (top.max(g.y), bottom.min(g.y + g.h));
                    let folder = self.list.item(*i).is_some_and(|i| i.folder);
                    (format!("files:i:{}:{i}", self.list.r#gen), if folder { "a folder" } else { "a file" })
                }
                Target::Crumb(i) => (format!("files:c:{}:{i}", self.list.visit), "a folder on the way here"),
                Target::Place(i) => (format!("files:p:{}:{i}", self.list.visit), "a shortcut"),
                Target::Back => ("files:back".into(), "back"),
                Target::Forward => ("files:forward".into(), "forward"),
                Target::New => ("files:new".into(), "new folder"),
            };
            (bottom > top).then(|| ObjectUpdate::OfferOnPanel {
                panel: PANEL,
                rect: [r.x, top, r.w, bottom - top],
                object: ObjectRef { kind: ObjectKind::Other("control".into()), id, label: format!("file manager / {label}") },
            })
        }).collect()
    }

    fn offer(&mut self, now: Vec<ObjectUpdate>, out: &mut Output) {
        fn object(u: &ObjectUpdate) -> Option<&ObjectRef> {
            if let ObjectUpdate::OfferOnPanel { object, .. } = u { Some(object) } else { None }
        }
        let kept: std::collections::HashSet<&str> = now.iter().filter_map(object).map(|o| o.id.as_str()).collect();
        let gone = self.offered.iter().filter_map(object).filter(|o| !kept.contains(o.id.as_str()));
        out.objects.extend(gone.map(|o| ObjectUpdate::Withdraw { object: o.clone() }));
        out.objects.extend(now.iter().filter(|u| !self.offered.contains(u)).cloned());
        self.offered = now;
    }

    pub fn output(&mut self, open: bool, frame: &MainFrame, out: &mut Output) {
        if !open {
            if self.sent.take().is_some() {
                out.panels.push(PanelUpdate::Remove { id: PANEL });
                self.offer(Vec::new(), out);
                self.ui.clear();
                self.targets.clear();
                (self.sheet, self.knob, self.port, self.tag) = (None, None, None, None);
                (self.pointer, self.asked, self.held) = (None, None, None);
                self.rebuild = true;
            }
            return;
        }
        let size = [(frame.size.x / MM).round().max(750.0), (frame.size.y / MM).round()];
        if size != self.size_px {
            (self.size_px, self.sent, self.rebuild) = (size, None, true);
        }
        if self.rebuild {
            self.build();
        }
        self.name_place();
        let display = self.ui.update().cloned().or_else(|| self.sent.is_none().then(|| self.ui.current().cloned()).flatten());
        let (pose, width_m) = frame.page(size);
        let placement = Placement::Anchor(pose);
        if let Some(display) = display {
            let objects = self.objects();
            self.offer(objects, out);
            out.panels.push(if self.sent.is_none() {
                PanelUpdate::Set { id: PANEL, desc: PanelDesc { width_m, placement, display, interactive: true, accepts: Vec::new() } }
            } else {
                PanelUpdate::Display { id: PANEL, display }
            });
        }
        if self.sent.is_some_and(|s| s.0 != pose) {
            out.panels.push(PanelUpdate::Place { id: PANEL, placement });
        }
        self.sent = Some((pose, size));
        let view = self.grid.view(self.scroll, self.list.total, AHEAD);
        let ask = (self.list.r#gen, view.start, view.len());
        if self.list.total > 0 && self.asked != Some(ask) {
            self.asked = Some(ask);
            out.commands.push(call("files.view", json!({ "gen": ask.0, "first": ask.1, "count": ask.2 })));
        }
    }
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
struct Image {
    id: String,
    w: f32,
    h: f32,
    /// It only keeps the place: the host lays a film of another shape over it.
    #[serde(default)]
    hidden: bool,
}

/// On the card that a text is shown on, px: beside and above it, and where it fades out.
const TEXT_PAD: [f32; 2] = [32.0, 26.0];
const TEXT_FADE: f32 = 48.0;
/// Scrolled for so long, ms, a text goes faster and faster, up to this factor. A pause so long ends it.
const RUSH_AFTER_MS: f32 = 1000.0;
const RUSH: f32 = 30.0;
const RUSH_PAUSE_MS: f32 = 60.0;

/// The host's `PreviewText` signal.
#[derive(Deserialize)]
struct Text {
    id: u64,
    /// The first one begins it, and the others go on.
    #[serde(default)]
    part: usize,
    blocks: Vec<Block>,
    more: Option<String>,
}

struct Written {
    id: u64,
    doc: Doc,
    empty: bool,
    scroll: f32,
}

fn doc_style() -> doc::Style {
    let c = |s: &str| Rgba::from_hex(s).unwrap();
    doc::Style {
        size: 18.0, line: 26.0, heads: [(30.0, 38.0), (24.0, 32.0), (20.0, 28.0), (18.0, 26.0)], code: 15.5, code_line: 22.0, gap: 13.0, item_gap: 4.0, indent: 26.0,
        ink: c("#F1EEF7"), strong: c("#FFFFFF"), quiet: c("#B9B5C1"), accent: c("#CBB5FB"), link: c("#B898FA"), plate: c("#1E1D23"), rule: c("#3B3A42"),
    }
}

/// The host's `Preview` signal; an empty one takes the preview away.
#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default)]
struct File {
    name: String,
    label: String,
    size: String,
    date: String,
    icon: String,
    tint: String,
    image: Option<Image>,
    /// The number of its text, which is shown in place of a picture.
    text: Option<u64>,
    /// It may still get a picture.
    pending: bool,
    /// A video, which the host plays in the picture's place, or a sound file. How far it is (0 to 1),
    /// and how long.
    film: bool,
    part: f32,
    length: Option<String>,
    /// A document: at which page it is, or why it can't be read. `part` is how far that is.
    reads: Option<String>,
    /// Its pages that are open, from left to right, and whether that is two at a time; none: it has
    /// only one.
    pages: Vec<Image>,
    two: Option<bool>,
    /// It is selected: the preview is in the middle, or on its way there.
    center: bool,
    /// For the controls there: the length of a film, s, whether it is not paused, and whether there
    /// are files before and after this one.
    seconds: Option<f64>,
    runs: bool,
    previous: bool,
    next: bool,
    /// The dashboard is bent on this radius, m.
    curve: f32,
}

impl File {
    /// Two pages as one picture, px of the higher one.
    fn spread(&self) -> Option<Image> {
        let [a, b] = &self.pages[..] else { return None };
        let h = a.h.max(b.h);
        (a.h > 0.0 && b.h > 0.0).then(|| Image { id: a.id.clone(), w: a.w * h / a.h + b.w * h / b.h, h, hidden: false })
    }

    /// All but what changes while it plays.
    fn shape(&self) -> Self {
        Self { part: if self.part > 0.0 { 1.0 } else { 0.0 }, reads: self.reads.as_ref().map(|_| String::new()), runs: false, curve: 0.0, ..self.clone() }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Key {
    Previous,
    Toggle,
    Next,
    Restart,
    Pages,
}

/// What the trigger is held on.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Held {
    /// The line of a film, at this part of the whole.
    Line(f32),
    /// The slider for the size: where the laser was, m up from the middle of the picture, and the size.
    Size { from: f32, was: f32 },
    /// Nothing that is to be seen: the preview goes back.
    Beside,
    /// The picture, from this point: it goes with the laser once that has moved.
    Picture(f32, f32),
    /// A key, or anything else on it.
    Other,
}

/// The parts of the preview that change by themselves.
#[derive(Default)]
struct Parts {
    /// The picture, the line with the controls, and the text, px. A click anywhere else is beside the
    /// preview, also in a corner between them.
    picture: Option<Rect>,
    controls: Option<Rect>,
    text: Option<Rect>,
    line: Option<Id>,
    fill: Option<Id>,
    knob: Option<Id>,
    toggle: Option<Id>,
    facts: Option<Id>,
    clock: Option<Id>,
    /// The line and the knob of the slider for the size.
    size: Option<[Id; 2]>,
    keys: Vec<(Id, Key)>,
}

/// The large preview: the picture of a file, or its icon, and what is known about it.
pub struct Preview {
    dashboard_hidden: bool,
    picture_only: bool,
    ui: Ui,
    file: Option<File>,
    text: Option<Written>,
    /// The text is to be drawn again.
    moved_text: bool,
    /// Its scrolling: which way, for how long, and since when not, ms.
    rush: (f32, f32, f32),
    rebuild: bool,
    sent: Option<Pose>,
    /// How far it is on its way from the side to the middle, 0 to 1.
    way: f32,
    /// The middle of the picture and its text from that of the panel, px: where it is, and where it is to go.
    offset: glam::Vec2,
    offset_to: glam::Vec2,
    parts: Parts,
    /// The width that the host knows, m, and whether lasers end on it.
    width: f32,
    solid: bool,
    /// How large the user wants it in the middle; 1: as at first.
    size: f32,
    /// How much of the slider for that is there, 0 to 1.
    size_light: f32,
    size_shown: Option<(f32, f32)>,
    /// The hand whose laser is on it, and where, px.
    pointer: Option<(Hand, f32, f32)>,
    held: Option<(Hand, Held)>,
    /// Moved by a hand, which holds this button.
    grab: Option<(Drag, Button)>,
    /// Where the user has put it: the middle of what it shows. Until it goes back.
    moved: Option<(glam::Vec3, glam::Quat)>,
    /// It has been at the file manager or behind it, and the host knows.
    behind: bool,
}

impl Default for Preview {
    fn default() -> Self {
        let ui = Ui::new(Theme::default(), Fonts::embedded(), PanelSize::Fit);
        Self {
            ui, dashboard_hidden: false, picture_only: false, file: None, text: None, moved_text: false, rush: (0.0, 0.0, 0.0), rebuild: true, sent: None, way: 0.0, offset: glam::Vec2::ZERO, offset_to: glam::Vec2::ZERO, parts: Parts::default(), width: 0.0, solid: false,
            size: 1.0, size_light: 0.0, size_shown: None, pointer: None, held: None, grab: None, moved: None, behind: false,
        }
    }
}

/// Until the length of a film is known, its place is kept.
fn length_of(f: &File) -> &str {
    f.length.as_deref().unwrap_or(if f.film { "–:––" } else { "" })
}

/// Where a film in the middle is, and how long.
fn clock_of(f: &File, part: f32) -> String {
    let length = length_of(f);
    f.seconds.map_or(length.into(), |s| format!("{} / {length}", crate::media::time_text((s * 1000.0 * f64::from(part)) as u64)))
}

/// The line below the name. In the middle the length of a film is with its clock.
fn facts_of(f: &File) -> String {
    let length = if f.center && f.film { "" } else { length_of(f) };
    let wide = f.spread().as_ref().or(f.image.as_ref()).is_none_or(|i| i.id == f.icon || i.w * (LARGE_PICTURE[0] / i.w).min(LARGE_PICTURE[1] / i.h) >= 420.0);
    let day = f.date.split(',').next().filter(|_| (!f.film || f.icon == "file:audio") && wide).unwrap_or_default();
    let page = f.reads.as_deref().unwrap_or_default();
    [&f.label, page, length, &f.size, day].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join("  ·  ")
}

/// About where the user looks from, for the middle of the page.
fn eyes(page: glam::Vec3) -> glam::Vec3 {
    glam::Vec3::new(page.x, EYES, page.z + LARGE_FROM)
}

/// The host bends what hangs on the dashboard around the user, on this radius (`bend` in its
/// xr/surface.rs). This is where a pose ends up.
fn bent((pos, rot): (glam::Vec3, glam::Quat), radius: f32) -> (glam::Vec3, glam::Quat) {
    if radius <= 0.0 {
        return (pos, rot);
    }
    let (angle, middle) = (pos.x / radius, halcyon_layout::spec::MAIN_AREA_OFFSET.z + radius);
    let (sin, cos) = angle.sin_cos();
    let far = middle - pos.z;
    (glam::Vec3::new(far * sin, pos.y, middle - far * cos), glam::Quat::from_rotation_y(-angle) * rot)
}

/// The pose that ends up there.
fn unbent((pos, rot): (glam::Vec3, glam::Quat), radius: f32) -> (glam::Vec3, glam::Quat) {
    if radius <= 0.0 {
        return (pos, rot);
    }
    let middle = halcyon_layout::spec::MAIN_AREA_OFFSET.z + radius;
    let angle = pos.x.atan2(middle - pos.z);
    (glam::Vec3::new(angle * radius, pos.y, middle - pos.x.hypot(middle - pos.z)), glam::Quat::from_rotation_y(angle) * rot)
}

impl Preview {
    pub fn set_theme(&mut self, toml: &str) {
        let changed = if toml.trim().is_empty() { self.ui.set_theme(Theme::default()) } else { self.ui.reload_theme(toml).unwrap_or(false) };
        self.rebuild |= changed;
    }

    pub fn resend(&mut self) {
        (self.sent, self.rebuild) = (None, true);
    }

    pub fn advance(&mut self, dt_ms: f32) {
        self.ui.advance_motion(dt_ms);
        // How long it has been scrolled without a pause.
        (self.rush.1, self.rush.2) = if self.rush.2 > RUSH_PAUSE_MS { (0.0, self.rush.2) } else { (self.rush.1 + dt_ms, self.rush.2 + dt_ms) };
        let Some(f) = &self.file else {
            (self.way, self.size_light) = (0.0, 0.0);
            return;
        };
        let step = dt_ms / SWING_MS;
        self.way = (self.way + if f.center { step } else { -step }).clamp(0.0, 1.0);
        // At rest another picture is in its place at once.
        let part = if self.way > 0.0 && self.way < 1.0 { (dt_ms * SETTLE).min(1.0) } else { 1.0 };
        self.offset += (self.offset_to - self.offset) * part;
        if self.offset.distance(self.offset_to) < 0.5 {
            self.offset = self.offset_to;
        }
        if self.way == 0.0 {
            self.moved = None;
        }
        let light = dt_ms / SIZE_FADE_MS;
        self.size_light = (self.size_light + if self.near_size() { light } else { -light }).clamp(0.0, 1.0);
    }

    pub fn set_file(&mut self, json: &str) -> Result<(), String> {
        let new: File = serde_json::from_str(json).map_err(|e| format!("{PREVIEW_SIGNAL}: {e}"))?;
        let new = Some(new).filter(|f| !f.name.is_empty());
        self.rebuild |= new.as_ref().map(File::shape) != self.file.as_ref().map(File::shape);
        if new.as_ref().is_none_or(|n| !n.center || self.file.as_ref().is_some_and(|f| f.name != n.name)) {
            self.held = None;
        }
        if new.as_ref().is_none_or(|n| !n.center) {
            (self.pointer, self.grab, self.behind) = (None, None, false);
        }
        self.file = new;
        self.tick();
        Ok(())
    }

    pub fn set_text(&mut self, json: &str) -> Result<(), String> {
        let t: Text = serde_json::from_str(json).map_err(|e| format!("{TEXT_SIGNAL}: {e}"))?;
        let empty = t.blocks.is_empty();
        let mut blocks = t.blocks;
        if let Some(more) = t.more {
            let of = |kind| Block { kind, depth: 0, quote: 0, marker: None };
            blocks.push(of(doc::Kind::Rule));
            blocks.push(of(doc::Kind::Text(vec![doc::Span { text: more, struck: false, ..Default::default() }])));
        }
        if t.part > 0 {
            if let Some(w) = self.text.as_mut().filter(|w| w.id == t.id) {
                w.doc.extend(blocks);
                self.moved_text = true;
            }
            return Ok(());
        }
        let mut doc = Doc::new(blocks, doc_style(), LARGE_PICTURE[0] - 2.0 * TEXT_PAD[0]);
        doc.reach(&mut self.ui.fonts, LARGE_PICTURE[1] * 1.5);
        self.text = Some(Written { id: t.id, doc, empty, scroll: 0.0 });
        self.rebuild = true;
        Ok(())
    }

    /// The text of the file that is shown.
    fn written(&self) -> Option<&Written> {
        self.text.as_ref().filter(|t| self.file.as_ref().is_some_and(|f| f.text == Some(t.id)))
    }

    fn scroll_text(&mut self, dy: f32) {
        if self.written().is_none() {
            return;
        }
        // Held for longer it goes faster, as a long text would never end.
        let way = dy.signum();
        if way != self.rush.0 {
            self.rush = (way, 0.0, 0.0);
        }
        self.rush.2 = 0.0;
        let dy = dy * (1.0 + ((self.rush.1 - RUSH_AFTER_MS).max(0.0) / 1000.0 * 2.0).powi(2)).min(RUSH);
        let t = self.text.as_mut().unwrap();
        let view = LARGE_PICTURE[1] - 2.0 * TEXT_PAD[1];
        t.doc.reach(&mut self.ui.fonts, t.scroll + dy + 2.0 * view);
        let to = (t.scroll + dy).clamp(0.0, (t.doc.height() - view).max(0.0));
        self.moved_text |= to != t.scroll;
        t.scroll = to;
    }

    /// The text over its card.
    fn draw_text(&self, out: &mut Vec<Primitive>) {
        let (Some(t), Some(card)) = (self.written(), self.parts.picture) else { return };
        let view = card.h - 2.0 * TEXT_PAD[1];
        let more = t.doc.about() - t.scroll - view;
        // The text goes on under the edge of the card, but for the margin.
        let rect = Rect::new(card.x + 1.0, card.y + 6.0, card.w - 2.0, card.h - 12.0);
        out.push(Primitive::PushFade { rect, top: t.scroll.min(TEXT_PAD[1]), bottom: more.clamp(0.0, TEXT_FADE) });
        t.doc.draw([card.x + TEXT_PAD[0], card.y], t.scroll - TEXT_PAD[1], card.h, out);
        out.push(Primitive::PopClip);
        if self.centered() && t.doc.about() > view {
            let bar = |y: f32, h: f32, a: f32| Primitive::Rect { rect: Rect::new(card.right() - 16.0, y, 6.0, h), radii: Radii::all(3.0), fill: Fill::Solid(Rgba::from_hex("#F1EEF7").unwrap().with_alpha(a)), border: None, shadow: None };
            let (top, room) = (card.y + 16.0, card.h - 32.0);
            let long = (room * view / t.doc.about()).clamp(28.0, room);
            let part = (t.scroll / (t.doc.about() - view)).clamp(0.0, 1.0);
            out.extend([bar(top, room, 0.06), bar(top + (room - long) * part, long, 0.38)]);
        }
    }

    pub fn dashboard(&mut self, visible: bool) {
        self.dashboard_hidden = !visible;
    }

    /// The dashboard is hidden: nothing is held any more.
    pub fn hidden(&mut self) {
        (self.pointer, self.held, self.grab) = (None, None, None);
        self.ui.pointer_leave();
        self.ui.pointer_up();
    }

    fn centered(&self) -> bool {
        self.file.as_ref().is_some_and(|f| f.center)
    }

    /// The slider for the size, with what is around it, px: a laser on its way there still shows it.
    fn size_rect(&self) -> Option<Rect> {
        let p = self.parts.picture?;
        Some(Rect::new(p.right(), p.bottom() - SIZE_H - SIZE_HOLD, SIZE_X + SIZE_HOLD, SIZE_H + 2.0 * SIZE_HOLD))
    }

    /// Where a press takes hold of that slider.
    fn size_grip(&self) -> Option<Rect> {
        let p = self.parts.picture?;
        Some(Rect::new(p.right() + SIZE_X - SIZE_CLICK, p.bottom() - SIZE_H - SIZE_CLICK, 2.0 * SIZE_CLICK, SIZE_H + 2.0 * SIZE_CLICK))
    }

    /// On nothing that is to be seen, though the laser ends here.
    fn beside(&self, x: f32, y: f32) -> bool {
        let near_key = |k: &(Id, Key)| {
            let r = self.ui.rect(k.0);
            Rect::new(r.x - KEY_CLICK, r.y - KEY_CLICK, r.w + 2.0 * KEY_CLICK, r.h + 2.0 * KEY_CLICK).contains(x, y)
        };
        ![self.parts.picture, self.parts.text, self.line_rect(), self.size_grip()].into_iter().flatten().any(|r| r.contains(x, y)) && !self.parts.keys.iter().any(near_key)
    }

    fn near_size(&self) -> bool {
        if !self.centered() {
            return false;
        }
        match (self.held, self.pointer, self.size_rect()) {
            (Some((_, Held::Size { .. })), ..) => true,
            (Some(_), ..) => false,
            (None, Some((_, x, y)), Some(r)) => Rect::new(r.x - SIZE_NEAR, r.y - SIZE_HOLD, r.w + SIZE_NEAR, r.h + 2.0 * SIZE_HOLD).contains(x, y),
            _ => false,
        }
    }

    /// The line of a film, with what is around it.
    fn line_rect(&self) -> Option<Rect> {
        let f = self.file.as_ref().filter(|f| f.center && f.film && f.seconds.is_some())?;
        let (r, _) = (self.ui.rect(self.parts.line?), f);
        Some(Rect::new(r.x - 6.0, r.y - LINE_HOLD, r.w + 12.0, r.h + 2.0 * LINE_HOLD))
    }

    /// What changes while a film plays is only put in, so that a press on it goes on.
    fn tick(&mut self) {
        if self.rebuild {
            return;
        }
        let Some(f) = &self.file else { return };
        let part = if let Some((_, Held::Line(part))) = self.held { part } else { f.part.min(1.0) };
        let lit = matches!(self.held, Some((_, Held::Line(_)))) || self.held.is_none() && self.pointer.zip(self.line_rect()).is_some_and(|((_, x, y), r)| r.contains(x, y));
        if let Some(line) = self.parts.line {
            let w = self.ui.rect(line).w;
            if let Some(knob) = self.parts.knob {
                self.ui.set_style(knob, |s| s.inset.left = Div::new().abs(Some(w * part - 7.0), None, None, None).style.inset.left);
                self.ui.set_fill(knob, lit.then(|| Fill::Solid(Rgba::from_hex("#FFFFFF").unwrap())));
            }
        }
        if let Some(fill) = self.parts.fill {
            self.ui.set_style(fill, |s| s.size.width = Div::new().w_pct(part).style.size.width);
        }
        if let Some(toggle) = self.parts.toggle {
            self.ui.set_icon(toggle, if f.runs { "icon:pause" } else { "icon:play" }, Some("icon"));
        }
        if let Some(facts) = self.parts.facts {
            self.ui.set_text(facts, &facts_of(f));
        }
        if let Some(clock) = self.parts.clock {
            self.ui.set_text(clock, &clock_of(f, part));
        }
    }

    fn draw_size(&mut self) {
        let Some([line, knob]) = self.parts.size else { return };
        let now = (self.size, self.size_light);
        if self.size_shown.replace(now) == Some(now) {
            return;
        }
        let white = |a: f32| (a > 0.0).then(|| Fill::Solid(Rgba::from_hex("#FFFFFF").unwrap().with_alpha(a)));
        self.ui.set_fill(line, white(0.3 * self.size_light));
        self.ui.set_fill(knob, white(0.75 * self.size_light));
        let up = (self.size / SIZES[0]).ln() / (SIZES[1] / SIZES[0]).ln();
        let top = SIZE_H * (1.0 - up) - 8.0;
        self.ui.set_style(knob, |s| s.inset.top = Div::new().abs(None, Some(top), None, None).style.inset.top);
    }

    /// Where a laser meets its plane, m up from the middle of what it shows. That doesn't move when the
    /// size changes.
    fn up_at(&self, hand: Hand, frame: &MainFrame, poses: Option<&Poses>) -> Option<f32> {
        let poses = poses?;
        let (from, way) = in_anchor(poses, poses.hands[hand as usize]?)?;
        let (pos, rot) = self.shown_at(frame);
        let t = (pos - from).dot(rot * glam::Vec3::Z) / way.dot(rot * glam::Vec3::Z);
        (t.is_finite() && t > 0.0).then(|| (rot.inverse() * (from + way * t - pos)).y)
    }

    fn line_part(&self, x: f32) -> f32 {
        self.parts.line.map_or(0.0, |l| {
            let r = self.ui.rect(l);
            ((x - r.x) / r.w.max(1.0)).clamp(0.0, 1.0)
        })
    }

    #[allow(clippy::too_many_arguments)]
    pub fn pointer(&mut self, hand: Hand, (x, y): (f32, f32), kind: PointerKind, frame: &MainFrame, poses: Option<&Poses>, now_ns: u64, out: &mut Output) {
        if let Some((g, button)) = &mut self.grab {
            match kind {
                PointerKind::Up(b) if g.hand == hand && b == *button => self.grab = None,
                PointerKind::Scroll { dy, .. } if g.hand == hand => g.push(PUSH.powf(-dy / 900.0)),
                _ => {}
            }
            return;
        }
        if !self.centered() {
            return;
        }
        if self.rebuild {
            self.build();
        }
        // Wherever the laser is.
        if let PointerKind::Scroll { dy, .. } = kind {
            self.scroll_text(dy);
            return;
        }
        if kind == PointerKind::Down(Button::Grip) {
            self.begin_grab(hand, Button::Grip, (x, y), frame, poses, now_ns);
            return;
        }
        if self.held.is_some_and(|h| h.0 != hand) || !self.ui.admits(hand, x, y, kind) {
            return;
        }
        let control = |what: &str, part: Option<f32>| call("files.preview", json!({ "do": what, "part": part }));
        let mut events = Vec::new();
        match kind {
            PointerKind::Enter | PointerKind::Move => {
                self.pointer = Some((hand, x, y));
                match self.held {
                    None => events = self.ui.pointer_move(x, y),
                    Some((_, Held::Line(was))) => {
                        let part = self.line_part(x);
                        if part != was {
                            self.held = Some((hand, Held::Line(part)));
                            out.commands.push(control("scrub", Some(part)));
                        }
                    }
                    Some((_, Held::Picture(px, py))) => {
                        if (x - px).hypot(y - py) > DRAG_FROM {
                            self.held = None;
                            self.begin_grab(hand, Button::Primary, (x, y), frame, poses, now_ns);
                        }
                    }
                    Some((_, Held::Other)) => events = self.ui.pointer_move(x, y),
                    Some((_, Held::Size { .. } | Held::Beside)) => {}
                }
            }
            PointerKind::Leave if self.pointer.is_some_and(|p| p.0 == hand) => {
                self.pointer = None;
                events = self.ui.pointer_leave();
            }
            PointerKind::Down(Button::Primary) if self.held.is_none() => {
                self.pointer = Some((hand, x, y));
                events = self.ui.pointer_move(x, y);
                let held = if self.line_rect().is_some_and(|r| r.contains(x, y)) {
                    let part = self.line_part(x);
                    out.commands.push(control("scrub", Some(part)));
                    crate::media::feedback(out, hand, true);
                    Held::Line(part)
                } else if self.beside(x, y) {
                    Held::Beside
                } else if self.size_grip().is_some_and(|r| r.contains(x, y)) {
                    crate::media::feedback(out, hand, true);
                    Held::Size { from: self.up_at(hand, frame, poses).unwrap_or(0.0), was: self.size }
                } else if self.parts.picture.is_some_and(|r| r.contains(x, y)) {
                    Held::Picture(x, y)
                } else {
                    events.extend(self.ui.pointer_down());
                    Held::Other
                };
                self.held = Some((hand, held));
            }
            PointerKind::Up(Button::Primary) => match self.held.take() {
                Some((_, Held::Line(part))) => {
                    out.commands.push(control("scrub", None));
                    // Until the host says where it is.
                    if let Some(f) = &mut self.file {
                        f.part = part;
                    }
                }
                Some((_, Held::Other)) => {
                    events = if x >= 0.0 { self.ui.pointer_move(x, y) } else { self.ui.pointer_leave() };
                    events.extend(self.ui.pointer_up());
                }
                // Not moved: a film only has its controls, anything else goes back.
                Some((_, Held::Picture(..))) if x >= 0.0 && !self.file.as_ref().is_some_and(|f| f.film) => {
                    crate::media::feedback(out, hand, true);
                    out.commands.push(control("back", None));
                }
                // However the hand moved with the trigger.
                Some((_, Held::Beside)) => {
                    crate::media::feedback(out, hand, true);
                    out.commands.push(control("back", None));
                }
                _ => {}
            },
            _ => {}
        }
        for e in events {
            match e {
                halcyon_ui::Event::HoverChanged(Some(_)) => crate::media::feedback(out, hand, false),
                halcyon_ui::Event::Click(id) => {
                    let Some(&(_, key)) = self.parts.keys.iter().find(|k| k.0 == id) else { continue };
                    crate::media::feedback(out, hand, true);
                    let what = match key {
                        Key::Previous => "previous",
                        Key::Toggle => "toggle",
                        Key::Next => "next",
                        Key::Restart => "restart",
                        Key::Pages => "pages",
                    };
                    out.commands.push(control(what, None));
                }
                _ => {}
            }
        }
        self.tick();
    }

    fn begin_grab(&mut self, hand: Hand, button: Button, (x, y): (f32, f32), frame: &MainFrame, poses: Option<&Poses>, now_ns: u64) {
        let Some(poses) = poses.filter(|_| self.held.is_none()) else { return };
        let on = glam::Vec2::new(x - LARGE[0] * 0.5, LARGE[1] * 0.5 - y) * self.px_m();
        let (pos, rot) = self.shown_at(frame);
        self.grab = Drag::begin(poses, hand, pos, rot, on.extend(0.0) - self.shift(), Tilt::ToHead, now_ns).map(|g| (g, button));
        if self.grab.is_some() {
            self.pointer = None;
            self.ui.pointer_leave();
        }
    }

    /// For each frame: what a hand holds goes with it.
    pub fn follow(&mut self, frame: &MainFrame, poses: Option<&Poses>, now_ns: u64, out: &mut Output) {
        if let (Some((g, _)), Some(poses)) = (&mut self.grab, poses) {
            self.moved = g.target(poses, now_ns).or(self.moved);
        }
        if let Some((hand, Held::Size { from, was, .. })) = self.held
            && let Some(at) = self.up_at(hand, frame, poses)
        {
            let length = SIZE_H * MM * LARGE_SMALLER * CENTER_SCALE * was;
            self.size = (was * (SIZES[1] / SIZES[0]).powf((at - from) / length)).clamp(SIZES[0], SIZES[1]);
        }
        // Only where the user has put it: on its way there it may pass anything.
        if !self.behind && self.centered() && self.way == 1.0 && self.moved.is_some() && self.reaches_page(frame) {
            self.behind = true;
            out.commands.push(call("files.preview", json!({ "do": "behind" })));
        }
    }

    /// Whether some of the picture is in the file manager or behind it, which is bent around the user.
    fn reaches_page(&self, frame: &MainFrame) -> bool {
        let Some(picture) = self.parts.picture else { return false };
        let (radius, page) = (self.curve(), frame.attach(0.0, 0.0, glam::Vec2::ZERO, 0.0, 0.0).pos[2]);
        let (at, rot) = self.shown_at(frame);
        let middle = glam::Vec2::new(LARGE[0], LARGE[1]) * 0.5 + self.offset;
        [0.0, 0.5, 1.0].into_iter().flat_map(|x| [0.0, 0.5, 1.0].map(|y| (x, y))).any(|(x, y)| {
            let on = glam::Vec2::new(picture.x + picture.w * x - middle.x, middle.y - picture.y - picture.h * y) * self.px_m();
            // It is bent in the same way.
            let sag = if radius > 0.0 { on.x * on.x / (2.0 * radius) } else { 0.0 };
            let p = at + rot * on.extend(sag);
            if radius > 0.0 {
                let axis = halcyon_layout::spec::MAIN_AREA_OFFSET.z + radius;
                p.x.hypot(p.z - axis) >= axis - page
            } else {
                p.z <= page
            }
        })
    }

    fn build(&mut self) {
        self.rebuild = false;
        self.parts = Parts::default();
        self.size_shown = None;
        let Some(f) = &self.file else { return };
        let ui = &mut self.ui;
        ui.set_halo(Some(HALO));
        ui.clear();
        // All along the edge next to the icons.
        let side = Align::FLEX_END;
        let (root, [pad, top]) = (ui.root(), LARGE_PAD);
        let panel = ui.add(root, Div::new().size(LARGE[0], LARGE[1]).col().items(Align::FLEX_END).pad_ltrb(0.0, top, pad, 0.0));
        let column = ui.add(panel, Div::new().w(LARGE_PICTURE[0]).col().items(side).no_shrink());
        let area = ui.add(column, Div::new().size(LARGE_PICTURE[0], LARGE_PICTURE[1]).no_shrink().col().items(side));
        ui.add(area, Div::new().grow(1.0));
        let (written, empty) = self.text.as_ref().filter(|t| f.text == Some(t.id)).map_or((false, false), |t| (true, t.empty));
        let spread = f.spread();
        let picture = spread.as_ref().or(f.image.as_ref()).filter(|i| i.w > 0.0 && i.h > 0.0).map(|i| {
            let k = (LARGE_PICTURE[0] / i.w).min(LARGE_PICTURE[1] / i.h);
            (i, i.w * k, i.h * k)
        });
        let shown = if written {
            // As large for every text, so that what is around it stays where it is.
            let card = ui.add(area, Div::new().size(LARGE_PICTURE[0], LARGE_PICTURE[1]).no_shrink().center().radius(15.0).fill(Fill::Solid(Rgba::from_hex("#0A0A0BF5").unwrap())).border(1.0, Rgba::from_hex("#FFFFFF1A").unwrap()));
            if empty {
                let style = TextStyle { size: 18.0, ..ui.text_style("help") };
                ui.label_styled(card, "This file is empty", style, 0.0, false);
            }
            card
        } else if let Some((image, w, h)) = picture {
            // Images are fitted into the middle of a square.
            let long = w.max(h);
            let frame = ui.add(area, Div::new().size(w, h).no_shrink().clip().radius(long * LARGE_CORNER));
            if spread.is_some() {
                // Side by side, both as high.
                let mut x = 0.0;
                for p in &f.pages {
                    let pw = p.w * h / p.h;
                    let long = pw.max(h);
                    let page = ui.add(frame, Div::new().abs(Some(x), Some(0.0), None, None).size(pw, h));
                    let middle = ui.add(page, Div::new().abs(Some((pw - long) * 0.5), Some((h - long) * 0.5), None, None).size(long, long));
                    ui.icon(middle, &p.id, long, None);
                    x += pw;
                }
            } else {
                let middle = ui.add(frame, Div::new().abs(Some((w - long) * 0.5), Some((h - long) * 0.5), None, None).size(long, long));
                ui.icon(middle, &image.id, long, image.hidden.then_some("#00000000"));
            }
            frame
        } else {
            // One that is still being read shows nothing, instead of an icon for a moment.
            ui.icon(area, &f.icon, LARGE_ICON, Some(if f.pending { "#00000000" } else { &f.tint }))
        };
        // Always there, so that nothing moves when a film starts.
        let w = if written { LARGE_PICTURE[0] } else { picture.map_or(LARGE_ICON, |p| p.1) };
        let line = ui.add(column, Div::new().size(w, 3.0).no_shrink().margin_xy(0.0, LARGE_STEP));
        let mut parts = Parts::default();
        if (f.film || f.reads.is_some()) && (f.part > 0.0 || f.center) {
            let color = |c: &str| Fill::Solid(Rgba::from_hex(c).unwrap());
            ui.set_fill(line, Some(color("#FFFFFF38")));
            let shade = Shadow { offset: [0.0; 2], blur: HALO.1, spread: 1.0, color: HALO.0 };
            ui.add(line, Div::new().abs(Some(0.0), Some(0.0), None, None).size(w, 3.0).shadow(shade));
            parts.line = Some(line);
            parts.fill = Some(ui.add(line, Div::new().w_pct(0.0).h(3.0).fill(color(COPIES))));
            parts.knob = (f.center && f.film).then(|| ui.add(line, Div::new().abs(Some(0.0), Some(-5.5), None, None).size(14.0, 14.0).radius(7.0)));
        }
        if f.center && (f.film || f.two.is_some()) {
            ui.add(column, Div::new().h(KEYS_STEP + KEY - LARGE_STEP * 0.25).no_shrink());
        }
        let text = ui.add(column, Div::new().col().items(side).no_shrink().gap(LARGE_STEP / 3.0));
        // A film without a still picture gets no narrower text when it starts.
        let own = picture.filter(|p| p.0.id != f.icon).map_or(LARGE_PICTURE[0], |p| p.1);
        let room = own.max(LARGE_TEXT);
        // Below a video in the middle the words step back.
        let video = f.center && f.film && f.icon != "file:audio";
        let ([name_size, facts_size], [name_light, facts_light]) = if video { (FILM_TEXT, FILM_LIGHT) } else { ([LARGE_NAME, LARGE_FACTS], [1.0, 0.92]) };
        let ink = ui.text_style("row_title").color;
        let columns = (room / (name_size * 0.585)) as usize;
        // One line in the middle, so that a long name moves nothing.
        let names = if f.center { [crate::pages::one_line(&f.name, columns), String::new()] } else { crate::pages::two_lines(&f.name, columns) };
        for line in names.iter().filter(|l| !l.is_empty()) {
            let style = ui.text_style("row_title");
            let style = TextStyle { size: name_size, color: ink.with_alpha(ink.a() * name_light), ..style };
            ui.label_styled(text, line, style, 0.0, false);
        }
        let style = TextStyle { color: ink.with_alpha(facts_light), weight: 500, size: facts_size, ..ui.text_style("help") };
        let row = ui.add(text, Div::new().row().items(Align::CENTER).no_shrink().gap(facts_size * 0.6));
        if f.center && f.film && f.length.as_deref() != Some("") {
            // All ends at the right, so what is to the right of the clock stays where it is.
            let mono = TextStyle { family: Some(halcyon_ui::text::MONO.into()), weight: 400, ..style.clone() };
            parts.clock = Some(ui.label_styled(row, &clock_of(f, f.part), mono, 0.0, false));
            ui.label_styled(row, "·", style.clone(), 0.0, false);
        }
        parts.facts = Some(ui.label_styled(row, &facts_of(f), style, 0.0, false));
        if f.center && f.film {
            // Other files have only the thumbstick for the next one.
            let middle = LARGE[0] - pad - w * 0.5;
            let step = KEY + KEY_GAP;
            for (i, key, icon, on) in [(-1.0, Key::Previous, "icon:previous", f.previous), (0.0, Key::Toggle, "icon:play", true), (1.0, Key::Next, "icon:next", f.next), (2.0, Key::Restart, "file:again", true)] {
                let place = Div::new().abs(Some(middle + i * step - KEY * 0.5), Some(KEYS_TOP), None, None).size(KEY, KEY).radius(KEY * 0.5).center().fill(ui.fill("tile_bg"));
                let b = if on { ui.button(panel, place) } else { ui.add(panel, place) };
                let icon = ui.icon(b, icon, KEY_ICON, Some(if on { "icon" } else { "dot_off" }));
                if key == Key::Toggle {
                    parts.toggle = Some(icon);
                }
                if on {
                    parts.keys.push((b, key));
                }
            }
        }
        if let Some(two) = f.two.filter(|_| f.center) {
            let middle = LARGE[0] - pad - w * 0.5;
            let key = ui.button(panel, Div::new().abs(Some(middle - KEY * 0.5), Some(KEYS_TOP), None, None).size(KEY, KEY).radius(KEY * 0.5).center().fill(ui.fill("tile_bg")));
            ui.icon(key, if two { "file:one-page" } else { "file:two-pages" }, KEY_ICON, Some("icon"));
            parts.keys.push((key, Key::Pages));
        }
        if f.center {
            let line = Div::new().abs(Some(LARGE[0] - pad + SIZE_X - 2.0), Some(top + LARGE_PICTURE[1] - SIZE_H), None, None).size(4.0, SIZE_H).radius(2.0);
            let line = ui.add(panel, line);
            let knob = ui.add(line, Div::new().abs(Some(-6.0), Some(0.0), None, None).size(16.0, 16.0).radius(8.0));
            parts.size = Some([line, knob]);
        }
        ui.layout();
        let picture = ui.rect(shown);
        let (bar, words) = (ui.rect(line), ui.rect(text));
        // In the middle only the picture counts, for its place and for how it faces the user: what is
        // around it hangs on to it.
        if let Some(r) = if f.center { Some(picture) } else { crate::model::hull([picture, bar, words]) } {
            self.offset_to = glam::Vec2::new(r.x + r.w * 0.5 - LARGE[0] * 0.5, r.y + r.h * 0.5 - LARGE[1] * 0.5);
        }
        // Down to the text, so that the laser stays on it between the controls.
        parts.controls = parts.line.and_then(|_| crate::model::hull(std::iter::once(bar).chain(parts.keys.iter().map(|k| ui.rect(k.0))))).map(|r| Rect::new(r.x, picture.bottom(), r.w, words.y - picture.bottom()));
        parts.text = Some(words);
        parts.picture = Some(picture);
        self.parts = parts;
        if self.way == 0.0 || self.way == 1.0 {
            self.offset = self.offset_to;
        }
        self.tick();
        if let Some((_, x, y)) = self.pointer {
            self.ui.pointer_move(x, y);
        }
    }

    /// From the middle of the panel to that of what it shows, m.
    fn shift(&self) -> glam::Vec3 {
        glam::Vec3::new(self.offset.x, -self.offset.y, 0.0) * self.px_m()
    }

    /// It starts and stops gently.
    fn gone(&self) -> f32 {
        self.way * self.way * (3.0 - 2.0 * self.way)
    }

    /// How large a px of it is, m.
    fn px_m(&self) -> f32 {
        let scale = 1.0 + (CENTER_SCALE * self.size - 1.0) * self.gone();
        MM * LARGE_SMALLER * scale
    }

    fn curve(&self) -> f32 {
        self.file.as_ref().map_or(0.0, |f| f.curve)
    }

    /// Where the middle of what it shows is, as one sees it.
    fn shown_at(&self, frame: &MainFrame) -> (glam::Vec3, glam::Quat) {
        let p = self.pose(frame);
        let (pos, rot) = bent((p.pos.into(), glam::Quat::from_array(p.rot)), self.curve());
        (pos + rot * self.shift(), rot)
    }

    /// In the middle: before that of the page and flush with it, or where the user has put it, facing them. It is
    /// always the middle of what it shows that is there.
    fn center(&self, frame: &MainFrame) -> (glam::Vec3, glam::Quat) {
        let (at, rot) = self.moved.unwrap_or_else(|| {
            let page = glam::Vec3::from_array(frame.attach(0.0, 0.0, glam::Vec2::ZERO, 0.0, 0.0).pos);
            let eyes = eyes(page);
            (eyes + (page - eyes).normalize() * CENTER_FROM, glam::Quat::IDENTITY)
        });
        unbent((at - rot * self.shift(), rot), self.curve())
    }

    fn pose(&self, frame: &MainFrame) -> Pose {
        let side = Self::side(frame);
        if self.way == 0.0 {
            return side;
        }
        let (way, (pos, rot)) = (self.gone(), self.center(frame));
        let pos = glam::Vec3::from_array(side.pos).lerp(pos, way);
        Pose { pos: pos.to_array(), rot: glam::Quat::from_array(side.rot).slerp(rot, way).to_array() }
    }

    fn side(frame: &MainFrame) -> Pose {
        let anchor = frame.attach(frame.left() + FILE_SHORTCUTS_RIGHT_PX * MM, frame.top() - EDGE * MM, glam::Vec2::ZERO, 0.0, 0.0);
        let half = (LARGE[0] * 0.5 - LARGE_PAD[0]) * MM * LARGE_SMALLER;
        let (sin, cos) = LARGE_YAW.sin_cos();
        let [x, y, z] = anchor.pos;
        let y = EYES + (y + (LARGE_RISE - LARGE[1] * 0.5) * MM - EYES) * LARGE_SMALLER;
        let pos = [x - half * cos, y, z + half * sin + LARGE_NEAR];
        Pose { pos, rot: glam::Quat::from_rotation_y(LARGE_YAW).to_array() }
    }

    pub fn output(&mut self, frame: &MainFrame, out: &mut Output) {
        if self.file.is_none() {
            if self.sent.take().is_some() {
                out.panels.push(PanelUpdate::Remove { id: PREVIEW });
            }
            return;
        }
        if self.rebuild {
            self.build();
        }
        self.draw_size();
        let pose = self.pose(frame);
        let placement = Placement::Anchor(pose);
        let (width_m, solid) = (LARGE[0] * self.px_m(), self.centered());
        let new = self.sent.is_none() || self.width != width_m || self.solid != solid;
        // Keep the input regions even while the controls are invisible.
        let over_controls = self.pointer.is_some_and(|(_, x, y)| {
            [self.parts.controls, self.parts.text, self.size_rect()].into_iter().flatten().any(|r| r.contains(x, y))
        });
        let picture_only = self.dashboard_hidden && self.held.is_none() && !over_controls
            && self.file.as_ref().is_some_and(|f| f.center && f.film && f.icon != "file:audio");
        let changed = std::mem::replace(&mut self.picture_only, picture_only) != picture_only;
        let moved = std::mem::take(&mut self.moved_text) || changed;
        let display = self.ui.update().cloned().or_else(|| (new || moved).then(|| self.ui.current().cloned()).flatten());
        let regions = [self.parts.picture, self.parts.controls, self.parts.text, self.size_rect()].into_iter().flatten().filter(|_| solid);
        let display = display.map(|mut d| {
            self.draw_text(&mut d.prims);
            if picture_only && let Some(rect) = self.parts.picture {
                d.prims.insert(0, Primitive::PushClip { rect, radii: Radii::all(0.0) });
                d.prims.push(Primitive::PopClip);
            }
            d.prims.extend(regions.map(Primitive::InputRegion));
            d
        });
        match display {
            Some(display) if new => {
                out.panels.push(PanelUpdate::Set { id: PREVIEW, desc: PanelDesc { width_m, placement, display, interactive: solid, accepts: Vec::new() } });
                (self.width, self.solid) = (width_m, solid);
            }
            display => {
                out.panels.extend(display.map(|display| PanelUpdate::Display { id: PREVIEW, display }));
                if self.sent.is_some_and(|s| s != pose) {
                    out.panels.push(PanelUpdate::Place { id: PREVIEW, placement });
                }
            }
        }
        self.sent = Some(pose);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn list(visit: u64, total: usize, first: usize, count: usize) -> String {
        let items: Vec<_> = (first..(first + count).min(total))
            .map(|i| json!({ "name": format!("file {i}.png"), "sub": "1 kB", "folder": i < 2, "icon": "file:image", "tint": "#80D6B0", "image": null, "out": false }))
            .collect();
        json!({
            "gen": visit, "visit": visit, "start": 0, "crumbs": ["Home", "Pictures"], "places": [{ "name": "Home", "icon": "icon:home" }], "place": null,
            "back": true, "forward": false, "total": total, "folders": 2.min(total), "first": first, "items": items, "message": "", "target": null, "moves": true,
        })
        .to_string()
    }

    fn calls(out: &Output) -> Vec<(String, serde_json::Value)> {
        let host = |c: &Command| if let CommandKind::Host { name, args_json } = &c.kind { Some((name.clone(), serde_json::from_str(args_json).unwrap())) } else { None };
        out.commands.iter().filter_map(host).collect()
    }

    fn rects(p: &FilePage, kind: &str) -> Vec<(String, [f32; 4])> {
        p.offered.iter().filter_map(|u| if let ObjectUpdate::OfferOnPanel { rect, object, .. } = u { Some((object.id.clone(), *rect)) } else { None }).filter(|o| o.0.starts_with(kind)).collect()
    }

    fn page(total: usize) -> FilePage {
        let mut p = FilePage::new();
        p.set_list(&list(1, total, 0, 48)).unwrap();
        p.output(true, &MainFrame::default(), &mut Output::default());
        p
    }

    #[test]
    fn only_the_files_in_view_are_built_and_the_rest_is_asked_for() {
        let mut p = FilePage::new();
        p.set_list(&list(1, 9000, 0, 48)).unwrap();
        let mut out = Output::default();
        p.output(true, &MainFrame::default(), &mut out);
        assert!(matches!(out.panels[..], [PanelUpdate::Set { id: PANEL, .. }]));
        let [(name, args)] = &calls(&out)[..] else { panic!() };
        assert_eq!((name.as_str(), &args["first"]), ("files.view", &json!(0)));
        assert!(args["count"].as_u64().unwrap() < 80);
        assert!(p.targets.len() < 60);
        let mut out = Output::default();
        p.output(true, &MainFrame::default(), &mut out);
        assert!(out.is_empty(), "nothing has changed");
        p.pointer(Hand::Right, 600.0, 300.0, PointerKind::Scroll { dx: 0.0, dy: 2000.0 }, &mut out);
        p.output(true, &MainFrame::default(), &mut out);
        assert!(calls(&out)[0].1["first"].as_u64().unwrap() > 0);
    }

    #[test]
    fn a_file_that_is_out_is_see_through() {
        use halcyon_proto::display::Primitive;
        for image in ["null", "\"cover:1\""] {
            let mut p = FilePage::new();
            let all = list(1, 3, 0, 3).replace("\"image\":null", &format!("\"image\":{image}"));
            let mut all: serde_json::Value = serde_json::from_str(&all).unwrap();
            all["items"][1]["out"] = json!(true);
            p.set_list(&all.to_string()).unwrap();
            let mut out = Output::default();
            p.output(true, &MainFrame::default(), &mut out);
            let [PanelUpdate::Set { desc, .. }] = &out.panels[..] else { panic!() };
            let of = if image == "null" { "file:image" } else { "cover:1" };
            let alphas: Vec<f32> = desc.display.prims.iter().filter_map(|p| if let Primitive::Image(i) = p { (i.id == of).then(|| i.tint.map_or(1.0, |t| t.a())) } else { None }).collect();
            assert_eq!(alphas.len(), 3);
            assert!(alphas[1] < 0.3 && alphas[0] > 0.9 && alphas[2] > 0.9, "{alphas:?}");
            // Its name and size, and what is dark behind them.
            let faint = desc.display.prims.iter().filter(|p| matches!(p, Primitive::Text(r) | Primitive::TextHalo { run: r, .. } if r.color.a() < 0.3)).count();
            assert!(faint >= 4, "{faint}");
        }
    }

    #[test]
    fn files_are_offered_only_where_they_are_in_view() {
        let mut p = page(500);
        p.pointer(Hand::Right, 600.0, 300.0, PointerKind::Scroll { dx: 0.0, dy: 60.0 }, &mut Output::default());
        p.output(true, &MainFrame::default(), &mut Output::default());
        let files = rects(&p, "files:i:1:");
        assert!(!files.is_empty());
        for (_, [_, y, _, h]) in &files {
            assert!(*y >= p.grid.y - 0.01 && y + h <= p.grid.y + p.grid.h + 0.01);
        }
        assert!(!p.offered.iter().any(|o| format!("{o:?}").contains("file 1.png")), "names stay here");
    }

    #[test]
    fn a_crumb_is_clicked_here_and_a_file_is_not() {
        let mut p = page(20);
        let mut click = |id: &str| {
            let [x, y, w, h] = rects(&p, id)[0].1;
            let mut out = Output::default();
            for kind in [PointerKind::Down(Button::Primary), PointerKind::Up(Button::Primary)] {
                p.pointer(Hand::Right, x + w / 2.0, y + h / 2.0, kind, &mut out);
            }
            calls(&out)
        };
        assert_eq!(click("files:c:1:0"), [("files.go".to_string(), json!({ "visit": 1, "to": "c0" }))]);
        assert_eq!(click("files:back"), [("files.go".to_string(), json!({ "visit": 1, "to": "back" }))]);
        assert_eq!(click("files:new"), [("files.new".to_string(), json!({ "visit": 1, "hand": 1 }))]);
        assert!(click("files:i:1:3").is_empty());
    }

    #[test]
    fn another_folder_begins_at_its_start_and_a_change_stays_put() {
        let mut p = page(500);
        p.pointer(Hand::Right, 600.0, 300.0, PointerKind::Scroll { dx: 0.0, dy: 1000.0 }, &mut Output::default());
        let was = p.scroll;
        assert!(was > 0.0);
        p.set_list(&list(1, 499, 0, 48)).unwrap();
        assert_eq!(p.scroll, was);
        p.set_list(&list(2, 500, 0, 48)).unwrap();
        assert_eq!(p.scroll, 0.0);
    }

    #[test]
    fn a_long_way_leaves_out_crumbs_in_the_middle() {
        let names: Vec<String> = (0..9).map(|i| format!("a long name {i}")).collect();
        assert_eq!(left_out(&names[..2], 100.0), 0, "the first and the last stay");
        let out = left_out(&names, 700.0);
        assert!((3..8).contains(&out), "{out}");
        assert_eq!(left_out(&names, 9000.0), 0);
    }

    #[test]
    fn the_preview_covers_the_rail_and_shortcuts_beside_the_grid() {
        let frame = MainFrame::default();
        let mut p = Preview::default();
        let mut out = Output::default();
        p.output(&frame, &mut out);
        assert!(out.panels.is_empty());
        p.set_file(r##"{"name":"a.png","label":"PNG","icon":"file:image","tint":"#80D6B0","image":{"id":"cover:1","w":960,"h":640}}"##).unwrap();
        p.output(&frame, &mut out);
        assert!(matches!(&out.panels[..], [PanelUpdate::Set { id: PREVIEW, desc }] if !desc.interactive));
        let pose = Preview::side(&frame);
        let edge = glam::Vec3::from(pose.pos)
            + glam::Quat::from_array(pose.rot) * glam::Vec3::X * (LARGE[0] * 0.5 - LARGE_PAD[0]) * MM * LARGE_SMALLER;
        let shortcut = frame.point(frame.left() + FILE_SHORTCUTS_RIGHT_PX * MM, frame.top());
        let rail = crate::rail::drawer_anchor(&frame, &Theme::default());
        assert!(pose.pos[0] < rail.pos[0] && rail.pos[0] < shortcut.x);
        assert!((edge.x - shortcut.x).abs() < 0.001 && edge.z > shortcut.z, "{edge}");
        let mut out = Output::default();
        p.set_file("{}").unwrap();
        p.output(&frame, &mut out);
        assert!(matches!(out.panels[..], [PanelUpdate::Remove { id: PREVIEW }]));
    }

    #[test]
    fn the_page_takes_the_laser_in_its_gaps_too() {
        let mut p = FilePage::new();
        p.set_list(&list(1, 500, 0, 48)).unwrap();
        let mut out = Output::default();
        p.output(true, &MainFrame::default(), &mut out);
        let [PanelUpdate::Set { desc, .. }] = &out.panels[..] else { panic!() };
        // With any of these the host would let the laser through elsewhere.
        assert!(desc.interactive && !desc.display.prims.iter().any(|p| matches!(p, halcyon_proto::display::Primitive::InputRegion(_))));
        let (x, y) = (p.grid.x + p.grid.cell_w + CELL_GAP * 0.5, p.grid.y + 60.0);
        assert!(p.ui.hit_test(x, y).is_none(), "between two files");
        p.pointer(Hand::Right, x, y, PointerKind::Scroll { dx: 0.0, dy: 60.0 }, &mut out);
        assert!(p.scroll > 0.0);
    }

    #[test]
    fn a_plate_that_needs_no_redraw_is_behind_the_whole_page() {
        use halcyon_proto::display::{Primitive, Rect};
        let mut p = page(500);
        for target in [None, Some("shown")] {
            let mut l: serde_json::Value = serde_json::from_str(&list(1, 500, 0, 48)).unwrap();
            l["target"] = json!(target);
            p.set_list(&l.to_string()).unwrap();
            p.output(true, &MainFrame::default(), &mut Output::default());
            let display = p.ui.current().unwrap();
            // The host draws a page with glass again whenever the head moves.
            assert!(!display.prims.iter().any(|p| matches!(p, Primitive::Glass { .. })));
            assert_eq!(display.back_plate(), 1, "the host keeps it while the shortcuts fade");
            let Primitive::Rect { rect, border: Some(border), .. } = &display.prims[0] else { panic!() };
            assert_eq!(*rect, Rect::new(0.0, 0.0, p.size_px[0], p.size_px[1]));
            assert_eq!(border.color == p.ui.color(MOVES), target.is_some(), "a drop is shown at its edge");
            for (id, [x, y, w, h]) in rects(&p, "files:") {
                assert!(x >= EDGE && y >= EDGE && x + w <= rect.w - EDGE && y + h <= rect.h - EDGE, "{id} touches the edge");
            }
        }
    }

    #[test]
    fn nothing_that_is_clicked_lies_over_something_else() {
        let mut p = FilePage::new();
        let mut l: serde_json::Value = serde_json::from_str(&list(1, 500, 0, 48)).unwrap();
        l["places"] = (0..8).map(|i| json!({ "name": format!("Place {i}"), "icon": "icon:home" })).collect();
        p.set_list(&l.to_string()).unwrap();
        p.output(true, &MainFrame::default(), &mut Output::default());
        let all = rects(&p, "files:");
        for (i, (a, r)) in all.iter().enumerate() {
            for (b, q) in &all[..i] {
                let apart = r[0] + r[2] <= q[0] + 0.01 || q[0] + q[2] <= r[0] + 0.01 || r[1] + r[3] <= q[1] + 0.01 || q[1] + q[3] <= r[1] + 0.01;
                assert!(apart, "{a} {r:?} {b} {q:?}");
            }
        }
        // The name of a shortcut takes no laser from what is below it.
        let [x, y, w, h] = rects(&p, "files:p:1:2")[0].1;
        p.pointer(Hand::Right, x + w * 0.5, y + h * 0.5, PointerKind::Move, &mut Output::default());
        p.output(true, &MainFrame::default(), &mut Output::default());
        let (_, tag) = p.tag.expect("its name is shown");
        p.ui.layout();
        let t = p.ui.rect(tag);
        assert_ne!(p.ui.hit_test(t.x + t.w * 0.5, t.y + t.h * 0.5), Some(tag));
    }

    fn large(center: bool, more: serde_json::Value) -> String {
        let mut j = json!({
            "name": "a.png", "label": "PNG", "size": "2 MB", "icon": "file:image", "tint": "#80D6B0", "center": center, "curve": 3.0,
            "image": { "id": "cover:1", "w": 640, "h": 360 }, "previous": true, "next": true,
        });
        j.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
        j.to_string()
    }

    fn film() -> serde_json::Value {
        json!({ "name": "a.mp4", "film": true, "seconds": 200.0, "length": "3:20", "part": 0.25, "runs": true })
    }

    /// In the middle, at rest.
    fn centered(more: serde_json::Value) -> Preview {
        let mut p = Preview::default();
        p.set_file(&large(true, more)).unwrap();
        settle(&mut p);
        p
    }

    fn settle(p: &mut Preview) -> Output {
        let mut out = Output::default();
        for _ in 0..60 {
            p.advance(11.0);
            p.follow(&MainFrame::default(), None, 0, &mut Output::default());
            out = Output::default();
            p.output(&MainFrame::default(), &mut out);
        }
        out
    }

    /// What the host is asked for.
    fn point(p: &mut Preview, at: (f32, f32), kind: PointerKind, poses: Option<&Poses>) -> Vec<serde_json::Value> {
        let mut out = Output::default();
        p.pointer(Hand::Right, at, kind, &MainFrame::default(), poses, 0, &mut out);
        out.commands.iter().filter_map(|c| if let CommandKind::Host { name, args_json } = &c.kind { assert_eq!(name, "files.preview"); Some(serde_json::from_str(args_json).unwrap()) } else { None }).collect()
    }

    fn click(p: &mut Preview, at: (f32, f32)) -> Vec<String> {
        [PointerKind::Move, PointerKind::Down(Button::Primary), PointerKind::Up(Button::Primary)].into_iter().flat_map(|k| point(p, at, k, None)).map(|c| c["do"].as_str().unwrap().to_string()).collect()
    }

    fn middle(r: Rect) -> (f32, f32) {
        (r.x + r.w * 0.5, r.y + r.h * 0.5)
    }

    fn key(p: &Preview, key: Key) -> (f32, f32) {
        middle(p.ui.rect(p.parts.keys.iter().find(|k| k.1 == key).unwrap().0))
    }

    /// A laser from the user's right hand to this place on the dashboard, both as one sees them.
    fn aim(from: glam::Vec3, to: glam::Vec3) -> Poses {
        let rot = glam::Quat::from_rotation_arc(glam::Vec3::NEG_Z, (to - from).normalize());
        let head = Pose { pos: [0.0, EYES, 1.15], ..Pose::default() };
        Poses { head, hands: [None, Some(Pose { pos: from.to_array(), rot: rot.to_array() })], anchor: Some(Pose::default()) }
    }

    #[test]
    fn a_bent_pose_can_be_taken_back() {
        for (pos, yaw) in [([-0.9, 0.1, -0.2], 0.35), ([0.0, 0.2, 0.1], 0.0), ([1.4, -0.3, 0.4], -1.0)] {
            let at = (glam::Vec3::from(pos), glam::Quat::from_rotation_y(yaw));
            for radius in [0.0, 3.0] {
                let (p, r) = unbent(bent(at, radius), radius);
                assert!(p.distance(at.0) < 1e-5 && r.angle_between(at.1) < 1e-3);
            }
            assert!(bent(at, 3.0).0.z > at.0.z - 1e-5, "towards the user");
        }
    }

    #[test]
    fn a_selected_file_swings_to_the_middle_and_back() {
        let frame = MainFrame::default();
        let mut p = Preview::default();
        p.set_file(&large(false, json!({}))).unwrap();
        settle(&mut p);
        let (side, width) = (p.sent.unwrap(), p.width);
        let page = glam::Vec3::from_array(frame.attach(0.0, 0.0, glam::Vec2::ZERO, 0.0, 0.0).pos);
        let eyes = eyes(page);
        let was = p.shown_at(&frame).0.distance(eyes) / p.px_m();
        p.set_file(&large(true, json!({}))).unwrap();
        let mut before = side.pos;
        for _ in 0..40 {
            p.advance(11.0);
            p.output(&frame, &mut Output::default());
            let now = p.sent.unwrap().pos;
            assert!(now[0] >= before[0] - 1e-6 && now[0] - before[0] < 0.1, "always further, and never by a jump");
            before = now;
        }
        // What is in it is before the middle of the page as the eyes see it, whatever its shape.
        for (w, h) in [(640, 360), (300, 900)] {
            p.set_file(&large(true, json!({ "image": { "id": "cover:1", "w": w, "h": h } }))).unwrap();
            settle(&mut p);
            let (at, rot) = p.shown_at(&frame);
            assert!((at - eyes).normalize().distance((page - eyes).normalize()) < 0.002, "{at}");
            assert!((at.distance(eyes) - CENTER_FROM).abs() < 0.01 && at.z > page.z + 0.1);
            assert!(rot.angle_between(glam::Quat::IDENTITY) < 1e-3);
            let larger = was / (at.distance(eyes) / p.px_m());
            assert!((1.15..1.45).contains(&larger), "a little larger than at the side: {larger}");
        }
        p.set_file(&large(false, json!({}))).unwrap();
        settle(&mut p);
        assert_eq!((p.sent.unwrap(), p.width), (side, width));
    }

    #[test]
    fn the_trigger_held_on_the_picture_moves_it_too() {
        let frame = MainFrame::default();
        for more in [json!({}), film()] {
            let mut p = centered(more);
            let (start, hand) = (p.shown_at(&frame).0, glam::Vec3::new(0.2, 0.0, 0.9));
            let on = middle(p.parts.picture.unwrap());
            let (still, there) = (aim(hand, start), aim(hand, start + glam::Vec3::X * 0.5));
            point(&mut p, on, PointerKind::Down(Button::Primary), Some(&still));
            point(&mut p, (on.0 + 5.0, on.1), PointerKind::Move, Some(&still));
            assert!(p.grab.is_none(), "a hand shakes");
            point(&mut p, (on.0 + 20.0, on.1), PointerKind::Move, Some(&still));
            for t in 0..90 {
                p.follow(&frame, Some(if t == 0 { &still } else { &there }), t * 11_000_000, &mut Output::default());
            }
            let at = p.shown_at(&frame).0;
            assert!(at.x > start.x + 0.3, "{at}");
            assert!(point(&mut p, on, PointerKind::Up(Button::Grip), Some(&there)).is_empty() && p.grab.is_some(), "another button");
            assert!(point(&mut p, on, PointerKind::Up(Button::Primary), Some(&there)).is_empty(), "it was no click");
            assert!(p.grab.is_none() && p.held.is_none());
        }
    }

    #[test]
    fn pushed_into_the_file_manager_it_says_so_once() {
        let frame = MainFrame::default();
        for curve in [0.0, 3.0] {
            let mut p = centered(json!({ "curve": curve }));
            let told = |p: &mut Preview| {
                let mut out = Output::default();
                p.follow(&frame, None, 0, &mut out);
                out.commands.len()
            };
            assert_eq!(told(&mut p), 0, "it opens in front of it");
            let (at, rot) = p.shown_at(&frame);
            for (back, news) in [(0.0, 0), (0.05, 0), (0.6, 1), (0.7, 0), (0.0, 0)] {
                p.moved = Some((at - glam::Vec3::Z * back, rot));
                assert_eq!(told(&mut p), news, "{curve} {back}");
            }
            // Tilted, only its upper edge is in there.
            for center in [false, true] {
                p.set_file(&large(center, json!({ "curve": curve }))).unwrap();
                settle(&mut p);
            }
            assert_eq!(told(&mut p), 0);
            p.moved = Some((at, glam::Quat::from_rotation_x(-1.0)));
            assert_eq!(told(&mut p), 1);
        }
    }

    /// For looking at it: `cargo test shown_as_json -- --ignored`, with a folder in HALCYON_LOOK.
    #[test]
    #[ignore = "writes files"]
    fn shown_as_json() {
        let Some(to) = std::env::var_os("HALCYON_LOOK").map(std::path::PathBuf::from) else { return };
        let long = "A sample film with a really long name that goes on and on until there is no room for it at all.mp4";
        let mut wide = film();
        wide.as_object_mut().unwrap().extend(json!({ "name": long, "previous": true, "next": true }).as_object().unwrap().clone());
        let mut tall = wide.clone();
        tall["image"] = json!({ "id": "cover:2", "w": 1080, "h": 1920 });
        for (name, more) in [("photo", json!({ "name": long.replace("mp4", "png") })), ("wide", wide), ("tall", tall)] {
            let mut p = centered(more);
            p.resend();
            let mut out = Output::default();
            p.output(&MainFrame::default(), &mut out);
            let [PanelUpdate::Set { desc, .. }] = &out.panels[..] else { panic!() };
            std::fs::write(to.join(format!("{name}.json")), serde_json::to_string(&desc.display).unwrap()).unwrap();
        }
    }

    #[test]
    fn video_controls_return_when_pointed_at_with_the_dashboard_hidden() {
        let mut p = centered(film());
        p.dashboard(false);
        settle(&mut p);
        assert!(p.picture_only);
        let at = middle(p.parts.controls.unwrap());
        point(&mut p, at, PointerKind::Enter, None);
        settle(&mut p);
        assert!(!p.picture_only);
        point(&mut p, at, PointerKind::Leave, None);
        settle(&mut p);
        assert!(p.picture_only);
        p.dashboard(true);
        settle(&mut p);
        assert!(!p.picture_only);
    }

    #[test]
    fn lasers_end_on_it_only_in_the_middle() {
        let regions = |d: &halcyon_proto::display::DisplayList| d.prims.iter().filter(|p| matches!(p, Primitive::InputRegion(_))).count();
        let mut p = Preview::default();
        for (center, solid) in [(false, 0), (true, 3), (false, 0)] {
            p.set_file(&large(center, json!({}))).unwrap();
            let mut out = Output::default();
            p.output(&MainFrame::default(), &mut out);
            assert!(matches!(&out.panels[..], [PanelUpdate::Set { desc, .. }] if desc.interactive == center && regions(&desc.display) == solid), "{center}");
        }
        assert!(click(&mut p, (400.0, 400.0)).is_empty());
    }

    #[test]
    fn a_click_on_a_picture_sends_it_back_and_one_on_a_film_does_nothing() {
        for (more, does) in [(json!({}), &["back"][..]), (film(), &[])] {
            let mut p = centered(more);
            let at = middle(p.parts.picture.unwrap());
            assert_eq!(click(&mut p, at), does);
            let r = p.size_rect().unwrap();
            let line = p.parts.picture.unwrap().right() + SIZE_X;
            assert!(click(&mut p, (line, r.y + 60.0)).is_empty(), "on the slider");
            for at in [(line - 16.0, r.y + 60.0), (line + 16.0, r.y + 60.0), (line, r.y + 5.0)] {
                let size = p.size;
                assert_eq!(click(&mut p, at), ["back"], "where nothing is to be seen: {at:?}");
                // The trigger's pull moves the hand.
                point(&mut p, at, PointerKind::Down(Button::Primary), None);
                assert_eq!(point(&mut p, (at.0 - 30.0, at.1 - 40.0), PointerKind::Up(Button::Primary), None).len(), 1);
                assert_eq!(p.size, size);
            }
            let text = p.parts.text.unwrap();
            assert!(click(&mut p, middle(text)).is_empty());
        }
        // Nothing catches a laser beside a film that is narrower than its text.
        let mut tall = film();
        tall["image"] = json!({ "id": "cover:2", "w": 300, "h": 900 });
        tall["name"] = json!("a name that is quite a bit wider than the film is.mp4");
        let mut p = centered(tall);
        let (picture, text) = (p.parts.picture.unwrap(), p.parts.text.unwrap());
        assert!(text.x < picture.x - 20.0, "{text:?} {picture:?}");
        p.rebuild = true;
        let mut out = Output::default();
        p.sent = None;
        p.output(&MainFrame::default(), &mut out);
        let [PanelUpdate::Set { desc, .. }] = &out.panels[..] else { panic!() };
        let caught = |x: f32, y: f32| desc.display.prims.iter().any(|p| matches!(p, Primitive::InputRegion(r) if r.contains(x, y)));
        assert!(caught(picture.x + 5.0, picture.y + 200.0) && !caught(picture.x - 10.0, picture.y + 200.0));
        let mut p = centered(film());
        for (k, does) in [(Key::Previous, "previous"), (Key::Toggle, "toggle"), (Key::Next, "next"), (Key::Restart, "restart")] {
            let at = key(&p, k);
            assert_eq!(click(&mut p, at), [does]);
        }
        let button = p.ui.rect(p.parts.keys[0].0);
        assert!(click(&mut p, (button.x - 3.0, button.y + 10.0)).is_empty(), "a near miss");
        assert_eq!(click(&mut p, (button.x - 20.0, button.y + 10.0)), ["back"], "beside the buttons");
        assert!(centered(json!({})).parts.keys.is_empty(), "the thumbstick goes on from a picture");
        let mut first = film();
        first["previous"] = json!(false);
        assert_eq!(centered(first).parts.keys.iter().map(|k| k.1).collect::<Vec<_>>(), [Key::Toggle, Key::Next, Key::Restart], "at the first file");
    }

    #[test]
    fn a_document_has_one_page_or_two_a_button_and_the_slider() {
        let page = |id: &str| json!({ "id": id, "w": 200, "h": 300 });
        let of = |says: &str, two: bool| {
            let pages = if two { vec![page("cover:1"), page("cover:2")] } else { vec![page("cover:1")] };
            json!({ "name": "a.pdf", "reads": says, "image": page("cover:1"), "pages": pages, "two": two, "part": 0.5 })
        };
        let mut p = centered(of("Page 3 of 9", false));
        let one = p.parts.picture.unwrap();
        assert!((one.w / one.h - 2.0 / 3.0).abs() < 0.01 && p.size_rect().is_some());
        let at = key(&p, Key::Pages);
        assert_eq!(click(&mut p, at), ["pages"]);
        assert_eq!(click(&mut p, middle(one)), ["back"]);
        assert!(facts_of(p.file.as_ref().unwrap()).contains("Page 3 of 9"));
        p.set_file(&large(true, of("Page 4 of 9", false))).unwrap();
        assert!(!p.rebuild, "only the words change");
        p.set_file(&large(true, of("Pages 4–5 of 9", true))).unwrap();
        settle(&mut p);
        let two = p.parts.picture.unwrap();
        assert!((two.w / two.h - 4.0 / 3.0).abs() < 0.01);
        let r = p.size_rect().unwrap();
        assert!(click(&mut p, middle(r)).is_empty(), "the slider is beside both");
        let mut single = of("Page 1 of 1", false);
        single["two"] = json!(null);
        assert!(centered(single).parts.keys.is_empty());
    }

    #[test]
    fn a_film_is_where_a_photo_would_be_whatever_is_below_it() {
        let at = |p: &Preview, (x, y): (f32, f32)| p.shown_at(&MainFrame::default()).0 - p.shift() + glam::Vec3::new(x - LARGE[0] * 0.5, LARGE[1] * 0.5 - y, 0.0) * p.px_m();
        let mut p = centered(json!({}));
        let below = |p: &Preview| { let r = p.parts.picture.unwrap(); at(p, (r.x + r.w * 0.5, r.y + r.h * 0.5)) };
        let was = below(&p);
        for more in [json!({ "name": "b.png", "image": { "id": "cover:2", "w": 300, "h": 900 } }), json!({ "name": "a name that is so long that it takes two lines and is cut after that, as there is no room.png" }), json!({ "name": "c.txt", "image": null })] {
            // A film of that shape or name.
            let more = { let mut m = film(); m.as_object_mut().unwrap().extend(more.as_object().unwrap().clone()); m };
            p.set_file(&large(true, more.clone())).unwrap();
            p.advance(11.0);
            p.output(&MainFrame::default(), &mut Output::default());
            settle(&mut p);
            assert!(below(&p).distance(was) < 0.001, "{more}");
            let (line, keys, text) = (p.ui.rect(p.parts.line.unwrap()), p.ui.rect(p.parts.keys[0].0), p.parts.text.unwrap());
            assert!(line.bottom() < keys.y && keys.bottom() < text.y && text.bottom() <= LARGE[1], "{line:?} {keys:?} {text:?}");
            assert!(p.line_rect().unwrap().bottom() <= keys.y, "each has its own place");
        }
    }

    #[test]
    fn a_film_is_scrubbed_on_its_line_while_it_goes_on_telling_where_it_is() {
        let mut p = centered(film());
        let r = p.ui.rect(p.parts.line.unwrap());
        let on = |part: f32| (r.x + r.w * part, r.y + 6.0);
        point(&mut p, on(0.3), PointerKind::Move, None);
        assert_eq!(point(&mut p, on(0.5), PointerKind::Down(Button::Primary), None), [json!({ "do": "scrub", "part": 0.5 })]);
        // News from the host doesn't take the bar away.
        let mut f = film();
        f["part"] = json!(0.26);
        p.set_file(&large(true, f)).unwrap();
        assert!(!p.rebuild);
        let moved = point(&mut p, on(0.75), PointerKind::Move, None);
        assert!((moved[0]["part"].as_f64().unwrap() - 0.75).abs() < 1e-4);
        p.ui.layout();
        assert!((p.ui.rect(p.parts.fill.unwrap()).w - r.w * 0.75).abs() < 1.0);
        assert_eq!(point(&mut p, on(0.75), PointerKind::Up(Button::Primary), None), [json!({ "do": "scrub", "part": null })]);
        assert_eq!(clock_of(p.file.as_ref().unwrap(), 0.75), "2:30 / 3:20");
        // The rest of the line stays where it is, whatever the clock says.
        let facts = p.ui.rect(p.parts.facts.unwrap());
        for part in [0.01, 0.1111, 0.5, 0.99] {
            let mut f = film();
            f["part"] = json!(part);
            p.set_file(&large(true, f)).unwrap();
            assert!(!p.rebuild);
            p.ui.layout();
            assert_eq!(p.ui.rect(p.parts.facts.unwrap()), facts);
        }
    }

    #[test]
    fn the_slider_shows_near_the_laser_and_changes_the_size_for_good() {
        let frame = MainFrame::default();
        let mut p = centered(json!({}));
        let picture = p.parts.picture.unwrap();
        point(&mut p, (picture.x + 40.0, picture.y + 40.0), PointerKind::Move, None);
        settle(&mut p);
        assert_eq!(p.size_light, 0.0);
        let hold = middle(p.size_rect().unwrap());
        point(&mut p, hold, PointerKind::Move, None);
        settle(&mut p);
        assert_eq!(p.size_light, 1.0);
        // The hand goes up by a third of its length, and the preview grows around its middle.
        let (hand, (at, _), width) = (glam::Vec3::new(0.2, -0.3, 0.9), p.shown_at(&frame), p.width);
        let from = at + glam::Vec3::new(0.3, -0.1, 0.0);
        point(&mut p, hold, PointerKind::Down(Button::Primary), Some(&aim(hand, from)));
        let up = SIZE_H / 3.0 * p.px_m();
        for _ in 0..20 {
            p.follow(&frame, Some(&aim(hand, from + glam::Vec3::Y * up)), 0, &mut Output::default());
            p.output(&frame, &mut Output::default());
        }
        let grown = (SIZES[1] / SIZES[0]).powf(1.0 / 3.0);
        assert!((p.size - grown).abs() < 0.01 && (p.width / width - grown).abs() < 0.01, "{} {grown}", p.size);
        assert!(p.shown_at(&frame).0.distance(at) < 1e-4);
        point(&mut p, hold, PointerKind::Up(Button::Primary), None);
        point(&mut p, hold, PointerKind::Leave, None);
        settle(&mut p);
        assert_eq!(p.size_light, 0.0);
        let width = p.width;
        for center in [false, true] {
            p.set_file(&large(center, json!({}))).unwrap();
            settle(&mut p);
        }
        assert_eq!(p.width, width, "the next one is as large");
    }

    #[test]
    fn a_grip_moves_it_and_the_thumbstick_pushes_and_pulls() {
        let frame = MainFrame::default();
        let mut p = centered(json!({}));
        let start = p.shown_at(&frame).0;
        let hand = glam::Vec3::new(0.2, 0.0, 0.9);
        let on = middle(p.parts.picture.unwrap());
        let step = |p: &mut Preview, poses: &Poses, t: u64| {
            p.follow(&frame, Some(poses), t * 11_000_000, &mut Output::default());
            p.output(&frame, &mut Output::default());
        };
        point(&mut p, on, PointerKind::Down(Button::Grip), Some(&aim(hand, start)));
        step(&mut p, &aim(hand, start), 0);
        assert!(p.shown_at(&frame).0.distance(start) < 0.002, "no jump");
        let there = start + glam::Vec3::new(0.7, 0.2, 0.0);
        (1..90).for_each(|t| step(&mut p, &aim(hand, there), t));
        let (at, rot) = p.shown_at(&frame);
        assert!(at.x > 0.4 && at.y > start.y && (rot * glam::Vec3::Z).x < -0.2, "it faces the user there: {at}");
        // The stick forwards, then back for longer.
        let far = |p: &Preview| p.shown_at(&frame).0.distance(hand);
        let was = far(&p);
        point(&mut p, on, PointerKind::Scroll { dx: 0.0, dy: -300.0 }, None);
        step(&mut p, &aim(hand, there), 91);
        let pushed = far(&p);
        assert!(pushed > was * 1.2);
        point(&mut p, on, PointerKind::Scroll { dx: 0.0, dy: 600.0 }, None);
        step(&mut p, &aim(hand, there), 92);
        assert!(far(&p) < was * 0.85);
        point(&mut p, (-1.0, -1.0), PointerKind::Up(Button::Grip), None);
        let left = p.shown_at(&frame).0;
        step(&mut p, &aim(hand, start), 93);
        p.set_file(&large(true, json!({ "name": "b.png", "image": { "id": "cover:2", "w": 300, "h": 900 } }))).unwrap();
        settle(&mut p);
        assert!(p.shown_at(&frame).0.distance(left) < 0.001, "it stays there, for the next file too");
        for center in [false, true] {
            p.set_file(&large(center, json!({}))).unwrap();
            settle(&mut p);
        }
        assert!(p.shown_at(&frame).0.distance(start) < 0.05, "opened again it is in the middle");
    }

    #[test]
    fn a_text_is_on_a_card_and_scrolls() {
        let line = |i: usize| json!({ "kind": { "Line": format!("line {i} of it") } });
        let text = |id: u64, lines: usize| json!({ "id": id, "blocks": (0..lines).map(line).collect::<Vec<_>>(), "more": "The first 64 kB" }).to_string();
        let mut p = Preview::default();
        p.set_text(&text(1, 300)).unwrap();
        p.set_file(&large(true, json!({ "name": "a.txt", "image": null, "text": 1 }))).unwrap();
        settle(&mut p);
        let card = p.parts.picture.unwrap();
        assert_eq!((card.w, card.h), (LARGE_PICTURE[0], LARGE_PICTURE[1]));
        let drawn = |p: &Preview| {
            let mut out = Vec::new();
            p.draw_text(&mut out);
            out
        };
        let first = drawn(&p);
        assert!((20..60).contains(&first.len()), "only what is seen: {}", first.len());
        point(&mut p, middle(card), PointerKind::Scroll { dx: 0.0, dy: 500.0 }, None);
        let mut out = Output::default();
        p.output(&MainFrame::default(), &mut out);
        assert!(matches!(out.panels[..], [PanelUpdate::Display { .. }]) && drawn(&p) != first);
        point(&mut p, middle(card), PointerKind::Scroll { dx: 0.0, dy: 1e6 }, None);
        assert!(p.text.as_ref().unwrap().doc.whole());
        assert_eq!(click(&mut p, middle(card)), ["back"]);
        // Held for long, it goes faster; after a pause it doesn't.
        point(&mut p, middle(card), PointerKind::Scroll { dx: 0.0, dy: -1e6 }, None);
        let steps = |p: &mut Preview, n: usize| {
            let was = p.text.as_ref().unwrap().scroll;
            for _ in 0..n {
                p.advance(11.0);
                point(p, (-1.0, -1.0), PointerKind::Scroll { dx: 0.0, dy: 1.0 }, None);
            }
            p.text.as_ref().unwrap().scroll - was
        };
        assert_eq!(steps(&mut p, 50), 50.0);
        assert!(steps(&mut p, 200) > 600.0);
        (0..10).for_each(|_| p.advance(11.0));
        point(&mut p, middle(card), PointerKind::Scroll { dx: 0.0, dy: -1e6 }, None);
        assert_eq!(steps(&mut p, 50), 50.0);
        // More of it comes later, and what belongs to another text doesn't.
        let more = |id: u64| json!({ "id": id, "part": 1, "blocks": [line(300), line(301)], "more": null }).to_string();
        let (whole, at) = (p.text.as_ref().unwrap().doc.about(), p.text.as_ref().unwrap().scroll);
        p.set_text(&more(9)).unwrap();
        assert_eq!(p.text.as_ref().unwrap().doc.about(), whole);
        p.set_text(&more(1)).unwrap();
        assert!(p.text.as_ref().unwrap().doc.about() > whole && p.text.as_ref().unwrap().scroll == at);
        // Another file has none, or its own.
        p.set_file(&large(true, json!({ "text": 2 }))).unwrap();
        settle(&mut p);
        assert!(drawn(&p).is_empty());
        p.set_text(&text(2, 3)).unwrap();
        settle(&mut p);
        assert_eq!(p.text.as_ref().unwrap().scroll, 0.0);
        assert!(!drawn(&p).is_empty());
    }

    #[test]
    fn a_film_in_the_preview_moves_nothing() {
        use halcyon_proto::display::Primitive;
        let place = |more: &str| {
            let mut p = Preview::default();
            let mut out = Output::default();
            p.set_file(&format!(r##"{{"name":"a.mp4","label":"MP4","icon":"file:video","tint":"#80D6B0","film":true,"image":{{"id":"cover:1","w":640,"h":360{more}}}"##)).unwrap();
            p.output(&MainFrame::default(), &mut out);
            let [PanelUpdate::Set { desc, .. }] = &out.panels[..] else { panic!() };
            // The host finds the place by the image, also when it can't be seen.
            desc.display.prims.iter().find_map(|p| if let Primitive::Image(i) = p { (i.id == "cover:1").then_some(i.rect) } else { None }).unwrap()
        };
        let still = place("}");
        assert_eq!(still.w, LARGE_PICTURE[0]);
        assert_eq!(place(r#"},"part":0.4,"length":"0:30""#), still);
        assert_eq!(place(r#","hidden":true},"part":0.4,"length":"1:02:30""#), still);
    }
}
