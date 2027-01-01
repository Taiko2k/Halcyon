//! The one window. It shows what [`crate::app`] says and asks it for the rest.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use gtk::prelude::*;
use gtk::{glib, pango};

use crate::app::{self, Act, Extra, Fix, View, Vr};
use crate::config::Runtime;
use crate::devices::{Device, Kind};
use crate::icon::{self, Floor, Icon, Ring};
use crate::jobs::{Shown, State as Job};
use crate::parts::{self, Look, Part, State, Want};
use crate::plugins::OPENHOUSE;
use crate::settings::{Page, Text};
use crate::size::{self, px};
use crate::steam::{self, Games};

fn wide() -> i32 {
    px(460)
}

/// What is longer can be scrolled.
const HIGHEST: i32 = 700;
/// In a row.
const DEVICES: i32 = 5;
/// A battery is low.
const LOW: f32 = 0.2;
const CSS: &str = include_str!("style.css");

pub fn label(class: &str) -> gtk::Label {
    let l = gtk::Label::builder().xalign(0.0).wrap(true).wrap_mode(pango::WrapMode::WordChar).build();
    if !class.is_empty() {
        l.add_css_class(class);
    }
    l
}

pub fn button(text: &str, classes: &[&str], act: impl Fn() + 'static) -> gtk::Button {
    let b = gtk::Button::with_label(text);
    classes.iter().for_each(|c| b.add_css_class(c));
    b.connect_clicked(move |_| act());
    b
}

pub fn round(what: &icon::Shape, name: &str, act: impl Fn() + 'static) -> gtk::Button {
    let b = gtk::Button::builder().child(&Icon::new(what)).valign(gtk::Align::Center).tooltip_text(name).build();
    b.add_css_class("icon");
    b.update_property(&[gtk::accessible::Property::Label(name)]);
    b.connect_clicked(move |_| act());
    b
}

pub fn set_class(w: &impl IsA<gtk::Widget>, class: &str, on: bool) {
    if on { w.add_css_class(class) } else { w.remove_css_class(class) }
}

/// A part, on the page for the setup.
struct Row {
    part: Part,
    all: gtk::Box,
    sub: gtk::Label,
    install: gtk::Button,
    bin: gtk::Button,
    switch: gtk::Switch,
    /// The switch moves because we say so, not the user.
    ours: Rc<Cell<bool>>,
}

/// A switch that asks rather than changes by itself.
fn switch(name: &str, act: impl Fn(bool) + 'static) -> (gtk::Switch, Rc<Cell<bool>>) {
    let s = gtk::Switch::builder().valign(gtk::Align::Center).build();
    s.update_property(&[gtk::accessible::Property::Label(name)]);
    let ours = Rc::new(Cell::new(false));
    let quiet = ours.clone();
    s.connect_state_set(move |_, on| {
        if !quiet.get() {
            act(on);
        }
        glib::Propagation::Stop
    });
    (s, ours)
}

fn set_switch(s: &gtk::Switch, ours: &Cell<bool>, on: bool) {
    ours.set(true);
    s.set_active(on);
    s.set_state(on);
    ours.set(false);
}

fn about(part: Part) -> &'static str {
    match part {
        Part::Gnome | Part::Kde => "Brings your desktop windows into VR",
        Part::Envision => "Lets Envision start Halcyon",
        Part::SteamVr => "Starts Halcyon with SteamVR",
        Part::Menu => "Adds Halcyon to other launchers",
    }
}

impl Row {
    fn new(part: Part, confirm: impl Fn() + 'static) -> Self {
        let all = gtk::Box::new(gtk::Orientation::Horizontal, px(10));
        all.add_css_class("row");
        let text = Text::new(part.name(), about(part), "");
        let install = button("Install", &["btn"], move || app::act(Act::Set(part, Want::Installed)));
        install.set_valign(gtk::Align::Center);
        let bin = round(&icon::BIN, &format!("Uninstall {}", part.name()), confirm);
        let (switch, ours) = switch(part.name(), move |on| {
            app::act(Act::Set(part, if on { Want::On } else { Want::Off }));
        });
        all.append(&text.all);
        all.append(&install);
        all.append(&bin);
        all.append(&switch);
        Self { part, all, sub: text.about, install, bin, switch, ours }
    }

    fn show(&self, look: &Look, working: bool) {
        let (text, warn) = match (look.state, &look.trouble) {
            _ if working => ("One moment", false),
            (_, Some(why)) => (why.as_str(), true),
            (State::Broken, _) => ("Halcyon was moved", true),
            (State::Wait, _) => (match self.part {
                Part::Gnome | Part::Kde => "Log out to finish",
                Part::Envision | Part::Menu => "Quit Envision to finish",
                Part::SteamVr => "Quit SteamVR to finish",
            }, true),
            (State::On, _) if look.old => ("Log out and back in to apply the update", true),
            _ => (about(self.part), false),
        };
        self.sub.set_text(text);
        set_class(&self.sub, "warn", warn);
        // This one has only a switch.
        let plain = self.part == Part::Menu && look.state == State::None;
        let missing = matches!(look.state, State::None | State::Broken) && !plain;
        let there = matches!(look.state, State::On | State::Off);
        self.install.set_visible(missing);
        self.install.set_label(if look.state == State::Broken { "Repair" } else { "Install" });
        set_class(&self.install, "main", self.part == parts::bridge());
        self.bin.set_visible(there && self.part != Part::Menu);
        self.switch.set_visible(there || plain);
        for w in [self.install.upcast_ref::<gtk::Widget>(), self.bin.upcast_ref(), self.switch.upcast_ref()] {
            w.set_sensitive(!working);
        }
        set_switch(&self.switch, &self.ours, look.state == State::On);
    }
}

