//! The icon in the tray, by the StatusNotifierItem and dbusmenu interfaces, and whether there is a
//! tray at all. GNOME only has one with an extension.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use zbus::blocking::{Connection, MessageIterator};
use zbus::object_server::SignalEmitter;
use zbus::zvariant::{ObjectPath, OwnedValue, StructureBuilder, Value};

use crate::jobs::thread;

const ITEM: &str = "/StatusNotifierItem";
/// Directly in the folder we name: GNOME's tray doesn't look into those below it.
const ICON: &str = "halcyon-vr-symbolic";
const MENU: &str = "/MenuBar";
const WATCHER: &str = "org.kde.StatusNotifierWatcher";
/// A shell that starts its extensions anew has no tray for a moment.
const GRACE: Duration = Duration::from_secs(10);

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Item {
    pub id: i32,
    /// Without one it is a line.
    pub label: String,
    pub enabled: bool,
    pub inside: Vec<Item>,
}

impl Item {
    pub fn new(id: i32, label: impl Into<String>, enabled: bool) -> Self {
        Self { id, label: label.into(), enabled, inside: Vec::new() }
    }
}

type Properties = HashMap<String, OwnedValue>;
type Node = (i32, Properties, Vec<OwnedValue>);

fn value<'a>(v: impl Into<Value<'a>>) -> OwnedValue {
    v.into().try_to_owned().expect("no file descriptors")
}

fn properties(i: &Item) -> Properties {
    let mut p = Properties::new();
    if i.label.is_empty() {
        p.insert("type".into(), value("separator"));
        return p;
    }
    // A single underscore would mark a letter.
    p.insert("label".into(), value(i.label.replace('_', "__")));
    p.insert("enabled".into(), value(i.enabled));
    if !i.inside.is_empty() {
        p.insert("children-display".into(), value("submenu"));
    }
    p
}

fn node(i: &Item, depth: i32) -> Node {
    let inside = if depth == 0 { &[][..] } else { &i.inside };
    let of = |c: &Item| {
        let (id, p, more) = node(c, depth - 1);
        let more: Vec<Value> = more.into_iter().map(Value::from).collect();
        value(StructureBuilder::new().add_field(id).add_field(p).add_field(more).build().expect("it has fields"))
    };
    (i.id, properties(i), inside.iter().map(of).collect())
}

fn find(i: &Item, id: i32) -> Option<&Item> {
    if i.id == id { Some(i) } else { i.inside.iter().find_map(|c| find(c, id)) }
}

/// What it is for the rest of the launcher.
pub trait Owner: Send + Sync {
    fn chosen(&self, id: i32);
    fn activated(&self);
    /// Looks once more at how things stand, for a menu that is about to open.
    fn menu(&self) -> Vec<Item>;
    /// There is a tray with our icon, or none.
    fn tray(&self, there: bool);
}

struct Shared {
    root: Mutex<(u32, Item)>,
    owner: Arc<dyn Owner>,
}

impl Shared {
    /// True if it is another one.
    fn set(&self, items: Vec<Item>) -> Option<u32> {
        let mut r = self.root.lock().unwrap();
        if r.1.inside == items {
            return None;
        }
        (r.0, r.1.inside) = (r.0 + 1, items);
        Some(r.0)
    }
}

struct Menu(Arc<Shared>);

#[zbus::interface(name = "com.canonical.dbusmenu")]
impl Menu {
    fn get_layout(&self, parent: i32, depth: i32, _names: Vec<String>) -> zbus::fdo::Result<(u32, Node)> {
        let r = self.0.root.lock().unwrap();
        let i = find(&r.1, parent).ok_or_else(|| zbus::fdo::Error::InvalidArgs("no such item".into()))?;
        Ok((r.0, node(i, depth)))
    }

