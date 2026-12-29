//! The two pages with Monado's settings.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use gtk::prelude::*;
use gtk::{glib, pango};

use crate::app::{self, Act, View, Vr};
use crate::config::{Config, Kind, LIGHTHOUSE, MODE, OpenVr, Runtime, SETTINGS, Setting};
use crate::icon::{self, Icon};
use crate::runtime;
use crate::size::px;
use crate::window::{button, label, round, set_class};

/// Name, what it does, and what it sets, for those who want to know.
pub struct Text {
    pub all: gtk::Box,
    pub about: gtk::Label,
    line: gtk::Box,
}

impl Text {
    pub fn new(name: &str, about: &str, sets: &str) -> Self {
        let all = gtk::Box::builder().orientation(gtk::Orientation::Vertical).hexpand(true).valign(gtk::Align::Center).build();
        let line = gtk::Box::new(gtk::Orientation::Horizontal, px(4));
        let (n, a) = (label("name"), label("sub"));
        n.set_text(name);
        a.set_text(about);
        line.append(&n);
        all.append(&line);
        all.append(&a);
        if !sets.is_empty() {
            let s = gtk::Label::builder().label(sets).xalign(0.0).selectable(true).can_focus(false).ellipsize(pango::EllipsizeMode::End).tooltip_text(sets).build();
            s.add_css_class("var");
            all.append(&s);
        }
        Self { all, about: a, line }
    }
}

enum Control {
    Slide(gtk::Scale, gtk::Label),
    Switch(gtk::Switch),
    /// And what it offers.
    Choice(gtk::DropDown, RefCell<Vec<(String, String)>>),
}

struct Row {
    setting: &'static Setting,
    all: gtk::Box,
    about: gtk::Label,
    reset: gtk::Button,
    control: Control,
    /// It moves because we say so, not the user.
    ours: Rc<Cell<bool>>,
}

/// What it offers, if that is new.
fn offer(to: &gtk::DropDown, all: &[&str]) {
    to.set_model(Some(&gtk::StringList::new(all)));
}

impl Row {
    fn new(setting: &'static Setting) -> Self {
        let all = gtk::Box::new(gtk::Orientation::Horizontal, px(12));
        all.add_css_class("row");
        let text = Text::new(setting.name, setting.about, &setting.vars.join(", "));
        let reset = round(&icon::RESET, &format!("Reset {}", setting.name), || act_value(setting, None));
        reset.add_css_class("reset");
        text.line.append(&reset);
        all.append(&text.all);
        let ours = Rc::new(Cell::new(false));
        let quiet = ours.clone();
        let named = gtk::accessible::Property::Label(setting.name);
        let control = match setting.kind {
            Kind::Slide { min, max, step, show, .. } => {
                let s = gtk::Scale::with_range(gtk::Orientation::Horizontal, min, max, step);
                s.set_width_request(px(116));
                s.set_valign(gtk::Align::Center);
                s.set_draw_value(false);
                s.update_property(&[named]);
                // The wheel moves the list, not what happens to be under the pointer.
                for c in s.observe_controllers().snapshot() {
                    if let Ok(c) = c.downcast::<gtk::EventControllerScroll>() {
                        s.remove_controller(&c);
                    }
                }
                let value = gtk::Label::builder().xalign(1.0).width_request(px(48)).build();
                value.add_css_class("value");
                let shown = value.clone();
                s.connect_value_changed(move |s| {
                    let v = (s.value() / step).round() * step;
                    shown.set_text(&show((v * 1000.0).round() / 1000.0));
                    if !quiet.get() {
                        act_value(setting, setting.number(v));
                    }
                });
                all.append(&s);
                all.append(&value);
                Control::Slide(s, value)
            }
            Kind::Switch(_) => {
                let s = gtk::Switch::builder().valign(gtk::Align::Center).build();
                s.update_property(&[named]);
                s.connect_active_notify(move |s| {
                    if !quiet.get() {
                        act_value(setting, setting.switch(s.is_active()));
                    }
                });
                all.append(&s);
                Control::Switch(s)
            }
            Kind::Choice(_) => {
                let d = gtk::DropDown::builder().valign(gtk::Align::Center).build();
                d.update_property(&[named]);
                all.append(&d);
                Control::Choice(d, RefCell::default())
            }
        };
        let row = Self { setting, all, about: text.about, reset, control, ours };
        row.offer(&[]);
        if let Control::Choice(d, _) = &row.control {
            let quiet = row.ours.clone();
            d.connect_selected_notify(move |d| {
                if quiet.get() {
                    return;
                }
                let Kind::Choice(of) = setting.kind else { return };
                // What the modes are called doesn't matter here, only how many there are.
                let modes = vec![String::new(); d.model().map_or(0, |m| m.n_items()) as usize];
                let value = of(&modes).get(d.selected() as usize).map(|(v, _)| v.clone()).filter(|v| !v.is_empty());
                act_value(setting, value);
            });
        }
        row
    }