/// On the main page.
struct PluginRow {
    all: gtk::Box,
    icon: gtk::Widget,
    sub: gtk::Label,
    /// Under the text, for what Halcyon needs first.
    fix: gtk::Button,
    want: Rc<Cell<Want>>,
    switch: gtk::Switch,
    ours: Rc<Cell<bool>>,
}

impl PluginRow {
    fn new(p: &Extra, halcyon: bool) -> Self {
        let all = gtk::Box::new(gtk::Orientation::Horizontal, px(14));
        all.add_css_class("plugin");
        if !p.about.is_empty() {
            all.set_tooltip_text(Some(&p.about));
        }
        let known = || gtk::gdk::Display::default().is_some_and(|d| gtk::IconTheme::for_display(&d).has_icon(&p.icon));
        let icon: gtk::Widget = if halcyon {
            Icon::new(&icon::MARK_SMALL).upcast()
        } else if p.icon.starts_with('/') && std::path::Path::new(&p.icon).is_file() {
            gtk::Image::builder().file(&p.icon).pixel_size(px(26)).build().upcast()
        } else if !p.icon.is_empty() && known() {
            gtk::Image::builder().icon_name(&p.icon).pixel_size(px(26)).build().upcast()
        } else {
            Icon::new(if p.id == OPENHOUSE { &icon::HOUSE } else { &icon::PLUGIN }).upcast()
        };
        icon.set_width_request(px(26));
        icon.set_valign(gtk::Align::Center);
        icon.add_css_class("own");
        let text = Text::new(&p.name, "", "");
        let want = Rc::new(Cell::new(Want::Installed));
        let wanted = want.clone();
        let fix = button("", &["btn", "main", "fix"], move || app::act(Act::Set(parts::bridge(), wanted.get())));
        fix.set_halign(gtk::Align::Start);
        fix.set_visible(false);
        text.all.append(&fix);
        let id = p.id.clone();
        let (switch, ours) = switch(&p.name, move |on| app::act(Act::Plugin(id.clone(), on)));
        all.append(&icon);
        all.append(&text.all);
        all.append(&switch);
        Self { all, icon, sub: text.about, fix, want, switch, ours }
    }

    fn show_fix(&self, fix: Option<Fix>) {
        self.fix.set_visible(fix.is_some());
        set_class(&self.all, "tall", fix.is_some());
        if let Some(f) = fix {
            self.want.set(f.want);
            self.fix.set_label(f.label);
            self.fix.update_property(&[gtk::accessible::Property::Label(&format!("{} the {}", f.label, parts::bridge().name()))]);
            self.fix.set_sensitive(!f.working);
            set_class(&self.sub, "warn", !f.working);
        }
    }

    fn show(&self, p: &Extra, busy: bool) {
        let text = if p.there { p.trouble.as_deref() } else { Some("Not installed") };
        self.sub.set_text(text.unwrap_or_default());
        self.sub.set_visible(text.is_some());
        set_class(&self.sub, "warn", p.there);
        set_class(&self.all, "missing", !p.there);
        set_class(&self.icon, "off", !p.on);
        set_switch(&self.switch, &self.ours, p.on);
        self.switch.set_sensitive(p.there && !busy);
    }
}

/// On the main page, until Steam's games can find Monado.
struct GamesRow {
    all: gtk::Box,
    sub: gtk::Label,
    add: gtk::Button,
}

impl GamesRow {
    fn new() -> Self {
        let all = gtk::Box::new(gtk::Orientation::Horizontal, px(14));
        all.add_css_class("plugin");
        all.set_tooltip_text(Some(&steam::about(&parts::base("XDG_CONFIG_HOME", ".config"))));
        let icon = Icon::new(&icon::CONTROLLER);
        icon.set_width_request(px(26));
        icon.set_valign(gtk::Align::Center);
        icon.add_css_class("own");
        let text = Text::new("Steam games", "", "");
        let add = button("Add", &["btn"], || app::act(Act::SteamGames));
        add.set_valign(gtk::Align::Center);
        add.update_property(&[gtk::accessible::Property::Label("Add the setting for Steam games")]);
        all.append(&icon);
        all.append(&text.all);
        all.append(&add);
        Self { all, sub: text.about, add }
    }

    fn show(&self, v: &View) {
        let missing = v.games == Games::Missing;
        self.all.set_visible(v.games != Games::Ready);
        self.add.set_visible(missing);
        self.sub.set_text(match &v.games_trouble {
            Some(why) if missing => why,
            _ if missing => "Some need a setting to start in VR",
            _ => "Log out and back in to finish",
        });
        set_class(&self.sub, "warn", !missing || v.games_trouble.is_some());
    }
}