    fn get_group_properties(&self, ids: Vec<i32>, _names: Vec<String>) -> Vec<(i32, Properties)> {
        fn all<'a>(i: &'a Item, to: &mut Vec<&'a Item>) {
            to.push(i);
            i.inside.iter().for_each(|c| all(c, to));
        }
        let r = self.0.root.lock().unwrap();
        let mut list = Vec::new();
        all(&r.1, &mut list);
        list.into_iter().filter(|i| ids.is_empty() || ids.contains(&i.id)).map(|i| (i.id, properties(i))).collect()
    }

    fn get_property(&self, id: i32, name: String) -> zbus::fdo::Result<OwnedValue> {
        let r = self.0.root.lock().unwrap();
        find(&r.1, id).and_then(|i| properties(i).remove(&name)).ok_or_else(|| zbus::fdo::Error::InvalidArgs("no such property".into()))
    }

    fn event(&self, id: i32, event: String, _data: Value<'_>, _time: u32) {
        let enabled = find(&self.0.root.lock().unwrap().1, id).is_some_and(|i| i.enabled && i.inside.is_empty());
        if event == "clicked" && enabled {
            self.0.owner.chosen(id);
        }
    }

    fn event_group(&self, events: Vec<(i32, String, OwnedValue, u32)>) -> Vec<i32> {
        events.into_iter().for_each(|(id, event, _, _)| self.event(id, event, Value::from(0), 0));
        Vec::new()
    }

    async fn about_to_show(&self, #[zbus(signal_emitter)] to: SignalEmitter<'_>, _id: i32) -> bool {
        let new = self.0.set(self.0.owner.menu());
        if let Some(revision) = new {
            let _ = Self::layout_updated(&to, revision, 0).await;
        }
        new.is_some()
    }

    async fn about_to_show_group(&self, #[zbus(signal_emitter)] to: SignalEmitter<'_>, _ids: Vec<i32>) -> (Vec<i32>, Vec<i32>) {
        (if self.about_to_show(to, 0).await { vec![0] } else { Vec::new() }, Vec::new())
    }

    #[zbus(signal)]
    async fn layout_updated(to: &SignalEmitter<'_>, revision: u32, parent: i32) -> zbus::Result<()>;

    #[zbus(property)]
    fn version(&self) -> u32 {
        3
    }
    #[zbus(property)]
    fn text_direction(&self) -> &str {
        "ltr"
    }
    #[zbus(property)]
    fn status(&self) -> &str {
        "normal"
    }
    #[zbus(property)]
    fn icon_theme_path(&self) -> Vec<String> {
        Vec::new()
    }
}

struct Notifier {
    owner: Arc<dyn Owner>,
    icons: String,
}

#[zbus::interface(name = "org.kde.StatusNotifierItem")]
impl Notifier {
    fn activate(&self, _x: i32, _y: i32) {
        self.owner.activated();
    }
    fn secondary_activate(&self, _x: i32, _y: i32) {
        self.owner.activated();
    }
    fn context_menu(&self, _x: i32, _y: i32) {}
    fn scroll(&self, _delta: i32, _orientation: String) {}

    #[zbus(property)]
    fn category(&self) -> &str {
        "ApplicationStatus"
    }
    #[zbus(property)]
    fn id(&self) -> &str {
        "halcyon-launcher"
    }
    #[zbus(property)]
    fn title(&self) -> &str {
        "Halcyon"
    }
    #[zbus(property)]
    fn status(&self) -> &str {
        "Active"
    }
    #[zbus(property)]
    fn window_id(&self) -> i32 {
        0
    }
    #[zbus(property)]
    fn icon_name(&self) -> &str {
        // The panel gives it its own colour, for the name's sake.
        ICON
    }
    #[zbus(property)]
    fn icon_theme_path(&self) -> &str {
        &self.icons
    }
    #[zbus(property)]
    fn tool_tip(&self) -> (String, Vec<(i32, i32, Vec<u8>)>, String, String) {
        (String::new(), Vec::new(), "Halcyon".into(), String::new())
    }
    #[zbus(property)]
    fn item_is_menu(&self) -> bool {
        false
    }
    #[zbus(property)]
    fn menu(&self) -> ObjectPath<'_> {
        ObjectPath::from_static_str_unchecked(MENU)
    }
}

#[derive(Clone)]
pub struct Tray {
    bus: Connection,
    shared: Arc<Shared>,
}

/// Our icon is shown.
fn shown(bus: &Connection) -> bool {
    let call = |to: &str, path: &str, iface: &str, method: &str, arg: &str| bus.call_method(Some(to), path, Some(iface), method, &(arg,));
    let there = call("org.freedesktop.DBus", "/org/freedesktop/DBus", "org.freedesktop.DBus", "NameHasOwner", WATCHER);
    if !there.is_ok_and(|m| m.body().deserialize::<bool>().unwrap_or(false)) {
        return false;
    }
    let host = bus.call_method(Some(WATCHER), "/StatusNotifierWatcher", Some("org.freedesktop.DBus.Properties"), "Get", &(WATCHER, "IsStatusNotifierHostRegistered"));
    let host = host.ok().and_then(|m| m.body().deserialize::<OwnedValue>().ok().and_then(|v| bool::try_from(v).ok()));
    host == Some(true) && bus.unique_name().is_some_and(|n| call(WATCHER, "/StatusNotifierWatcher", WATCHER, "RegisterStatusNotifierItem", n).is_ok())
}

