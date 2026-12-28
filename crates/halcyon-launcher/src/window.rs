//! The one window. It shows what [`crate::app`] says and asks it for the rest.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use gtk::prelude::*;
use gtk::{glib, pango};

use crate::app::{self, Act, Go, View};
use crate::icon::{self, Icon};
use crate::jobs::{Shown, State as Job};
use crate::parts::{self, Look, Part, State, Want};

/// As high as it is in the style.
const ROW: i32 = 72;
const CSS: &str = include_str!("style.css");

fn label(class: &str) -> gtk::Label {
    let l = gtk::Label::builder().xalign(0.0).wrap(true).wrap_mode(pango::WrapMode::WordChar).build();
    if !class.is_empty() {
        l.add_css_class(class);
    }
    l
}

fn button(text: &str, classes: &[&str], act: impl Fn() + 'static) -> gtk::Button {
    let b = gtk::Button::with_label(text);
    classes.iter().for_each(|c| b.add_css_class(c));
    b.connect_clicked(move |_| act());
    b
}

fn round(what: &icon::Shape, name: &str, act: impl Fn() + 'static) -> gtk::Button {
    let b = gtk::Button::builder().child(&Icon::new(what)).valign(gtk::Align::Center).tooltip_text(name).build();
    b.add_css_class("icon");
    b.update_property(&[gtk::accessible::Property::Label(name)]);
    b.connect_clicked(move |_| act());
    b
}

fn set_class(w: &impl IsA<gtk::Widget>, class: &str, on: bool) {
    if on { w.add_css_class(class) } else { w.remove_css_class(class) }
}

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

impl Row {
    fn new(part: Part, confirm: impl Fn() + 'static) -> Self {
        let all = gtk::Box::new(gtk::Orientation::Horizontal, 10);
        all.add_css_class("row");
        let text = gtk::Box::builder().orientation(gtk::Orientation::Vertical).hexpand(true).valign(gtk::Align::Center).build();
        let (name, sub) = (label("name"), label("sub"));
        name.set_text(part.name());
        text.append(&name);
        text.append(&sub);
        let install = button("Install", &["btn"], move || app::act(Act::Set(part, Want::Installed)));
        install.set_valign(gtk::Align::Center);
        let bin = round(&icon::BIN, &format!("Uninstall {}", part.name()), confirm);
        let switch = gtk::Switch::builder().valign(gtk::Align::Center).build();
        switch.update_property(&[gtk::accessible::Property::Label(part.name())]);
        let ours = Rc::new(Cell::new(false));
        let quiet = ours.clone();
        switch.connect_state_set(move |_, on| {
            if !quiet.get() {
                app::act(Act::Set(part, if on { Want::On } else { Want::Off }));
            }
            glib::Propagation::Stop
        });
        all.append(&text);
        all.append(&install);
        all.append(&bin);
        all.append(&switch);
        Self { part, all, sub, install, bin, switch, ours }
    }

    fn show(&self, look: &Look, working: bool) {
        let (text, warn) = match (look.state, &look.trouble) {
            _ if working => ("One moment", false),
            (_, Some(why)) => (why.as_str(), true),
            (State::None, _) => ("Not installed", false),
            (State::Broken, _) => ("Halcyon was moved", true),
            (State::Wait, _) => (match self.part {
                Part::Gnome | Part::Kde | Part::Menu => "Log out to finish",
                Part::Envision => "Quit Envision to finish",
                Part::SteamVr => "Quit SteamVR to finish",
            }, true),
            (State::Off, _) => ("Off", false),
            (State::On, _) if look.old => ("Log out and back in to apply the update", true),
            (State::On, _) => (match self.part {
                Part::Gnome | Part::Kde => "On",
                Part::Envision => "Starts with Envision",
                Part::SteamVr => "Starts with SteamVR",
                Part::Menu => "Installed",
            }, false),
        };
        self.sub.set_text(text);
        set_class(&self.sub, "warn", warn);
        let missing = matches!(look.state, State::None | State::Broken);
        let there = matches!(look.state, State::On | State::Off);
        self.install.set_visible(missing);
        self.install.set_label(if look.state == State::Broken { "Repair" } else { "Install" });
        set_class(&self.install, "main", self.part == parts::bridge());
        self.bin.set_visible(there);
        self.switch.set_visible(there);
        for w in [self.install.upcast_ref::<gtk::Widget>(), self.bin.upcast_ref(), self.switch.upcast_ref()] {
            w.set_sensitive(!working);
        }
        self.ours.set(true);
        self.switch.set_active(look.state == State::On);
        self.switch.set_state(look.state == State::On);
        self.ours.set(false);
    }
}