/// Applies Halcyon's audio profile for VR. It is in the top of the window.
struct AudioSwitch {
    all: gtk::Box,
    switch: gtk::Switch,
    ours: Rc<Cell<bool>>,
}

impl AudioSwitch {
    fn new() -> Self {
        let all = gtk::Box::builder().spacing(px(8)).valign(gtk::Align::Center).build();
        all.add_css_class("audio");
        let name = gtk::Label::new(Some("VR audio"));
        let (switch, ours) = switch("VR audio", |on| app::act(Act::VrAudio(on)));
        // The switch is small: its name can be clicked, too.
        let (click, s) = (gtk::GestureClick::new(), switch.clone());
        click.connect_released(move |_, _, _, _| {
            if s.is_sensitive() {
                s.activate();
            }
        });
        name.add_controller(click);
        all.append(&name);
        all.append(&switch);
        Self { all, switch, ours }
    }

    fn show(&self, v: &View) {
        set_switch(&self.switch, &self.ours, v.vr_audio);
        self.switch.set_sensitive(!v.audio_fixed);
        self.all.set_tooltip_text(v.audio_fixed.then_some("Restart Halcyon to change this here"));
    }
}

/// One device: how full its battery is, and where it is.
struct Dial {
    all: gtk::Box,
    ring: Ring,
    charge: gtk::Label,
    label: gtk::Label,
}

impl Dial {
    fn new(kind: Kind) -> Self {
        let ring = Ring::new();
        ring.set_halign(gtk::Align::Center);
        let over = gtk::Overlay::builder().child(&ring).halign(gtk::Align::Center).build();
        let inside = Icon::new(match kind {
            Kind::Controller => &icon::CONTROLLER,
            Kind::Tracker => &icon::TRACKER,
        });
        inside.add_css_class("own");
        inside.set_halign(gtk::Align::Center);
        inside.set_valign(gtk::Align::Center);
        over.add_overlay(&inside);
        let charge = gtk::Label::new(None);
        charge.add_css_class("charge");
        let label = gtk::Label::builder().ellipsize(pango::EllipsizeMode::End).build();
        label.add_css_class("sub");
        let all = gtk::Box::new(gtk::Orientation::Vertical, 0);
        all.add_css_class("dial");
        all.append(&over);
        all.append(&charge);
        all.append(&label);
        Self { all, ring, charge, label }
    }

    fn show(&self, d: &Device) {
        self.ring.set(d.charge);
        self.charge.set_text(&d.charge.map_or("–".into(), |c| format!("{:.0}%", c * 100.0)));
        self.label.set_text(&d.label);
        set_class(&self.all, "low", d.charge.is_some_and(|c| c < LOW) && !d.charging);
        self.all.set_tooltip_text(Some(&if d.charging { format!("{}, charging", d.name) } else { d.name.clone() }));
    }
}

/// The runtime, and what is seldom needed.
struct Menu {
    button: gtk::MenuButton,
    /// Each with its tick and whether it is missing.
    runtimes: Vec<(Runtime, Icon, gtk::Label)>,
}

impl Menu {
    fn new(go: impl Fn(&'static str) + Clone + 'static) -> Self {
        let all = gtk::Box::new(gtk::Orientation::Vertical, 0);
        let pop = gtk::Popover::builder().child(&all).has_arrow(false).halign(gtk::Align::End).width_request(px(220)).build();
        pop.add_css_class("choices");
        let item = |text: &str, act: Box<dyn Fn()>| {
            let inside = gtk::Box::new(gtk::Orientation::Horizontal, px(8));
            let name = gtk::Label::builder().label(text).xalign(0.0).hexpand(true).build();
            inside.append(&name);
            let b = gtk::Button::builder().child(&inside).build();
            b.add_css_class("choice");
            let shut = pop.clone();
            b.connect_clicked(move |_| {
                shut.popdown();
                act();
            });
            all.append(&b);
            inside
        };
        let runtimes = Runtime::ALL.into_iter().map(|r| {
            let inside = item(r.name(), Box::new(move || app::act(Act::Runtime(r))));
            let (missing, tick) = (gtk::Label::new(Some("Not installed")), Icon::new(&icon::TICK));
            missing.add_css_class("sub");
            tick.add_css_class("own");
            inside.append(&missing);
            inside.append(&tick);
            (r, tick, missing)
        }).collect();
        let line = gtk::Separator::new(gtk::Orientation::Horizontal);
        all.append(&line);
        for (name, page) in [("Settings", SETTINGS), ("Setup", SETUP)] {
            let go = go.clone();
            let inside = item(name, Box::new(move || go(page)));
            let on = Icon::new(&icon::ON);
            on.add_css_class("own");
            inside.append(&on);
        }
        item("Data folder", Box::new(|| app::act(Act::Data)));
        item("Quit", Box::new(|| app::act(Act::Quit)));
        let button = gtk::MenuButton::builder().child(&Icon::new(&icon::MENU)).popover(&pop).valign(gtk::Align::Center).tooltip_text("Menu").build();
        button.add_css_class("opens");
        button.update_property(&[gtk::accessible::Property::Label("Menu")]);
        Self { button, runtimes }
    }

    fn show(&self, v: &View) {
        for (r, tick, missing) in &self.runtimes {
            tick.set_visible(*r == v.config.runtime);
            missing.set_visible(!v.there.has(*r));
        }
    }
}

const MAIN: &str = "main";
const SETTINGS: &str = "settings";
const ADVANCED: &str = "advanced";
const SETUP: &str = "setup";

/// The pages, and what is above them.
#[derive(Clone)]
struct Pages {
    window: gtk::Window,
    stack: gtk::Stack,
    heads: gtk::Stack,
    title: gtk::Label,
    /// What each would like to be high, and the window was last made for.
    high: Rc<Cell<i32>>,
}

impl Pages {
    fn go(&self, page: &'static str) {
        self.title.set_text(match page {
            SETTINGS => "Settings",
            ADVANCED => "Advanced",
            _ => "Setup",
        });
        self.heads.set_visible_child_name(if page == MAIN { MAIN } else { "other" });
        self.stack.set_visible_child_name(page);
        app::refresh();
    }