    fn offer(&self, modes: &[String]) {
        let (Control::Choice(d, had), Kind::Choice(of)) = (&self.control, &self.setting.kind) else { return };
        let all = of(modes);
        if *had.borrow() != all {
            offer(d, &all.iter().map(|(_, l)| l.as_str()).collect::<Vec<_>>());
            had.replace(all);
        }
    }

    fn show(&self, v: &View) {
        let value = v.config.values.get(self.setting.key());
        self.reset.set_visible(value.is_some());
        set_class(&self.all, "changed", value.is_some());
        self.ours.set(true);
        self.offer(&v.modes);
        match (&self.control, &self.setting.kind) {
            (Control::Slide(s, l), Kind::Slide { default, show, .. }) => {
                let to = value.and_then(|v| v.parse().ok()).unwrap_or(*default);
                if (s.value() - to).abs() > 1e-6 {
                    s.set_value(to);
                }
                l.set_text(&show(to));
            }
            (Control::Switch(s), Kind::Switch(default)) => {
                let on = value.map_or(*default, |v| v == "true");
                let missing = self.setting.key() == LIGHTHOUSE && !v.there.steamvr;
                self.about.set_text(if missing { "SteamVR isn't installed" } else { self.setting.about });
                set_class(&self.about, "warn", missing && on);
                s.set_active(on && !missing);
                s.set_sensitive(!missing);
            }
            (Control::Choice(d, all), _) => {
                let unknown = self.setting.key() == MODE && v.modes.is_empty();
                self.about.set_text(if unknown { "Launch VR once to list modes" } else { self.setting.about });
                let at = value.and_then(|v| all.borrow().iter().position(|(a, _)| a == v)).unwrap_or(0);
                d.set_selected(at as u32);
            }
            _ => {}
        }
        self.ours.set(false);
    }
}

fn act_value(setting: &Setting, value: Option<String>) {
    app::act(Act::Value(setting.key(), value));
}

/// Which program runs the games for SteamVR.
struct Games {
    all: gtk::Box,
    about: gtk::Label,
    choice: gtk::DropDown,
    ours: Rc<Cell<bool>>,
}

const GAMES: &str = "Runs SteamVR games on Monado";

impl Games {
    fn new() -> Self {
        let all = gtk::Box::new(gtk::Orientation::Horizontal, px(12));
        all.add_css_class("row");
        let text = Text::new("OpenVR", GAMES, "openvrpaths.vrpath");
        let choice = gtk::DropDown::builder().valign(gtk::Align::Center).build();
        choice.update_property(&[gtk::accessible::Property::Label("OpenVR")]);
        offer(&choice, &OpenVr::ALL.map(OpenVr::name));
        let ours = Rc::new(Cell::new(false));
        let quiet = ours.clone();
        choice.connect_selected_notify(move |d| {
            if let Some(o) = OpenVr::ALL.get(d.selected() as usize).filter(|_| !quiet.get()) {
                app::act(Act::OpenVr(*o));
            }
        });
        all.append(&text.all);
        all.append(&choice);
        Self { all, about: text.about, choice, ours }
    }

