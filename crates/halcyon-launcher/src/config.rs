//! What the user has chosen for VR: the runtime, its settings and the plugins that start with it.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde_json::{Value, json};

use crate::parts::{read, write};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Runtime {
    #[default]
    Monado,
    /// Monado's streaming server, for a Quest or another standalone headset.
    Wivrn,
    SteamVr,
}

impl Runtime {
    pub const ALL: [Runtime; 3] = [Runtime::Monado, Runtime::Wivrn, Runtime::SteamVr];

    pub fn name(self) -> &'static str {
        match self {
            Runtime::Monado => "Monado",
            Runtime::Wivrn => "WiVRn",
            Runtime::SteamVr => "SteamVR",
        }
    }

    /// An OpenXR runtime of Monado's kind: it starts Envision's plugins, and xrizer or
    /// OpenComposite run the SteamVR games.
    pub fn openxr(self) -> bool {
        matches!(self, Runtime::Monado | Runtime::Wivrn)
    }
}

/// What runs the games made for SteamVR when Monado is the runtime.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OpenVr {
    Xrizer,
    OpenComposite,
}

impl OpenVr {
    pub const ALL: [OpenVr; 2] = [OpenVr::Xrizer, OpenVr::OpenComposite];

    pub fn name(self) -> &'static str {
        match self {
            OpenVr::Xrizer => "xrizer",
            OpenVr::OpenComposite => "OpenComposite",
        }
    }
}

pub enum Kind {
    /// In the units of the variable.
    Slide { min: f64, max: f64, step: f64, default: f64, show: fn(f64) -> String },
    Switch(bool),
    /// The values and what they are called; the first one is not set at all.
    Choice(fn(&[String]) -> Vec<(String, String)>),
}

pub struct Setting {
    pub name: &'static str,
    pub about: &'static str,
    /// Monado reads these when it starts. All get the same value.
    pub vars: &'static [&'static str],
    pub kind: Kind,
    pub advanced: bool,
}

fn percent(v: f64) -> String {
    format!("{:.0}%", v * 100.0)
}

fn choices(of: &[(&str, &str)]) -> Vec<(String, String)> {
    of.iter().map(|(v, l)| ((*v).into(), (*l).into())).collect()
}

/// Monado numbers them in the order it lists them.
fn modes(known: &[String]) -> Vec<(String, String)> {
    let all = known.iter().enumerate().map(|(i, m)| (i.to_string(), m.clone()));
    std::iter::once((String::new(), "Auto".into())).chain(all).collect()
}

fn ipd(_: &[String]) -> Vec<(String, String)> {
    let all = (104..=150).map(|half| f64::from(half) / 2.0).map(|mm| (mm.to_string(), format!("{mm} mm")));
    std::iter::once((String::new(), "Auto".into())).chain(all).collect()
}

/// SteamVR's driver for devices with base stations, loaded by Monado. Monado leaves it off; the
/// launcher turns it on where SteamVR is installed.
pub const LIGHTHOUSE: &str = "STEAMVR_LH_ENABLE";

/// The headset's display mode. Only Monado knows which there are, once it has run.
pub const MODE: &str = "XRT_COMPOSITOR_DESIRED_MODE";