    fn at(&self) -> String {
        self.stack.visible_child_name().map(Into::into).unwrap_or_default()
    }

    fn back(&self) {
        self.go(if self.at() == ADVANCED { SETTINGS } else { MAIN });
    }

    /// Makes the window as high as `parts` together, if that has changed since. Nothing else
    /// changes its size: Halcyon's dashboard shows a window that can't be resized as large as it is, and
    /// stretches others to its own size, which this would undo each time.
    fn fit(&self, parts: &[&gtk::Box]) {
        let head = self.heads.measure(gtk::Orientation::Vertical, wide()).1;
        let high = parts.iter().map(|p| p.measure(gtk::Orientation::Vertical, wide()).1).sum::<i32>() + head;
        let high = high.min(px(HIGHEST));
        if self.high.replace(high) != high {
            self.window.set_default_size(wide(), high);
        }
    }
}

struct JobRow {
    id: u64,
    failed: bool,
    text: gtk::Label,
    bar: gtk::ProgressBar,
}

pub struct Window {
    window: gtk::Window,
    pages: Pages,
    menu: Menu,
    launch: gtk::Button,
    state: gtk::Box,
    dot: gtk::Box,
    running: gtk::Label,
    elsewhere: gtk::Label,
    stop: gtk::Button,
    notice: gtk::Label,
    /// Instead of devices.
    none: gtk::Overlay,
    why_none: gtk::Label,
    grid: gtk::Grid,
    dials: RefCell<Vec<(Kind, Dial)>>,
    plugins: gtk::Box,
    locked: gtk::Label,
    plugin_rows: RefCell<Vec<(Extra, PluginRow)>>,
    audio: AudioSwitch,
    games: GamesRow,
    main: gtk::Box,
    settings: Page,
    advanced: Page,
    setup: gtk::Box,
    rows: Vec<Row>,
    recall: gtk::Button,
    tray: gtk::Label,
    badge: gtk::Label,
    list: gtk::Box,
    jobs: RefCell<Option<Vec<JobRow>>>,
}

fn ask(over: &gtk::Window, question: &str, yes: &str, act: impl Fn() + 'static) {
    let w = gtk::Window::builder().transient_for(over).modal(true).decorated(false).resizable(false).build();
    w.add_css_class("ask");
    let all = gtk::Box::new(gtk::Orientation::Vertical, px(26));
    let q = label("question");
    q.set_text(question);
    q.set_width_chars(26);
    let row = gtk::Box::builder().spacing(px(8)).halign(gtk::Align::End).build();
    let close = w.clone();
    let cancel = button("Cancel", &["btn"], move || close.close());
    let close = w.clone();
    row.append(&cancel);
    row.append(&button(yes, &["btn", "main"], move || {
        close.close();
        act();
    }));
    all.append(&q);
    all.append(&row);
    w.set_child(Some(&all));
    let (keys, close) = (gtk::EventControllerKey::new(), w.clone());
    keys.connect_key_pressed(move |_, key, _, _| {
        if key == gtk::gdk::Key::Escape {
            close.close();
        }
        glib::Propagation::Proceed
    });
    w.add_controller(keys);
    w.present();
    cancel.grab_focus();
}

impl Window {
    pub fn new() -> Self {
        let css = gtk::CssProvider::new();
        css.load_from_string(&size::style(CSS));
        if let Some(d) = gtk::gdk::Display::default() {
            gtk::style_context_add_provider_for_display(&d, &css, gtk::STYLE_PROVIDER_PRIORITY_USER);
        }
        let window = gtk::Window::builder().title("Halcyon").default_width(wide()).default_height(px(490)).resizable(false).build();
        window.add_css_class("launcher");
        let heads = gtk::Stack::builder().hhomogeneous(true).build();
        let stack = gtk::Stack::builder().vhomogeneous(false).build();
        let title = label("page");
        title.set_hexpand(true);
        let pages = Pages { window: window.clone(), stack: stack.clone(), heads: heads.clone(), title: title.clone(), high: Rc::default() };
        let close = || {
            let w = window.clone();
            round(&icon::CROSS, "Close", move || w.close())
        };

        // ---- the top: mark, audio, windows, jobs, menu, close
        let top = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        top.add_css_class("top");
        let mark = Icon::new(&icon::MARK);
        mark.add_css_class("mark");
        mark.set_hexpand(true);
        mark.set_halign(gtk::Align::Start);
        mark.set_valign(gtk::Align::Center);
        let badge = gtk::Label::builder().halign(gtk::Align::End).valign(gtk::Align::Start).visible(false).build();
        badge.add_css_class("badge");
        let over = gtk::Overlay::builder().child(&Icon::new(&icon::JOBS)).build();
        over.add_overlay(&badge);
        let list = gtk::Box::new(gtk::Orientation::Vertical, 0);
        let scroll = gtk::ScrolledWindow::builder().child(&list).hscrollbar_policy(gtk::PolicyType::Never).propagate_natural_height(true).max_content_height(px(420)).width_request(px(300)).build();
        let pop = gtk::Popover::builder().child(&scroll).has_arrow(false).halign(gtk::Align::End).build();
        pop.add_css_class("jobs");
        let jobs = gtk::MenuButton::builder().child(&over).popover(&pop).valign(gtk::Align::Center).tooltip_text("Jobs").build();
        jobs.add_css_class("opens");
        jobs.update_property(&[gtk::accessible::Property::Label("Jobs")]);
        let recall = round(&icon::RECALL, "Recall windows", || app::act(Act::Recall));
        let to = pages.clone();
        let menu = Menu::new(move |page| to.go(page));
        top.append(&mark);
        let audio = AudioSwitch::new();
        top.append(&audio.all);
        top.append(&recall);
        top.append(&jobs);
        top.append(&menu.button);
        top.append(&close());

        // ---- or, on the other pages: back, name, close
        let other = gtk::Box::new(gtk::Orientation::Horizontal, px(4));
        other.add_css_class("top");
        other.add_css_class("other");
        let to = pages.clone();
        other.append(&round(&icon::BACK, "Back", move || to.back()));
        other.append(&title);
        other.append(&close());
        heads.add_named(&top, Some(MAIN));
        heads.add_named(&other, Some("other"));
        window.set_titlebar(Some(&gtk::WindowHandle::builder().child(&heads).build()));

        // ---- VR
        let main = gtk::Box::new(gtk::Orientation::Vertical, 0);
        main.add_css_class("main-part");
        let launch = button("", &["big", "main"], || app::act(Act::Launch));
        let state = gtk::Box::new(gtk::Orientation::Horizontal, px(8));
        let card = gtk::Box::builder().spacing(px(12)).hexpand(true).build();
        card.add_css_class("card");
        let dot = gtk::Box::builder().valign(gtk::Align::Center).build();
        dot.add_css_class("dot");
        let words = gtk::Box::builder().orientation(gtk::Orientation::Vertical).valign(gtk::Align::Center).build();
        let (running, elsewhere) = (label("running"), label("sub"));
        elsewhere.set_text("Started outside the launcher");
        words.append(&running);
        words.append(&elsewhere);
        card.append(&dot);
        card.append(&words);
        let stop = button("Stop", &["big"], || app::act(Act::Stop));
        state.append(&card);
        state.append(&stop);
        let notice = label("notice");
        notice.set_selectable(true);
        notice.set_can_focus(false);
        main.append(&launch);
        main.append(&state);
        main.append(&notice);

        // ---- its devices
        let floor = Floor::new();
        floor.set_height_request(px(104));
        let none = gtk::Overlay::builder().child(&floor).overflow(gtk::Overflow::Hidden).build();
        none.add_css_class("floor");
        let line = gtk::Box::builder().spacing(px(12)).halign(gtk::Align::Center).valign(gtk::Align::Center).build();
        let why_none = gtk::Label::new(None);
        line.append(&Icon::new(&icon::CONTROLLER));
        line.append(&why_none);
        none.add_overlay(&line);
        let grid = gtk::Grid::builder().column_homogeneous(true).row_spacing(px(16)).build();
        grid.add_css_class("dials");
        main.append(&none);
        main.append(&grid);

        // ---- and what starts with it
        let plugins = gtk::Box::new(gtk::Orientation::Vertical, 0);
        plugins.add_css_class("plugins");
        main.append(&plugins);
        let games = GamesRow::new();
        main.append(&games.all);
        let locked = label("no-tray");
        locked.set_text("Quit SteamVR to change its overlays");
        main.append(&locked);
        let tray = gtk::Label::new(Some("No tray found"));
        tray.add_css_class("no-tray");
        main.append(&tray);

        // ---- the rest of the computer
        let setup = gtk::Box::new(gtk::Orientation::Vertical, 0);
        setup.add_css_class("list");
        let rows: Vec<Row> = parts::all().into_iter().map(|part| {
            let w = window.clone();
            Row::new(part, move || {
                let what = match part {
                    Part::Gnome | Part::Kde => format!("Uninstall the {}?", part.name()),
                    _ => format!("Uninstall from {}?", part.name()),
                };
                ask(&w, &what, "Uninstall", move || app::act(Act::Set(part, Want::Removed)));
            })
        }).collect();
        rows.iter().for_each(|r| setup.append(&r.all));

        let to = pages.clone();
        let settings = Page::new(Some(Box::new(move || to.go(ADVANCED))));
        let advanced = Page::new(None);
        let scrolled = |w: &gtk::Box| gtk::ScrolledWindow::builder().child(w).hscrollbar_policy(gtk::PolicyType::Never).build();
        stack.add_named(&scrolled(&main), Some(MAIN));
        stack.add_named(&settings.all, Some(SETTINGS));
        stack.add_named(&advanced.all, Some(ADVANCED));
        stack.add_named(&scrolled(&setup), Some(SETUP));
        window.set_child(Some(&stack));

        let (keys, to) = (gtk::EventControllerKey::new(), pages.clone());
        keys.connect_key_pressed(move |_, key, _, _| {
            if key == gtk::gdk::Key::Escape && to.at() != MAIN {
                to.back();
                return glib::Propagation::Stop;
            }
            glib::Propagation::Proceed
        });
        window.add_controller(keys);
        window.connect_close_request(|w| {
            if app::closing() {
                w.set_visible(false);
            }
            glib::Propagation::Stop
        });
        Self {
            window, pages, menu, launch, state, dot, running, elsewhere, stop, notice, none, why_none, grid, dials: RefCell::default(),
            plugins, locked, plugin_rows: RefCell::default(), games, audio, main, settings, advanced, setup, rows, recall, tray, badge, list, jobs: RefCell::new(None),
        }
    }