    fn show(&self, v: &View) {
        let there = v.there.openvr;
        let at = OpenVr::ALL.iter().position(|o| *o == runtime::chosen(&v.config, there)).unwrap_or(0);
        let missing: Vec<_> = OpenVr::ALL.iter().zip(there).filter(|(_, t)| !t).map(|(o, _)| o.name()).collect();
        self.about.set_text(&match missing[..] {
            [] => GAMES.into(),
            [one] => format!("{one} isn't installed"),
            _ => format!("{} aren't installed", missing.join(" and ")),
        });
        set_class(&self.about, "warn", !there[at]);
        self.ours.set(true);
        self.choice.set_selected(at as u32);
        self.ours.set(false);
    }
}

type Pair = (gtk::Box, gtk::Entry, gtk::Entry);

/// Any other variables.
struct Variables {
    all: gtk::Box,
    list: gtk::Box,
    rows: Rc<RefCell<Vec<Pair>>>,
    ours: Rc<Cell<bool>>,
}

fn written(rows: &[Pair]) -> Vec<(String, String)> {
    rows.iter().map(|(_, k, v)| (k.text().into(), v.text().into())).collect()
}

impl Variables {
    fn new() -> Self {
        let all = gtk::Box::new(gtk::Orientation::Vertical, 0);
        all.add_css_class("variables");
        let head = gtk::Box::new(gtk::Orientation::Horizontal, px(12));
        let list = gtk::Box::new(gtk::Orientation::Vertical, px(8));
        let rows = Rc::new(RefCell::new(Vec::new()));
        let has = rows.clone();
        head.append(&Text::new("Variables", "Sets any other Monado option", "").all);
        head.append(&round(&icon::PLUS, "Add variable", move || {
            let mut now = written(&has.borrow());
            now.push(Default::default());
            app::act(Act::Variables(now));
        }));
        all.append(&head);
        all.append(&list);
        Self { all, list, rows, ours: Rc::default() }
    }

    fn row(&self) -> Pair {
        let line = gtk::Box::new(gtk::Orientation::Horizontal, px(8));
        let entry = |name: &str| {
            let e = gtk::Entry::builder().placeholder_text(name).build();
            e.update_property(&[gtk::accessible::Property::Label(name)]);
            let (rows, quiet) = (self.rows.clone(), self.ours.clone());
            e.connect_changed(move |_| {
                if !quiet.get() {
                    app::act(Act::Variables(written(&rows.borrow())));
                }
            });
            e
        };
        let (name, value) = (entry("Name"), entry("Value"));
        name.set_hexpand(true);
        value.set_width_chars(8);
        value.set_max_width_chars(8);
        let (rows, this) = (self.rows.clone(), line.clone());
        let remove = round(&icon::CROSS, "Remove variable", move || {
            let mut now = written(&rows.borrow());
            let at = rows.borrow().iter().position(|r| r.0 == this);
            if let Some(at) = at {
                now.remove(at);
            }
            app::act(Act::Variables(now));
        });
        line.append(&name);
        line.append(&value);
        line.append(&remove);
        (line, name, value)
    }

    fn show(&self, c: &Config) {
        self.ours.set(true);
        let new = c.variables.len() > self.rows.borrow().len();
        while self.rows.borrow().len() > c.variables.len() {
            if let Some(r) = self.rows.borrow_mut().pop() {
                self.list.remove(&r.0);
            }
        }
        while self.rows.borrow().len() < c.variables.len() {
            let r = self.row();
            self.list.append(&r.0);
            self.rows.borrow_mut().push(r);
        }
        for ((_, name, value), (k, v)) in self.rows.borrow().iter().zip(&c.variables) {
            for (e, t) in [(name, k), (value, v)] {
                // The cursor stays where it is.
                if e.text() != t.as_str() {
                    e.set_text(t);
                }
            }
        }
        self.ours.set(false);
        if let Some(name) = self.rows.borrow().last().map(|r| r.1.clone()).filter(|n| new && n.text().is_empty()) {
            glib::idle_add_local_once(move || { let _ = name.grab_focus(); });
        }
    }
}