/// What is seldom needed.
struct Menu {
    button: gtk::MenuButton,
    entry: gtk::Button,
    /// Why the entry could not be changed.
    trouble: gtk::Label,
    /// The entry is there.
    there: Rc<Cell<bool>>,
}

impl Menu {
    fn new(over: &gtk::Window) -> Self {
        let all = gtk::Box::new(gtk::Orientation::Vertical, 0);
        let pop = gtk::Popover::builder().child(&all).has_arrow(false).halign(gtk::Align::End).build();
        pop.add_css_class("choices");
        let item = |text: &str, act: Box<dyn Fn()>| {
            let shut = pop.clone();
            let b = button(text, &["choice"], move || {
                shut.popdown();
                act();
            });
            if let Some(l) = b.child().and_downcast::<gtk::Label>() {
                l.set_xalign(0.0);
            }
            all.append(&b);
            b
        };
        item("Open data folder", Box::new(|| app::act(Act::Data)));
        let there = Rc::new(Cell::new(false));
        let (is, w) = (there.clone(), over.clone());
        let entry = item("", Box::new(move || {
            if is.get() {
                ask(&w, "Uninstall the desktop menu entry?", "Uninstall", || app::act(Act::Set(Part::Menu, Want::Removed)));
            } else {
                app::act(Act::Set(Part::Menu, Want::Installed));
            }
        }));
        let trouble = label("sub");
        trouble.add_css_class("warn");
        trouble.set_max_width_chars(28);
        all.append(&trouble);
        let button = gtk::MenuButton::builder().child(&Icon::new(&icon::MENU)).popover(&pop).valign(gtk::Align::Center).tooltip_text("Menu").build();
        button.add_css_class("opens");
        button.update_property(&[gtk::accessible::Property::Label("Menu")]);
        Self { button, entry, trouble, there }
    }