    pub fn visible(&self) -> bool {
        self.window.is_visible()
    }

    pub fn present(&self, token: Option<&str>) {
        if let Some(t) = token {
            self.window.set_startup_id(t);
        }
        if !self.visible() {
            self.pages.go(MAIN);
            if !self.launch.grab_focus() {
                self.stop.grab_focus();
            }
        }
        self.window.present();
    }

    pub fn hide(&self) {
        self.window.set_visible(false);
    }

    /// `vr`: it was started here and ends, too.
    pub fn ask_quit(&self, jobs: usize, vr: bool) {
        let count = if jobs == 1 { "the job".to_owned() } else { format!("{jobs} jobs") };
        let what = match (vr, jobs) {
            (true, 0) => "Quit and stop VR?".into(),
            (true, _) => format!("Quit, stop VR and cancel {count}?"),
            _ => format!("Quit and cancel {count}?"),
        };
        ask(&self.window, &what, "Quit", || app::act(Act::QuitNow));
    }

    pub fn show(&self, v: &View) {
        self.menu.show(v);
        self.launch.set_visible(v.vr == Vr::Off);
        self.launch.set_label(&app::named("Launch", v.config.runtime));
        self.launch.set_sensitive(v.can_launch());
        self.state.set_visible(v.vr != Vr::Off);
        set_class(&self.dot, "wait", !matches!(v.vr, Vr::On(_)));
        self.running.set_text(match v.vr {
            Vr::Starting => "Starting",
            Vr::Stopping => "Stopping",
            _ => "Running",
        });
        self.elsewhere.set_visible(v.vr == Vr::On(false));
        self.stop.set_visible(v.vr != Vr::On(false));
        self.stop.set_sensitive(v.vr != Vr::Stopping);
        self.notice.set_text(v.notice.as_deref().unwrap_or_default());
        self.notice.set_visible(v.notice.is_some());

        self.show_devices(v);
        self.show_plugins(v);
        self.games.show(v);
        self.audio.show(v);
        self.settings.show(v);
        self.advanced.show(v);
        for (r, p) in self.rows.iter().zip(&v.parts) {
            r.show(&p.look, p.working);
            r.all.set_visible(p.shown);
        }
        self.recall.set_sensitive(v.windows > 0);
        self.tray.set_visible(v.no_tray);
        self.show_jobs(&v.jobs);
        match self.pages.at().as_str() {
            SETTINGS => self.pages.fit(&[&self.settings.list, &self.settings.foot]),
            ADVANCED => self.pages.fit(&[&self.advanced.list, &self.advanced.foot]),
            SETUP => self.pages.fit(&[&self.setup]),
            _ => self.pages.fit(&[&self.main]),
        }
    }