pub struct Page {
    pub all: gtk::Box,
    /// As high as it would like to be is this and what is below it.
    pub list: gtk::Box,
    pub foot: gtk::Box,
    advanced: bool,
    rows: Vec<Row>,
    games: Option<Games>,
    variables: Option<Variables>,
    note: gtk::Label,
    reset: gtk::Button,
    restart: gtk::Button,
}

impl Page {
    /// `more`: opens the advanced ones, which have no such.
    pub fn new(more: Option<Box<dyn Fn()>>) -> Self {
        let advanced = more.is_none();
        let list = gtk::Box::new(gtk::Orientation::Vertical, 0);
        list.add_css_class("list");
        let note = label("note");
        list.append(&note);
        let games = (!advanced).then(Games::new);
        games.iter().for_each(|g| list.append(&g.all));
        let rows: Vec<_> = SETTINGS.iter().filter(|s| s.advanced == advanced).map(Row::new).collect();
        rows.iter().for_each(|r| list.append(&r.all));
        let variables = advanced.then(Variables::new);
        variables.iter().for_each(|v| list.append(&v.all));
        if let Some(more) = more {
            let inside = gtk::Box::new(gtk::Orientation::Horizontal, px(8));
            let name = label("");
            name.set_text("Advanced");
            name.set_hexpand(true);
            inside.append(&name);
            inside.append(&Icon::new(&icon::ON));
            let b = gtk::Button::builder().child(&inside).build();
            b.add_css_class("more");
            b.connect_clicked(move |_| more());
            list.append(&b);
        }
        let foot = gtk::Box::builder().spacing(px(8)).homogeneous(true).build();
        foot.add_css_class("foot");
        let inside = gtk::Box::builder().spacing(px(10)).halign(gtk::Align::Center).build();
        inside.append(&Icon::new(&icon::RESET_ALL));
        inside.append(&gtk::Label::new(Some("Reset all")));
        let reset = gtk::Button::builder().child(&inside).build();
        reset.add_css_class("wide");
        reset.connect_clicked(move |_| app::act(Act::Reset(advanced)));
        let restart = button("", &["wide", "main"], || app::act(Act::Restart));
        foot.append(&reset);
        foot.append(&restart);
        let scroll = gtk::ScrolledWindow::builder().child(&list).hscrollbar_policy(gtk::PolicyType::Never).vexpand(true).build();
        let all = gtk::Box::new(gtk::Orientation::Vertical, 0);
        all.append(&scroll);
        all.append(&foot);
        Self { all, list, foot, advanced, rows, games, variables, note, reset, restart }
    }

    pub fn show(&self, v: &View) {
        // They are Monado's.
        let monado = v.config.runtime == Runtime::Monado;
        let notice = match () {
            () if !monado => Some("These settings are for Monado"),
            () if !v.there.monado => Some("Monado isn't installed"),
            () => None,
        };
        self.note.set_text(notice.unwrap_or_default());
        self.note.set_visible(notice.is_some());
        set_class(&self.note, "warn", monado);
        for r in &self.rows {
            r.show(v);
            r.all.set_sensitive(monado);
        }
        if let Some(g) = &self.games {
            g.show(v);
            g.all.set_sensitive(monado);
        }
        if let Some(x) = &self.variables {
            x.show(&v.config);
            x.all.set_sensitive(monado);
        }
        self.reset.set_sensitive(v.config.changed(self.advanced));
        self.restart.set_label(&app::named("Restart", v.config.runtime));
        self.restart.set_visible(v.stale || matches!(v.vr, Vr::Starting) && self.restart.is_visible());
        self.restart.set_sensitive(v.stale && v.there.has(v.config.runtime));
    }
}