/// With Monado's own defaults, but for [`LIGHTHOUSE`].
pub static SETTINGS: [Setting; 14] = [
    Setting { name: "SteamVR tracking", about: "Tracks devices with SteamVR's lighthouse driver", vars: &[LIGHTHOUSE], advanced: false, kind: Kind::Switch(true) },
    Setting { name: "Resolution", about: "Higher is sharper but slower", vars: &["XRT_COMPOSITOR_SCALE_PERCENTAGE"], advanced: false, kind: Kind::Slide { min: 50.0, max: 200.0, step: 5.0, default: 140.0, show: |v| format!("{v:.0}%") } },
    Setting { name: "Display mode", about: "Resolution and refresh rate", vars: &[MODE], advanced: false, kind: Kind::Choice(modes) },
    Setting { name: "Frame time", about: "Increase to fix double vision", vars: &["U_PACING_COMP_MIN_TIME_MS"], advanced: false, kind: Kind::Slide { min: 1.0, max: 10.0, step: 0.5, default: 3.0, show: |v| format!("{v} ms") } },
    Setting { name: "Smooth pacing", about: "Keeps slow games from dropping to half rate", vars: &["U_PACING_APP_USE_MIN_FRAME_PERIOD"], advanced: false, kind: Kind::Switch(false) },
    Setting { name: "Device search", about: "How long to wait for devices", vars: &["LH_DISCOVER_WAIT_MS"], advanced: false, kind: Kind::Slide { min: 1000.0, max: 15000.0, step: 500.0, default: 3000.0, show: |v| format!("{} s", v / 1000.0) } },
    Setting { name: "Brightness", about: "Brightness of the headset", vars: &["LH_DEFAULT_BRIGHTNESS"], advanced: false, kind: Kind::Slide { min: 0.05, max: 1.0, step: 0.05, default: 1.0, show: percent } },
    Setting { name: "Sleep on exit", about: "Puts devices to sleep when VR stops", vars: &["LH_STANDBY_ON_EXIT"], advanced: false, kind: Kind::Switch(false) },
    Setting { name: "Preview window", about: "Shows the VR view on your desktop", vars: &["XRT_DEBUG_GUI", "XRT_CURATED_GUI"], advanced: false, kind: Kind::Switch(false) },
    Setting { name: "GPU compute", about: "Uses compute shaders to combine frames", vars: &["XRT_COMPOSITOR_COMPUTE"], advanced: true, kind: Kind::Switch(true) },
    Setting { name: "IPD", about: "Sets the distance between your eyes", vars: &["LH_OVERRIDE_IPD_MM"], advanced: true, kind: Kind::Choice(ipd) },
    Setting { name: "Stick deadzone", about: "Ignores slight stick drift", vars: &["LH_STICK_DEADZONE"], advanced: true, kind: Kind::Slide { min: 0.0, max: 0.5, step: 0.01, default: 0.0, show: percent } },
    Setting { name: "Hand tracking", about: "Tracks your hands with the headset cameras", vars: &["LH_HANDTRACKING"], advanced: true, kind: Kind::Choice(|_| choices(&[("", "Auto"), ("on", "On"), ("off", "Off")])) },
    Setting { name: "Log level", about: "Sets how much detail is logged", vars: &["XRT_LOG"], advanced: true, kind: Kind::Choice(|_| choices(&[("", "Warning"), ("error", "Error"), ("info", "Info"), ("debug", "Debug"), ("trace", "Trace")])) },
];

impl Setting {
    /// Under which it is kept.
    pub fn key(&self) -> &'static str {
        self.vars[0]
    }

    /// As the variable has it. Nothing if that is what Monado does anyway.
    pub fn number(&self, v: f64) -> Option<String> {
        let Kind::Slide { min, max, step, default, .. } = self.kind else { return None };
        // Rounded, so that 0.15 is not 0.15000000000000002.
        let v = (((v / step).round() * step).clamp(min, max) * 1000.0).round() / 1000.0;
        ((v - default).abs() > step / 100.0).then(|| v.to_string())
    }

    pub fn switch(&self, on: bool) -> Option<String> {
        matches!(self.kind, Kind::Switch(d) if d != on).then(|| on.to_string())
    }
}

/// Halcyon among the plugins; it has no file there.
pub const HALCYON: &str = "halcyon";

#[derive(Clone, Debug, PartialEq)]
pub struct Config {
    pub runtime: Runtime,
    /// None: whichever there is.
    pub openvr: Option<OpenVr>,
    /// Only what is not as Monado has it.
    pub values: BTreeMap<String, String>,
    pub variables: Vec<(String, String)>,
    /// Those that are on.
    pub plugins: Vec<String>,
}

impl Default for Config {
    fn default() -> Self {
        Self { runtime: Runtime::default(), openvr: None, values: BTreeMap::new(), variables: Vec::new(), plugins: vec![HALCYON.into()] }
    }
}

impl Config {
    pub fn file(config: &Path) -> PathBuf {
        config.join("halcyon/launcher.json")
    }

    pub fn load(file: &Path) -> Self {
        let Some(v) = read(file).filter(Value::is_object) else { return Self::default() };
        let text = |v: &Value| v.as_str().map(str::to_owned);
        Self {
            runtime: Runtime::ALL.into_iter().find(|r| v["runtime"] == r.name()).unwrap_or_default(),
            openvr: OpenVr::ALL.into_iter().find(|o| v["openvr"] == o.name()),
            values: v["monado"].as_object().into_iter().flatten().filter(|(k, _)| SETTINGS.iter().any(|s| s.key() == *k)).filter_map(|(k, v)| Some((k.clone(), text(v)?))).collect(),
            variables: v["variables"].as_array().into_iter().flatten().filter_map(|p| Some((text(&p[0])?, text(&p[1])?))).collect(),
            plugins: v["plugins"].as_array().map_or_else(|| Self::default().plugins, |a| a.iter().filter_map(text).collect()),
        }
    }