    fn show_devices(&self, v: &View) {
        let on = matches!(v.vr, Vr::On(_));
        let devices: &[Device] = if on { &v.devices } else { &[] };
        self.none.set_visible(devices.is_empty());
        self.why_none.set_text(if on && v.deviceless { "SteamVR shows its devices" } else { "No devices" });
        self.grid.set_visible(!devices.is_empty());
        let mut dials = self.dials.borrow_mut();
        if !dials.iter().map(|d| d.0).eq(devices.iter().map(|d| d.kind)) {
            while let Some(w) = self.grid.first_child() {
                self.grid.remove(&w);
            }
            *dials = devices.iter().map(|d| (d.kind, Dial::new(d.kind))).collect();
            for (i, (_, d)) in (0..).zip(dials.iter()) {
                self.grid.attach(&d.all, i % DEVICES, i / DEVICES, 1, 1);
            }
            // As wide as if all were there.
            for i in dials.len() as i32..DEVICES {
                self.grid.attach(&gtk::Box::new(gtk::Orientation::Horizontal, 0), i, 0, 1, 1);
            }
        }
        dials.iter().zip(devices).for_each(|((_, w), d)| w.show(d));
    }

    fn show_plugins(&self, v: &View) {
        let mut rows = self.plugin_rows.borrow_mut();
        let same = |a: &Extra, b: &Extra| (&a.id, &a.name, &a.icon, &a.about) == (&b.id, &b.name, &b.icon, &b.about);
        if rows.len() != v.plugins.len() || !rows.iter().zip(&v.plugins).all(|((a, _), b)| same(a, b)) {
            while let Some(w) = self.plugins.first_child() {
                self.plugins.remove(&w);
            }
            // Halcyon is the first.
            *rows = v.plugins.iter().enumerate().map(|(i, p)| (p.clone(), PluginRow::new(p, i == 0))).collect();
            rows.iter().for_each(|(_, r)| self.plugins.append(&r.all));
        }
        let busy = matches!(v.vr, Vr::Starting | Vr::Stopping);
        rows.iter().zip(&v.plugins).enumerate().for_each(|(i, ((_, r), p))| r.show(p, busy || (v.locked && i > 0)));
        if let Some((_, halcyon)) = rows.first() {
            halcyon.show_fix(v.fix);
        }
        self.locked.set_visible(v.locked && rows.len() > 1);
    }

