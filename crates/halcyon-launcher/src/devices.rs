//! The controllers and trackers that Monado has, with their batteries, from its library libmonado.

use std::ffi::{CStr, CString, c_char, c_void};
use std::path::{Path, PathBuf};

use serde_json::Value;

use crate::parts::read;

type Root = *mut c_void;

/// monado.h `mnd_property`
const NAME: i32 = 0;
const SERIAL: i32 = 1;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Controller,
    Tracker,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Device {
    pub kind: Kind,
    /// Where it is, or what.
    pub label: String,
    /// Its maker's name.
    pub name: String,
    /// 0 to 1, if it says.
    pub charge: Option<f32>,
    pub charging: bool,
}

/// One as Monado has it.
#[derive(Default)]
struct Raw {
    name: String,
    serial: String,
    battery: Option<(f32, bool)>,
}

struct Library {
    create: unsafe extern "C" fn(*mut Root) -> i32,
    destroy: unsafe extern "C" fn(*mut Root),
    count: unsafe extern "C" fn(Root, *mut u32) -> i32,
    text: unsafe extern "C" fn(Root, u32, i32, *mut *const c_char) -> i32,
    role: unsafe extern "C" fn(Root, *const c_char, *mut i32) -> i32,
    battery: unsafe extern "C" fn(Root, u32, *mut bool, *mut bool, *mut f32) -> i32,
}

/// A connection with the Monado that runs.
pub struct Link {
    lib: Library,
    root: Root,
}

impl Drop for Link {
    fn drop(&mut self) {
        unsafe { (self.lib.destroy)(&mut self.root) };
    }
}

/// `prefix`: of Monado, as /usr.
fn open(prefix: Option<&Path>) -> Option<Library> {
    let near = prefix.into_iter().flat_map(|p| ["lib", "lib64"].map(|l| p.join(l).join("libmonado.so")));
    let all = std::env::var_os("LIBMONADO_PATH").map(PathBuf::from).into_iter().chain(near).chain(["libmonado.so.25", "libmonado.so"].map(PathBuf::from));
    let lib = all.filter_map(|p| CString::new(p.into_os_string().into_encoded_bytes()).ok()).find_map(|p| {
        // SAFETY: it is never closed.
        let h = unsafe { libc::dlopen(p.as_ptr(), libc::RTLD_NOW | libc::RTLD_LOCAL) };
        (!h.is_null()).then_some(h)
    })?;
    let get = |name: &CStr| {
        let p = unsafe { libc::dlsym(lib, name.as_ptr()) };
        (!p.is_null()).then_some(p)
    };
    // SAFETY: these are their types in monado.h.
    unsafe {
        Some(Library {
            create: std::mem::transmute::<*mut c_void, unsafe extern "C" fn(*mut Root) -> i32>(get(c"mnd_root_create")?),
            destroy: std::mem::transmute::<*mut c_void, unsafe extern "C" fn(*mut Root)>(get(c"mnd_root_destroy")?),
            count: std::mem::transmute::<*mut c_void, unsafe extern "C" fn(Root, *mut u32) -> i32>(get(c"mnd_root_get_device_count")?),
            text: std::mem::transmute::<*mut c_void, unsafe extern "C" fn(Root, u32, i32, *mut *const c_char) -> i32>(get(c"mnd_root_get_device_info_string")?),
            role: std::mem::transmute::<*mut c_void, unsafe extern "C" fn(Root, *const c_char, *mut i32) -> i32>(get(c"mnd_root_get_device_from_role")?),
            battery: std::mem::transmute::<*mut c_void, unsafe extern "C" fn(Root, u32, *mut bool, *mut bool, *mut f32) -> i32>(get(c"mnd_root_get_device_battery_status")?),
        })
    }
}

impl Link {
    /// Only while Monado runs: it would be waited for.
    pub fn new(prefix: Option<&Path>) -> Option<Self> {
        let lib = open(prefix)?;
        let mut root = std::ptr::null_mut();
        (unsafe { (lib.create)(&mut root) } == 0 && !root.is_null()).then_some(Self { lib, root })
    }

    fn text(&self, i: u32, what: i32) -> String {
        let mut p: *const c_char = std::ptr::null();
        if unsafe { (self.lib.text)(self.root, i, what, &mut p) } != 0 || p.is_null() {
            return String::new();
        }
        unsafe { CStr::from_ptr(p) }.to_string_lossy().trim().to_owned()
    }

    fn role(&self, name: &CStr) -> Option<usize> {
        let mut i = -1;
        let done = unsafe { (self.lib.role)(self.root, name.as_ptr(), &mut i) };
        (done == 0).then_some(i)?.try_into().ok()
    }

    /// And the headset's name. None: Monado has gone. `roles`: see [`roles`].
    pub fn read(&self, roles: &[(String, String)]) -> Option<(Vec<Device>, Option<String>)> {
        let mut n = 0;
        if unsafe { (self.lib.count)(self.root, &mut n) } != 0 {
            return None;
        }
        let all: Vec<_> = (0..n).map(|i| {
            let (mut there, mut charging, mut charge) = (false, false, 0.0);
            let done = unsafe { (self.lib.battery)(self.root, i, &mut there, &mut charging, &mut charge) };
            Raw { name: self.text(i, NAME), serial: self.text(i, SERIAL), battery: (done == 0 && there).then_some((charge, charging)) }
        }).collect();
        // Which it is may have changed; if it can't say so, Monado has gone.
        let mut i = -1;
        if unsafe { (self.lib.role)(self.root, c"left".as_ptr(), &mut i) } != 0 {
            return None;
        }
        let head = self.role(c"head");
        let name = head.and_then(|h| all.get(h)).map(|r| r.name.clone()).filter(|n| !n.is_empty());
        Some((sort(&all, head, i.try_into().ok(), self.role(c"right"), roles), name))
    }
}