impl Tray {
    pub fn new(bus: Connection, icons: String, owner: Arc<dyn Owner>) -> zbus::Result<Self> {
        let root = Item { inside: owner.menu(), ..Item::new(0, "Halcyon", true) };
        let shared = Arc::new(Shared { root: Mutex::new((1, root)), owner: owner.clone() });
        bus.object_server().at(MENU, Menu(shared.clone()))?;
        bus.object_server().at(ITEM, Notifier { owner: owner.clone(), icons })?;
        // A connection of its own hears of others, so ours is not held up.
        let (ours, listens) = (bus.clone(), Connection::session()?);
        thread("tray", move || {
            for rule in [
                format!("type='signal',sender='org.freedesktop.DBus',member='NameOwnerChanged',arg0='{WATCHER}'"),
                format!("type='signal',interface='{WATCHER}',member='StatusNotifierHostRegistered'"),
                format!("type='signal',interface='{WATCHER}',member='StatusNotifierHostUnregistered'"),
            ] {
                let _ = listens.call_method(Some("org.freedesktop.DBus"), "/org/freedesktop/DBus", Some("org.freedesktop.DBus"), "AddMatch", &(rule,));
            }
            let there = Arc::new(Mutex::new((0u64, false)));
            let look = || {
                let is = shown(&ours);
                let mut now = there.lock().unwrap();
                (now.0, now.1) = (now.0 + 1, is);
                if is {
                    return owner.tray(true);
                }
                let (count, there, owner) = (now.0, there.clone(), owner.clone());
                thread("tray-grace", move || {
                    std::thread::sleep(GRACE);
                    if there.lock().unwrap().0 == count {
                        owner.tray(false);
                    }
                });
            };
            look();
            for m in MessageIterator::from(&listens).flatten() {
                let h = m.header();
                if h.member().is_some_and(|n| n == "NameOwnerChanged" || n.starts_with("StatusNotifierHost")) {
                    look();
                }
            }
        });
        Ok(Self { bus, shared })
    }

    pub fn set(&self, items: Vec<Item>) {
        if let Some(revision) = self.shared.set(items) {
            let _ = self.bus.emit_signal(None::<&str>, MENU, "com.canonical.dbusmenu", "LayoutUpdated", &(revision, 0i32));
        }
    }
}

pub fn notify(bus: &Connection, title: &str, text: &str) {
    let to = "org.freedesktop.Notifications";
    let hints: HashMap<&str, Value> = [("desktop-entry", Value::from("org.halcyon.Launcher"))].into();
    let plain = |s: &str| s.replace('&', "&amp;").replace('<', "&lt;");
    let r = bus.call_method(Some(to), "/org/freedesktop/Notifications", Some(to), "Notify", &("Halcyon", 0u32, "halcyon-vr", title, plain(text), Vec::<&str>::new(), hints, -1i32));
    if let Err(e) = r {
        log::warn!("no notification: {e}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_icon_is_where_we_say() {
        let icon = format!("{}/../../data/icons/tray/{ICON}.svg", env!("CARGO_MANIFEST_DIR"));
        let svg = std::fs::read_to_string(icon).unwrap();
        // A tray only colours what is filled.
        assert!(svg.contains("currentColor") && !svg.contains("stroke"));
    }

    #[test]
    fn a_menu_is_told_as_deep_as_asked() {
        let jobs = Item { inside: vec![Item::new(1001, "Cancel a_b.mp4", true)], ..Item::new(5, "Jobs (1)", true) };
        let root = Item { inside: vec![Item::new(1, "Show launcher", true), Item::new(6, "", false), jobs], ..Item::new(0, "Halcyon", true) };
        let (_, p, inside) = node(&root, -1);
        assert_eq!((p["children-display"].clone(), inside.len()), (value("submenu"), 3));
        assert!(node(&root, 0).2.is_empty());
        assert_eq!(properties(find(&root, 1001).unwrap())["label"], value("Cancel a__b.mp4"));
        assert_eq!(properties(find(&root, 6).unwrap())["type"], value("separator"));
    }
}