    pub fn save(&self, file: &Path) -> Result<(), String> {
        write(file, &json!({
            "runtime": self.runtime.name(),
            "openvr": self.openvr.map(OpenVr::name),
            "monado": self.values,
            "variables": self.variables,
            "plugins": self.plugins,
        }))
    }

    pub fn set(&mut self, key: &str, value: Option<String>) {
        match value {
            Some(v) => drop(self.values.insert(key.into(), v)),
            None => drop(self.values.remove(key)),
        }
    }

    /// Back to Monado's defaults, for one of the two pages.
    pub fn reset(&mut self, advanced: bool) {
        for s in SETTINGS.iter().filter(|s| s.advanced == advanced) {
            self.values.remove(s.key());
        }
        if advanced {
            self.variables.clear();
        }
    }

    /// There is something to reset.
    pub fn changed(&self, advanced: bool) -> bool {
        SETTINGS.iter().any(|s| s.advanced == advanced && self.values.contains_key(s.key())) || (advanced && !self.variables.is_empty())
    }

    pub fn plugin(&mut self, id: &str, on: bool) {
        self.plugins.retain(|p| p != id);
        if on {
            self.plugins.push(id.into());
        }
    }

    pub fn has(&self, id: &str) -> bool {
        self.plugins.iter().any(|p| p == id)
    }

    /// What Monado is started with.
    pub fn environment(&self) -> BTreeMap<String, String> {
        let set = SETTINGS.iter().filter_map(|s| Some((s, self.values.get(s.key())?)));
        let mut all: BTreeMap<_, _> = set.flat_map(|(s, v)| s.vars.iter().map(|k| ((*k).to_owned(), v.clone()))).collect();
        // Only names that a program can be given.
        let named = |n: &str| !n.is_empty() && !n.contains(['=', '\0']);
        all.extend(self.variables.iter().map(|(k, v)| (k.trim().to_owned(), v.clone())).filter(|(k, v)| named(k) && !v.contains('\0')));
        all
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn setting(name: &str) -> &'static Setting {
        SETTINGS.iter().find(|s| s.name == name).unwrap()
    }

    #[test]
    fn a_default_is_not_set() {
        assert_eq!(setting("Resolution").number(140.0), None);
        assert_eq!(setting("Resolution").number(121.0), Some("120".into()));
        assert_eq!(setting("Brightness").number(0.15), Some("0.15".into()));
        assert_eq!(setting("Frame time").number(99.0), Some("10".into()));
        assert_eq!(setting("GPU compute").switch(true), None);
        assert_eq!(setting("GPU compute").switch(false), Some("false".into()));
        assert_eq!(Config::default().environment(), BTreeMap::new());
    }

    #[test]
    fn it_is_the_same_after_it_was_saved() {
        let dir = std::env::temp_dir().join(format!("halcyon-config-{}", std::process::id()));
        let file = Config::file(&dir);
        assert_eq!(Config::load(&file), Config::default());
        let mut c = Config { runtime: Runtime::SteamVr, openvr: Some(OpenVr::OpenComposite), ..Config::default() };
        c.set("XRT_DEBUG_GUI", Some("true".into()));
        c.variables = vec![("A".into(), "1".into()), (String::new(), String::new())];
        c.plugin(HALCYON, false);
        c.plugin("x.desktop", true);
        c.save(&file).unwrap();
        assert_eq!(Config::load(&file), c);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn monado_gets_what_was_changed() {
        let mut c = Config::default();
        c.set("XRT_DEBUG_GUI", Some("true".into()));
        c.variables = vec![(" XRT_LOG ".into(), "trace".into()), (String::new(), "x".into()), ("a=b".into(), "x".into())];
        let all: Vec<_> = c.environment().into_iter().collect();
        assert_eq!(all, [("XRT_CURATED_GUI", "true"), ("XRT_DEBUG_GUI", "true"), ("XRT_LOG", "trace")].map(|(a, b)| (a.to_owned(), b.to_owned())));
        c.reset(false);
        assert!(!c.changed(false) && c.changed(true));
        c.reset(true);
        assert_eq!(c, Config::default());
    }
}