/// Hands first, then the rest as Monado has them.
fn sort(all: &[Raw], head: Option<usize>, left: Option<usize>, right: Option<usize>, roles: &[(String, String)]) -> Vec<Device> {
    let has = |r: &Raw, words: &[&str]| words.iter().any(|w| r.name.to_lowercase().contains(w));
    let hand = |r: &Raw| has(r, &["hand tracking", "hand tracker", "hand-tracking"]);
    let rest = (0..all.len()).filter(|i| ![left, right].contains(&Some(*i)));
    let mut found: Vec<Device> = left.into_iter().chain(right.filter(|r| left != Some(*r))).chain(rest).filter(|i| Some(*i) != head).filter_map(|i| {
        let r = all.get(i)?;
        let held = left == Some(i) || right == Some(i);
        let controller = held || has(r, &["controller", "knuckles", "wand"]);
        if hand(r) || !(controller || r.battery.is_some() || has(r, &["tracker"])) {
            return None;
        }
        let given = roles.iter().find(|(s, _)| !r.serial.is_empty() && s.ends_with(&r.serial)).map(|(_, l)| l.clone());
        let label = match () {
            () if left == Some(i) => "Left".into(),
            () if right == Some(i) => "Right".into(),
            () if controller => "Controller".into(),
            () => given.unwrap_or_else(|| "Tracker".into()),
        };
        Some(Device {
            kind: if controller { Kind::Controller } else { Kind::Tracker },
            label,
            name: r.name.clone(),
            charge: r.battery.map(|b| b.0.clamp(0.0, 1.0)),
            charging: r.battery.is_some_and(|b| b.1),
        })
    }).collect();
    // Several without a place are told apart by a number.
    if found.iter().filter(|d| d.label == "Tracker").count() > 1 {
        found.iter_mut().filter(|d| d.label == "Tracker").enumerate().for_each(|(n, d)| d.label = format!("Tracker {}", n + 1));
    }
    found
}

/// Where the user wears the trackers, as they told SteamVR. `config`: its folder for settings.
pub fn roles(config: &Path) -> Vec<(String, String)> {
    let all = read(&config.join("steamvr.vrsettings")).map(|mut v| v["trackers"].take());
    let one = |(k, v): (&String, &Value)| {
        let role = v.as_str()?.strip_prefix("TrackerRole_").filter(|r| !matches!(*r, "None" | "Handed"))?;
        // "LeftFoot" is "Left foot".
        let words = role.chars().enumerate().flat_map(|(i, c)| {
            let new = i > 0 && c.is_uppercase();
            new.then_some(' ').into_iter().chain(std::iter::once(if new { c.to_ascii_lowercase() } else { c }))
        });
        Some((k.clone(), words.collect()))
    };
    all.as_ref().and_then(Value::as_object).into_iter().flatten().filter_map(one).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shows_what_is_held_and_worn() {
        let raw = |name: &str, serial: &str, battery| Raw { name: name.into(), serial: serial.into(), battery };
        let all = [
            raw("Bigscreen Beyond", "B", None),
            raw("Tundra Tracker", "LHR-1", Some((0.5, false))),
            raw("Valve Knuckles Right", "LHR-2", Some((0.14, false))),
            raw("Valve Knuckles Left", "LHR-3", Some((1.2, true))),
            raw("Tundra Tracker", "LHR-4", None),
            raw("Tundra Tracker", "LHR-5", None),
            raw("Hand Tracking", "", None),
            raw("Something else", "", None),
        ];
        let roles = [("/devices/htc/vive_trackerLHR-1".to_owned(), "Left foot".to_owned())];
        let found = sort(&all, Some(0), Some(3), Some(2), &roles);
        let short: Vec<_> = found.iter().map(|d| (d.label.as_str(), d.kind, d.charge, d.charging)).collect();
        assert_eq!(short, [
            ("Left", Kind::Controller, Some(1.0), true),
            ("Right", Kind::Controller, Some(0.14), false),
            ("Left foot", Kind::Tracker, Some(0.5), false),
            ("Tracker 1", Kind::Tracker, None, false),
            ("Tracker 2", Kind::Tracker, None, false),
        ]);
    }

    #[test]
    fn reads_where_trackers_are_worn() {
        let dir = std::env::temp_dir().join(format!("halcyon-devices-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("steamvr.vrsettings"), r#"{"trackers":{"/devices/x1":"TrackerRole_LeftFoot","/devices/x2":"TrackerRole_Waist","/devices/x3":"TrackerRole_None"}}"#).unwrap();
        let all = roles(&dir);
        assert_eq!(all, [("/devices/x1", "Left foot"), ("/devices/x2", "Waist")].map(|(a, b)| (a.to_owned(), b.to_owned())));
        std::fs::remove_dir_all(dir).unwrap();
    }
}