    fn show_jobs(&self, jobs: &[Shown]) {
        let failed = |j: &Shown| matches!(j.state, Job::Failed(_));
        let bad = jobs.iter().any(failed);
        self.badge.set_visible(!jobs.is_empty());
        self.badge.set_text(&if bad { "!".into() } else { jobs.len().to_string() });
        set_class(&self.badge, "bad", bad);

        let mut rows = self.jobs.borrow_mut();
        let same = rows.as_ref().is_some_and(|r| r.iter().map(|r| (r.id, r.failed)).eq(jobs.iter().map(|j| (j.id, failed(j)))));
        if !same {
            while let Some(w) = self.list.first_child() {
                self.list.remove(&w);
            }
            if jobs.is_empty() {
                let none = label("none");
                none.set_text("No jobs");
                self.list.append(&none);
            }
            *rows = Some(jobs.iter().map(|j| self.job(j, failed(j))).collect());
        }
        for (r, j) in rows.iter().flatten().zip(jobs) {
            let (text, part) = match &j.state {
                Job::Waiting => ("Waiting".to_owned(), None),
                Job::Running(part) => (String::new(), Some(part.unwrap_or(0.0))),
                Job::Failed(why) => (format!("Failed: {why}"), None),
            };
            r.text.set_text(&text);
            r.text.set_visible(part.is_none());
            r.bar.set_visible(part.is_some());
            r.bar.set_fraction(part.unwrap_or(0.0).clamp(0.0, 1.0).into());
        }
    }