    fn show(&self, look: &Look, working: bool) {
        self.there.set(look.state == State::On);
        self.entry.set_label(match look.state {
            State::On => "Uninstall desktop menu entry",
            State::Broken => "Repair desktop menu entry",
            _ => "Install desktop menu entry",
        });
        self.entry.set_sensitive(!working);
        self.trouble.set_text(look.trouble.as_deref().unwrap_or_default());
        self.trouble.set_visible(look.trouble.is_some());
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
    title: gtk::Label,
    sub: gtk::Label,
    menu: Menu,
    go: gtk::Button,
    exit: gtk::Button,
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
    let all = gtk::Box::new(gtk::Orientation::Vertical, 26);
    let q = label("question");
    q.set_text(question);
    q.set_width_chars(26);
    let row = gtk::Box::builder().spacing(8).halign(gtk::Align::End).build();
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
        css.load_from_string(CSS);
        if let Some(d) = gtk::gdk::Display::default() {
            gtk::style_context_add_provider_for_display(&d, &css, gtk::STYLE_PROVIDER_PRIORITY_USER);
        }
        let window = gtk::Window::builder().title("Halcyon").default_width(480).default_height(590).build();
        window.add_css_class("launcher");

        // ---- the top: mark, jobs, close
        let top = gtk::Box::new(gtk::Orientation::Horizontal, 4);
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
        let scroll = gtk::ScrolledWindow::builder().child(&list).hscrollbar_policy(gtk::PolicyType::Never).propagate_natural_height(true).max_content_height(420).width_request(300).build();
        let pop = gtk::Popover::builder().child(&scroll).has_arrow(false).halign(gtk::Align::End).build();
        let jobs = gtk::MenuButton::builder().child(&over).popover(&pop).valign(gtk::Align::Center).tooltip_text("Jobs").build();
        jobs.add_css_class("opens");
        jobs.update_property(&[gtk::accessible::Property::Label("Jobs")]);
        let w = window.clone();
        top.append(&mark);
        let menu = Menu::new(&window);
        top.append(&menu.button);
        top.append(&jobs);
        top.append(&round(&icon::CROSS, "Close", move || w.close()));
        window.set_titlebar(Some(&gtk::WindowHandle::builder().child(&top).build()));

        // ---- Halcyon itself
        let main = gtk::Box::new(gtk::Orientation::Vertical, 0);
        main.add_css_class("main-part");
        let (title, sub) = (label("title"), label("sub"));
        let line = gtk::Box::new(gtk::Orientation::Horizontal, 10);
        line.add_css_class("go");
        let go = button("Launch Halcyon", &["big", "main"], || app::act(Act::Go));
        go.set_hexpand(true);
        let exit = button("Exit", &["big"], || app::act(Act::Exit));
        line.append(&go);
        line.append(&exit);
        main.append(&title);
        main.append(&sub);
        main.append(&line);

        // ---- the rest of the computer
        let rows: Vec<Row> = parts::all().into_iter().filter(|p| *p != Part::Menu).map(|part| {
            let w = window.clone();
            Row::new(part, move || {
                let what = match part {
                    Part::Gnome | Part::Kde => format!("Uninstall the {}?", part.name()),
                    _ => format!("Uninstall from {}?", part.name()),
                };
                ask(&w, &what, "Uninstall", move || app::act(Act::Set(part, Want::Removed)));
            })
        }).collect();
        rows.iter().for_each(|r| main.append(&r.all));
        // Shown if it is there.
        rows[1].all.set_visible(false);
        let inside = gtk::Box::builder().spacing(12).halign(gtk::Align::Center).build();
        inside.append(&Icon::new(&icon::RECALL));
        inside.append(&gtk::Label::new(Some("Recall windows")));
        let recall = gtk::Button::builder().child(&inside).vexpand(true).valign(gtk::Align::End).build();
        recall.add_css_class("big");
        recall.connect_clicked(|_| app::act(Act::Recall));
        main.append(&recall);
        let tray = gtk::Label::new(Some("No tray found"));
        tray.add_css_class("no-tray");
        main.append(&tray);
        window.set_child(Some(&gtk::ScrolledWindow::builder().child(&main).hscrollbar_policy(gtk::PolicyType::Never).build()));

        window.connect_close_request(|w| {
            if app::closing() {
                w.set_visible(false);
            }
            glib::Propagation::Stop
        });
        Self { window, title, sub, menu, go, exit, rows, recall, tray, badge, list, jobs: RefCell::new(None) }
    }

    pub fn visible(&self) -> bool {
        self.window.is_visible()
    }

    pub fn present(&self, token: Option<&str>) {
        if let Some(t) = token {
            self.window.set_startup_id(t);
        }
        if !self.visible() {
            self.go.grab_focus();
        }
        self.window.present();
    }

    pub fn ask_quit(&self, jobs: usize) {
        let what = if jobs == 1 { "Quit and cancel the job?".into() } else { format!("Quit and cancel {jobs} jobs?") };
        ask(&self.window, &what, "Quit", || app::act(Act::QuitNow));
    }

    pub fn show(&self, v: &View) {
        self.title.set_text(if v.running { "Halcyon is running" } else { "Halcyon is off" });
        self.sub.set_text(&v.sub.0);
        set_class(&self.sub, "warn", v.sub.1);
        self.go.set_label(if v.running { "Restart Halcyon" } else { "Launch Halcyon" });
        self.go.set_sensitive(v.go == Go::Ready);
        self.exit.set_visible(v.running);
        self.exit.set_sensitive(v.go != Go::Busy);
        for (part, p) in parts::all().into_iter().zip(&v.parts) {
            let Some(r) = self.rows.iter().find(|r| r.part == part) else {
                self.menu.show(&p.look, p.working);
                continue;
            };
            r.show(&p.look, p.working);
            if r.all.get_visible() != p.shown {
                r.all.set_visible(p.shown);
                // The window has room for the usual rows.
                let (w, h) = self.window.default_size();
                self.window.set_default_size(w, if p.shown { h + ROW } else { h - ROW });
            }
        }
        self.recall.set_sensitive(v.windows > 0);
        self.tray.set_visible(v.no_tray);
        if let Some(main) = self.tray.parent() {
            set_class(&main, "trayless", v.no_tray);
        }
        self.show_jobs(&v.jobs);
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
        let all = gtk::Box::new(gtk::Orientation::Horizontal, 2);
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