    fn job(&self, j: &Shown, failed: bool) -> JobRow {
        let all = gtk::Box::new(gtk::Orientation::Horizontal, px(2));
        all.add_css_class("job");
        let what = gtk::Box::builder().orientation(gtk::Orientation::Vertical).hexpand(true).valign(gtk::Align::Center).build();
        let name = gtk::Label::builder().label(&j.label).xalign(0.0).ellipsize(pango::EllipsizeMode::Middle).tooltip_text(&j.label).build();
        let text = label("sub");
        set_class(&text, "warn", failed);
        let bar = gtk::ProgressBar::new();
        what.append(&name);
        what.append(&text);
        what.append(&bar);
        all.append(&what);
        let id = j.id;
        if failed {
            all.append(&round(&icon::RETRY, "Try again", move || app::act(Act::Retry(id))));
        }
        all.append(&round(&icon::CROSS, if failed { "Remove" } else { "Cancel" }, move || app::act(Act::Cancel(id))));
        self.list.append(&all);
        JobRow { id, failed, text, bar }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use super::*;
    use crate::app::{Row as PartRow, There};
    use crate::config::Config;

    fn view(vr: Vr) -> View {
        let extra = |id: &str, name: &str, on| Extra { id: id.into(), name: name.into(), about: String::new(), icon: String::new(), on, there: true, trouble: None };
        View {
            vr,
            config: Config::default(),
            there: There { monado: true, wivrn: true, steamvr: true, openvr: [true; 2] },
            notice: None,
            deviceless: false,
            devices: vec![],
            plugins: vec![extra("halcyon", "Halcyon Dashboard", true), extra(OPENHOUSE, "openhouse", true), extra("b.desktop", "WayVR", false)],
            fix: None,
            locked: false,
            modes: vec!["5088×2544, 75 Hz".into(), "3840×1920, 90 Hz".into()],
            stale: false,
            running: false,
            windows: 0,
            vr_audio: false,
            audio_fixed: false,
            parts: [State::On, State::None, State::None, State::On].into_iter().enumerate().map(|(i, state)| PartRow { look: Look { state, ..Look::default() }, working: false, shown: i != 1 }).collect(),
            games: Games::Ready,
            games_trouble: None,
            jobs: vec![],
            no_tray: false,
        }
    }

    fn devices(n: usize) -> Vec<Device> {
        let all = [("Left", Some(0.82)), ("Right", Some(0.14)), ("Waist", Some(0.64)), ("Left foot", Some(0.71)), ("Right foot", None), ("Chest", Some(1.0)), ("Left knee", Some(0.4)), ("Right knee", Some(0.55)), ("Left elbow", Some(0.05)), ("Right elbow", Some(0.9))];
        all[..n].iter().enumerate().map(|(i, (label, charge))| Device { kind: if i < 2 { Kind::Controller } else { Kind::Tracker }, label: (*label).into(), name: "Device".into(), charge: *charge, charging: false }).collect()
    }

    /// Pictures of all the pages, in the folder PICTURES. Needs a display:
    /// `PICTURES=/tmp/x cargo test -p halcyon-launcher pictures -- --ignored`
    #[test]
    #[ignore = "it opens windows"]
    fn pictures() {
        let to = std::path::PathBuf::from(std::env::var_os("PICTURES").expect("PICTURES"));
        gtk::init().unwrap();
        let w = Window::new();
        let take = |name: &str, page: &'static str, v: &View| {
            w.pages.go(page);
            w.window.present();
            w.show(v);
            let wait = |ms| {
                let end = std::time::Instant::now() + std::time::Duration::from_millis(ms);
                while std::time::Instant::now() < end {
                    glib::MainContext::default().iteration(false);
                    std::thread::sleep(std::time::Duration::from_millis(5));
                }
            };
            wait(200);
            let node = (0..20).find_map(|_| {
                let s = gtk::Snapshot::new();
                gtk::WidgetPaintable::new(Some(&w.window)).snapshot(&s, w.window.width().into(), w.window.height().into());
                s.to_node().or_else(|| { wait(100); None })
            });
            let r = w.window.renderer().unwrap();
            r.render_texture(node.expect(name), None).save_to_png(to.join(format!("{name}.png"))).unwrap();
        };
        let off = view(Vr::Off);
        take("stopped", MAIN, &off);
        take("vr-audio", MAIN, &View { vr_audio: true, ..view(Vr::Off) });
        take("audio-fixed", MAIN, &View { audio_fixed: true, ..view(Vr::On(true)) });
        let mut v = view(Vr::Off);
        v.games = Games::Missing;
        take("games", MAIN, &v);
        v.games_trouble = Some("The setting can't be added: Permission denied (os error 13)".into());
        take("games-trouble", MAIN, &v);
        v.games = Games::Wait;
        take("games-added", MAIN, &v);
        let mut v = view(Vr::On(true));
        v.devices = devices(5);
        v.jobs = vec![Shown { id: 1, label: "a.mp4".into(), state: Job::Waiting }];
        v.windows = 2;
        take("running", MAIN, &v);
        v.devices = devices(10);
        take("ten", MAIN, &v);
        take("elsewhere", MAIN, &view(Vr::On(false)));
        take("starting", MAIN, &view(Vr::Starting));
        let mut v = view(Vr::Off);
        v.there = There::default();
        v.notice = Some("Monado isn't installed".into());
        (v.plugins[1].there, v.plugins[1].on) = (false, false);
        v.plugins[0].trouble = Some("Install the GNOME extension first".into());
        v.fix = Some(Fix { label: "Install", want: Want::Installed, working: false });
        take("missing", MAIN, &v);
        v.fix = Some(Fix { label: "Install", want: Want::Installed, working: true });
        v.plugins[0].trouble = Some("One moment".into());
        take("installing", MAIN, &v);
        let mut first = view(Vr::Off);
        first.fix = Some(Fix { label: "Install", want: Want::Installed, working: false });
        first.plugins[0].trouble = Some("Install the KDE bridge first".into());
        take("first-run", MAIN, &first);
        first.fix = None;
        first.plugins[0].trouble = Some("Installed. Log out and back in to finish".into());
        take("log-out", MAIN, &first);
        take("settings-missing", SETTINGS, &v);
        take("settings", SETTINGS, &View { modes: vec![], ..view(Vr::Off) });
        let mut v = view(Vr::Off);
        v.config.runtime = Runtime::SteamVr;
        take("steamvr", MAIN, &v);
        (v.vr, v.locked, v.deviceless) = (Vr::On(true), true, true);
        take("steamvr-running", MAIN, &v);
        let mut v = view(Vr::On(true));
        v.stale = true;
        v.there.openvr = [true, false];
        v.config.values = BTreeMap::from([("XRT_COMPOSITOR_SCALE_PERCENTAGE", "120"), ("U_PACING_COMP_MIN_TIME_MS", "7"), ("XRT_DEBUG_GUI", "true"), ("XRT_COMPOSITOR_DESIRED_MODE", "1"), ("LH_STICK_DEADZONE", "0.1")].map(|(k, v)| (k.to_owned(), v.to_owned())));
        v.config.variables = vec![("U_PACING_LIVE_STATS".into(), "1".into())];
        take("settings-running", SETTINGS, &v);
        take("advanced", ADVANCED, &v);
        take("setup", SETUP, &off);
        w.pages.go(MAIN);
        w.menu.button.popup();
        take("menu-open", MAIN, &off);
        let pop = w.menu.button.popover().unwrap();
        let s = gtk::Snapshot::new();
        gtk::WidgetPaintable::new(Some(&pop)).snapshot(&s, pop.width().into(), pop.height().into());
        w.window.renderer().unwrap().render_texture(s.to_node().unwrap(), None).save_to_png(to.join("menu.png")).unwrap();
    }
}
