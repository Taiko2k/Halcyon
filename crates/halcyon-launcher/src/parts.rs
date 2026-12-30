//! What connects Halcyon with the rest of the computer: the desktop's bridge, Envision and SteamVR.
//! Whether each is there and on, and changing that. The scripts in tools/ install and remove.
//! None of it is for the thread of the window.

use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use gtk::gio;
use gtk::gio::prelude::*;
use serde_json::{Value, json};
use zbus::zvariant::OwnedValue;

use crate::overlays::{self, Overlay};

const UUID: &str = "halcyon@halcyon.local";
const STEAMVR_KEY: &str = "org.halcyon.host";
/// Of the shell's states of an extension.
const ACTIVE: f64 = 1.0;
const FAILED: [f64; 2] = [3.0, 4.0];

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Part {
    /// The extension: Halcyon's bridge to GNOME.
    Gnome,
    /// Its bridge to KDE Plasma.
    Kde,
    /// Halcyon in Envision's list of plugins. It is shown as one with the menu entry.
    Envision,
    SteamVr,
    /// Halcyon's desktop files: the launcher's in the app menu, and the plugin's for Envision. Off,
    /// neither is there.
    Menu,
}

/// As they are shown: the bridge that is needed here, then the other desktop's.
pub fn all() -> [Part; 4] {
    let [ours, other] = if kde() { [Part::Kde, Part::Gnome] } else { [Part::Gnome, Part::Kde] };
    [ours, other, Part::SteamVr, Part::Menu]
}

/// The bridge to the desktop that runs.
pub fn bridge() -> Part {
    all()[0]
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum State {
    #[default]
    None,
    Off,
    On,
    /// Something is to be done elsewhere first.
    Wait,
    /// It leads to where Halcyon is not, or no longer.
    Broken,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Want {
    Installed,
    On,
    Off,
    Removed,
}

pub fn kde() -> bool {
    std::env::var("XDG_CURRENT_DESKTOP").is_ok_and(|d| d.split(':').any(|x| x == "KDE"))
}

impl Part {
    pub fn name(self) -> &'static str {
        match self {
            Part::Kde => "KDE bridge",
            Part::Gnome => "GNOME extension",
            Part::Envision => "Envision",
            Part::SteamVr => "SteamVR",
            Part::Menu => "Menu entry",
        }
    }

    /// The program that writes its settings back when it ends, over ours.
    fn keeper(self) -> Option<&'static str> {
        match self {
            Part::Gnome | Part::Kde | Part::Menu => None,
            Part::Envision => Some("envision"),
            Part::SteamVr => Some("vrserver"),
        }
    }
}

/// The user's processes with this name.
pub fn processes(name: &str) -> Vec<i32> {
    let uid = unsafe { libc::getuid() };
    let all = fs::read_dir("/proc").into_iter().flatten().flatten();
    all.filter_map(|e| {
        let pid: i32 = e.file_name().to_str()?.parse().ok()?;
        // The folder of one with special rights, such as Monado's, is root's; what it says of itself is right.
        let owner = || fs::read_to_string(e.path().join("status")).ok()?.lines().find_map(|l| l.strip_prefix("Uid:")?.split_whitespace().next()?.parse::<u32>().ok());
        let ours = fs::read_to_string(e.path().join("comm")).ok()?.trim_end() == name && owner() == Some(uid);
        ours.then_some(pid)
    }).collect()
}

pub struct Places {
    /// The folder Halcyon was built in.
    pub root: PathBuf,
    /// With its programs.
    pub programs: PathBuf,
    pub home: PathBuf,
    pub data: PathBuf,
    pub config: PathBuf,
}

pub fn base(var: &str, otherwise: &str) -> PathBuf {
    let set = std::env::var_os(var).map(PathBuf::from).filter(|p| p.is_absolute());
    set.unwrap_or_else(|| PathBuf::from(std::env::var_os("HOME").unwrap_or_default()).join(otherwise))
}

impl Places {
    pub fn find() -> Option<Self> {
        let programs = std::env::current_exe().ok()?.parent()?.to_path_buf();
        // Or it was built into a folder elsewhere.
        let built = Path::new(env!("CARGO_MANIFEST_DIR")).ancestors();
        let root = programs.ancestors().chain(built).find(|a| a.join("tools/halcyon-host-run.sh").is_file())?.to_path_buf();
        Some(Self { root, programs, home: PathBuf::from(std::env::var_os("HOME").unwrap_or_default()), data: base("XDG_DATA_HOME", ".local/share"), config: base("XDG_CONFIG_HOME", ".config") })
    }

    /// Halcyon's own data: models, layouts, history.
    pub fn own_data(&self) -> PathBuf {
        self.data.join("halcyon")
    }

    fn envision_entry(&self) -> PathBuf {
        self.data.join("applications/halcyon.desktop")
    }

    fn envision_settings(&self) -> PathBuf {
        self.config.join("envision/envision.json")
    }

    fn menu_entry(&self) -> PathBuf {
        self.data.join("applications/org.halcyon.Launcher.desktop")
    }

    fn manifest(&self) -> PathBuf {
        self.data.join("halcyon/openvr/halcyon.vrmanifest")
    }

    /// SteamVR's folder for settings.
    pub fn steamvr(&self) -> Option<PathBuf> {
        let list = read(&self.config.join("openvr/openvrpaths.vrpath"))?;
        list["config"].as_array()?.iter().filter_map(Value::as_str).map(PathBuf::from).find(|p| p.is_dir())
    }
}

pub fn read(file: &Path) -> Option<Value> {
    serde_json::from_slice(&fs::read(file).ok()?).ok()
}

/// Through a link, and never half of it.
pub fn write(file: &Path, value: &Value) -> Result<(), String> {
    let why = |e: std::io::Error| format!("{} can't be written: {e}", file.file_name().unwrap_or_default().to_string_lossy());
    let real = file.canonicalize().unwrap_or_else(|_| file.to_path_buf());
    if let Some(p) = real.parent() {
        fs::create_dir_all(p).map_err(why)?;
    }
    let new = real.with_file_name(format!(".{}.halcyon-{}", real.file_name().unwrap_or_default().to_string_lossy(), std::process::id()));
    let made = fs::write(&new, serde_json::to_vec_pretty(value).unwrap_or_default()).and_then(|()| {
        if let Ok(m) = real.metadata() {
            fs::set_permissions(&new, m.permissions())?;
        }
        fs::rename(&new, &real)
    });
    made.inspect_err(|_| drop(fs::remove_file(&new))).map_err(why)
}

fn same(a: &Path, b: &Path) -> bool {
    a.canonicalize().ok().zip(b.canonicalize().ok()).is_some_and(|(a, b)| a == b)
}

/// The value of a line of a desktop file, without quotes.
fn entry(file: &Path, key: &str) -> Option<String> {
    let text = fs::read_to_string(file).ok()?;
    text.lines().find_map(|l| Some(l.strip_prefix(key)?.strip_prefix('=')?.trim().trim_matches('"').to_owned()))
}

pub struct Parts {
    places: Places,
    bus: Option<zbus::blocking::Connection>,
    /// To be done when the program that is in the way has ended.
    later: BTreeMap<Part, Want>,
    /// What went wrong last.
    trouble: BTreeMap<Part, String>,
}

/// One part as it is shown.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Look {
    pub state: State,
    /// It works, but GNOME still runs the version from before an update.
    pub old: bool,
    pub trouble: Option<String>,
}

impl Parts {
    pub fn new(places: Places, bus: Option<zbus::blocking::Connection>) -> Self {
        Self { places, bus, later: BTreeMap::new(), trouble: BTreeMap::new() }
    }

    /// Something waits for another program to end.
    pub fn waits(&self) -> bool {
        !self.later.is_empty()
    }

    /// SteamVR's other overlays.
    pub fn overlays(&self) -> Vec<Overlay> {
        self.places.steamvr().map(|f| overlays::find(&f, STEAMVR_KEY)).unwrap_or_default()
    }

    pub fn set_overlay(&self, key: &str, on: bool) -> Result<(), String> {
        if Part::SteamVr.keeper().is_some_and(|k| !processes(k).is_empty()) {
            return Err("Quit SteamVR first".into());
        }
        overlays::set(&self.places.steamvr().ok_or("Start SteamVR once first")?, key, on)
    }

    pub fn look(&self, part: Part) -> Look {
        let state = if self.later.contains_key(&part) { State::Wait } else { self.state(part) };
        let old = part == Part::Gnome && state == State::On && self.old();
        let mut look = Look { state, old, trouble: self.trouble.get(&part).cloned() };
        if part == Part::Menu {
            if self.later.contains_key(&Part::Envision) {
                look.state = State::Wait;
            }
            look.trouble = look.trouble.or_else(|| self.trouble.get(&Part::Envision).cloned());
        }
        look
    }

    fn state(&self, part: Part) -> State {
        let on = |yes: bool| if yes { State::On } else { State::Off };
        let p = &self.places;
        match part {
            Part::Kde => {
                let [app, service] = self.kde_files();
                match entry(&app, "Exec") {
                    None => State::None,
                    Some(exec) if !same(Path::new(&exec), &p.programs.join("halcyon-kde-bridge")) => State::Broken,
                    Some(_) => on(service.exists()),
                }
            }
            Part::Gnome => self.extension(),
            Part::Menu => {
                let plugin = self.state(Part::Envision);
                let launcher = entry(&p.menu_entry(), "Exec");
                let moved = launcher.as_ref().is_some_and(|exec| !same(Path::new(exec), &p.programs.join("halcyon-launcher")));
                match launcher {
                    _ if moved || plugin == State::Broken => State::Broken,
                    None if plugin == State::None => State::None,
                    // Whether Envision starts it may also be chosen there.
                    Some(_) => on(plugin != State::None),
                    None => State::Off,
                }
            }
            Part::Envision => {
                let Some(exec) = entry(&p.envision_entry(), "Exec") else { return State::None };
                if !same(Path::new(&exec), &p.root.join("tools/halcyon-host-run.sh")) {
                    return State::Broken;
                }
                let list = read(&p.envision_settings());
                on(list.is_some_and(|l| l["xr_plugins"].as_array().is_some_and(|a| a.iter().any(|x| x.as_str().is_some_and(|s| Path::new(s) == p.envision_entry())))))
            }
            Part::SteamVr => {
                let Some(folder) = p.steamvr() else { return State::None };
                let manifest = p.manifest();
                let listed = read(&folder.join("appconfig.json")).is_some_and(|l| l["manifest_paths"].as_array().is_some_and(|a| a.iter().any(|x| x.as_str().is_some_and(|s| Path::new(s) == manifest))));
                let Some(about) = read(&manifest).filter(|_| listed) else { return State::None };
                let program = about["applications"][0]["binary_path_linux"].as_str().unwrap_or_default();
                if !same(Path::new(program), &p.programs.join("halcyon-host")) {
                    return State::Broken;
                }
                on(overlays::starts(&folder, STEAMVR_KEY))
            }
        }
    }

    fn kde_files(&self) -> [PathBuf; 2] {
        [self.places.data.join("applications/org.halcyon.kde-bridge.desktop"), self.places.data.join("dbus-1/services/org.halcyon.Bridge.service")]
    }

    fn extension(&self) -> State {
        let link = self.places.data.join("gnome-shell/extensions").join(UUID);
        let Ok(meta) = link.symlink_metadata() else { return State::None };
        // A copy of it is somebody's own business.
        if meta.is_symlink() && !same(&link, &self.places.root.join("gnome-extension").join(UUID)) {
            return State::Broken;
        }
        let Some(info) = self.info() else {
            return if self.listed() { State::On } else { State::Off };
        };
        let number = |k: &str| info.get(k).and_then(|v| f64::try_from(v).ok());
        match number("state") {
            // The shell looks for new ones only when it starts.
            None => State::Wait,
            Some(s) if s == ACTIVE => State::On,
            Some(s) if FAILED.contains(&s) => State::Wait,
            Some(_) => State::Off,
        }
    }

    /// What the shell knows of the extension; it read that when the user logged in.
    fn info(&self) -> Option<HashMap<String, OwnedValue>> {
        self.shell("GetExtensionInfo")?.body().deserialize().ok()
    }

    /// The shell runs another version than ours. It only loads an extension's code once.
    fn old(&self) -> bool {
        let ours = read(&self.places.root.join("gnome-extension").join(UUID).join("metadata.json"));
        self.info().zip(ours).is_some_and(|(runs, ours)| differs(&runs, &ours))
    }

    fn shell(&self, method: &str) -> Option<zbus::Message> {
        let to = "org.gnome.Shell.Extensions";
        self.bus.as_ref()?.call_method(Some(to), "/org/gnome/Shell/Extensions", Some(to), method, &(UUID,)).ok()
    }

    fn listed(&self) -> bool {
        gnome().is_some_and(|s| s.strv("enabled-extensions").iter().any(|e| e == UUID))
    }

    /// Does it, or notes it for when it can be done. Takes a while.
    pub fn set(&mut self, part: Part, want: Want) {
        let want = if (part, want) == (Part::Menu, Want::Off) { Want::Removed } else { want };
        self.trouble.remove(&part);
        self.later.remove(&part);
        if part == Part::Menu {
            self.trouble.remove(&Part::Envision);
            self.later.remove(&Part::Envision);
        }
        if part.keeper().is_some_and(|k| !processes(k).is_empty()) {
            self.later.insert(part, want);
            return;
        }
        let done = match want {
            Want::Installed => self.install(part),
            Want::On => self.turn(part, true),
            Want::Off => self.turn(part, false),
            Want::Removed => self.run("python3", &["tools/uninstall.py", "--yes", "--only", match part {
                Part::Kde => "kde",
                Part::Gnome => "gnome",
                Part::Envision => "envision",
                Part::SteamVr => "steamvr",
                Part::Menu => "launcher",
            }]),
        };
        if let Err(why) = done {
            log::warn!("{}: {why}", part.name());
            self.trouble.insert(part, why);
        }
        if part == Part::Menu {
            self.follow(want);
        }
    }

    /// Has Envision's list of plugins go with the menu entry, where that makes a difference.
    fn follow(&mut self, want: Want) {
        let (now, used) = (self.state(Part::Envision), self.places.envision_settings().is_file());
        match want {
            Want::Installed | Want::On if used && now == State::Off => self.set(Part::Envision, Want::On),
            Want::Removed if now != State::None => self.set(Part::Envision, Want::Removed),
            _ => {}
        }
    }

    /// Does what has waited, where nothing is in the way any more.
    pub fn catch_up(&mut self) {
        let ready: Vec<_> = self.later.iter().filter(|(p, _)| p.keeper().is_none_or(|k| processes(k).is_empty())).map(|(p, w)| (*p, *w)).collect();
        for (part, want) in ready {
            self.set(part, want);
        }
    }

    fn install(&self, part: Part) -> Result<(), String> {
        match part {
            Part::Kde => self.run("bash", &["tools/install-kde.sh"]),
            Part::Menu => {
                self.run("bash", &["tools/install-launcher.sh"])?;
                self.run("bash", &["tools/install-envision-host-plugin.sh"])
            }
            Part::Gnome => {
                self.run("bash", &["tools/install-extension.sh"])?;
                // For after the next login; a shell that doesn't know it yet can't be asked.
                self.turn(part, true)
            }
            Part::Envision => {
                self.run("bash", &["tools/install-envision-host-plugin.sh"])?;
                self.turn(part, true)
            }
            Part::SteamVr => {
                self.run("python3", &["tools/install-steamvr.py"])?;
                self.turn(part, true)
            }
        }
    }

    fn turn(&self, part: Part, on: bool) -> Result<(), String> {
        let p = &self.places;
        match part {
            // Off, it is removed instead.
            Part::Menu => self.install(part),
            Part::Kde => {
                if on {
                    return self.run("bash", &["tools/install-kde.sh"]);
                }
                // Without this, nothing starts it; it still may use KWin.
                fs::remove_file(&self.kde_files()[1]).map_err(|e| format!("It can't be turned off: {e}"))?;
                if let Some(bus) = &self.bus {
                    let _ = bus.call_method(Some("org.freedesktop.DBus"), "/", Some("org.freedesktop.DBus"), "ReloadConfig", &());
                }
                Ok(())
            }
            Part::Gnome => {
                let done = self.shell(if on { "EnableExtension" } else { "DisableExtension" }).and_then(|m| m.body().deserialize::<bool>().ok());
                if done == Some(true) {
                    return Ok(());
                }
                let s = gnome().ok_or("GNOME's settings were not found")?;
                let set = |key: &str, has: bool| {
                    let mut all: Vec<String> = s.strv(key).iter().map(ToString::to_string).filter(|e| e != UUID).collect();
                    if has {
                        all.push(UUID.into());
                    }
                    s.set_strv(key, all.iter().map(String::as_str).collect::<Vec<_>>())
                };
                set("enabled-extensions", on).and_then(|()| set("disabled-extensions", false)).map_err(|e| e.to_string())?;
                gio::Settings::sync();
                Ok(())
            }
            Part::Envision => {
                let file = p.envision_settings();
                let mut conf = read(&file).filter(Value::is_object).ok_or("Start Envision once first")?;
                let own = p.envision_entry();
                let mut list: Vec<Value> = conf["xr_plugins"].as_array().cloned().unwrap_or_default();
                list.retain(|x| x.as_str().is_none_or(|s| Path::new(s) != own));
                if on {
                    list.push(json!(own));
                }
                conf["xr_plugins"] = list.into();
                write(&file, &conf)
            }
            Part::SteamVr => {
                overlays::set(&p.steamvr().ok_or("Start SteamVR once first")?, STEAMVR_KEY, on)
            }
        }
    }

    /// Its last line says what went wrong.
    fn run(&self, program: &str, args: &[&str]) -> Result<(), String> {
        // The scripts look for the programs in <target>/release.
        let target = self.places.programs.parent().unwrap_or(&self.places.programs);
        let out = Command::new(program).args(args).current_dir(&self.places.root).env("HALCYON_TARGET_DIR", target).stdin(Stdio::null()).output().map_err(|e| format!("{program} can't be started: {e}"))?;
        if out.status.success() {
            return Ok(());
        }
        let said = String::from_utf8_lossy(&out.stderr).into_owned();
        Err(said.lines().rev().find(|l| !l.trim().is_empty()).unwrap_or("That didn't work").trim().to_owned())
    }
}

fn differs(runs: &HashMap<String, OwnedValue>, ours: &Value) -> bool {
    let number = runs.get("version").and_then(|v| f64::try_from(v).ok());
    number.is_some_and(|n| Some(n) != ours["version"].as_f64())
}

fn gnome() -> Option<gio::Settings> {
    // Making one without its schema would end the program.
    gio::SettingsSchemaSource::default()?.lookup("org.gnome.shell", true)?;
    Some(gio::Settings::new("org.gnome.shell"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parts(name: &str) -> Parts {
        let dir = std::env::temp_dir().join(format!("halcyon-parts-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..").canonicalize().unwrap();
        let places = Places { root, programs: dir.join("release"), home: dir.join("home"), data: dir.join("data"), config: dir.join("config") };
        for d in [&places.programs, &places.data.join("applications"), &places.config.join("envision"), &places.config.join("openvr")] {
            fs::create_dir_all(d).unwrap();
        }
        fs::write(places.programs.join("halcyon-host"), "").unwrap();
        Parts::new(places, None)
    }

    /// The launcher tells by the version that GNOME still runs an older extension.
    #[test]
    fn a_changed_extension_has_a_new_version() {
        const LAST: (u64, u64) = (8, 5_303_223_231_358_933_418);
        let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../gnome-extension").join(UUID);
        let mut files: Vec<_> = fs::read_dir(&folder).unwrap().map(|e| e.unwrap().path()).filter(|p| p.extension().is_some_and(|e| e == "js")).collect();
        files.sort();
        // FNV-1a
        let sum = files.iter().flat_map(|f| fs::read(f).unwrap()).fold(0xcbf2_9ce4_8422_2325, |h: u64, b| (h ^ u64::from(b)).wrapping_mul(0x100_0000_01b3));
        let version = read(&folder.join("metadata.json")).unwrap()["version"].as_u64().unwrap();
        assert_eq!((version, sum), LAST, "the extension has changed: raise \"version\" in its metadata.json, then put the left values here");
    }

    #[test]
    fn an_older_extension_is_noticed() {
        let runs = |v: f64| HashMap::from([("version".to_owned(), OwnedValue::from(v))]);
        let ours = json!({"version": 5});
        assert!(differs(&runs(4.0), &ours) && !differs(&runs(5.0), &ours));
        assert!(!differs(&HashMap::new(), &ours), "a shell that doesn't say is left alone");
    }

    #[test]
    fn the_kde_bridge_is_known_on_any_desktop() {
        let p = parts("kde");
        assert_eq!(p.state(Part::Kde), State::None);
        let [app, service] = p.kde_files();
        fs::write(p.places.programs.join("halcyon-kde-bridge"), "").unwrap();
        fs::write(&app, format!("[Desktop Entry]\nExec={}\n", p.places.programs.join("halcyon-kde-bridge").display())).unwrap();
        assert_eq!(p.state(Part::Kde), State::Off);
        fs::create_dir_all(service.parent().unwrap()).unwrap();
        fs::write(&service, "").unwrap();
        assert_eq!(p.state(Part::Kde), State::On);
        p.turn(Part::Kde, false).unwrap();
        assert_eq!(p.state(Part::Kde), State::Off);
        fs::remove_dir_all(p.places.programs.parent().unwrap()).unwrap();
    }

    /// Not through `set`, which would wait for the Envision that may run here.
    #[test]
    fn the_menu_entry_is_both_files() {
        let mut p = parts("menu");
        let bin = p.places.programs.join("halcyon-launcher");
        assert_eq!(p.look(Part::Menu).state, State::None);
        // Not built, it says why.
        p.set(Part::Menu, Want::Installed);
        assert!(p.look(Part::Menu).trouble.is_some_and(|t| t.contains("not built")));
        let (menu, plugin) = (p.places.menu_entry(), p.places.envision_entry());
        let to = |file: &Path, exec: &Path| fs::write(file, format!("[Desktop Entry]\nExec=\"{}\"\nName=x\n", exec.display())).unwrap();
        let run = p.places.root.join("tools/halcyon-host-run.sh");
        fs::write(&bin, "").unwrap();
        // Only one of them is not all of it.
        to(&menu, &bin);
        assert_eq!(p.state(Part::Menu), State::Off);
        to(&plugin, &run);
        assert_eq!(p.state(Part::Menu), State::On);
        for moved in [&menu, &plugin] {
            to(&menu, &bin);
            to(&plugin, &run);
            to(moved, Path::new("/moved/x"));
            assert_eq!(p.state(Part::Menu), State::Broken);
        }
        fs::remove_file(&menu).unwrap();
        to(&plugin, &run);
        assert_eq!(p.state(Part::Menu), State::Off);
        // What waits for Envision is shown here.
        p.later.insert(Part::Envision, Want::Off);
        assert_eq!(p.look(Part::Menu).state, State::Wait);
        fs::remove_dir_all(p.places.programs.parent().unwrap()).unwrap();
    }

    /// With the real scripts. HOME has to be an empty folder, XDG_DATA_HOME and XDG_CONFIG_HOME must
    /// not be set, and no Envision may be seen: `unshare --user --map-current-user --pid --fork --mount-proc`
    #[test]
    #[ignore = "it installs into HOME"]
    fn the_menu_entry_for_real() {
        let home = PathBuf::from(std::env::var_os("HOME").unwrap());
        assert!(fs::read_dir(&home).unwrap().next().is_none(), "HOME is not empty");
        assert!(std::env::var_os("XDG_DATA_HOME").is_none() && std::env::var_os("XDG_CONFIG_HOME").is_none());
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..").canonicalize().unwrap();
        let programs = home.join("target/release");
        fs::create_dir_all(&programs).unwrap();
        let bin = programs.join("halcyon-launcher");
        fs::write(&bin, "").unwrap();
        fs::set_permissions(&bin, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
        let mut p = Parts::new(Places { root, programs, home: home.clone(), data: home.join(".local/share"), config: home.join(".config") }, None);
        let look = |p: &Parts| { let l = p.look(Part::Menu); assert_eq!(l.trouble, None); l.state };
        // Without Envision, too.
        for (want, state) in [(Want::On, State::On), (Want::Off, State::None)] {
            p.set(Part::Menu, want);
            assert_eq!(look(&p), state);
        }
        let list = p.places.envision_settings();
        write(&list, &json!({"xr_plugins": ["/other.desktop"]})).unwrap();
        let count = || read(&list).unwrap()["xr_plugins"].as_array().unwrap().len();
        for (want, n) in [(Want::On, 2), (Want::Off, 1)] {
            p.set(Part::Menu, want);
            assert_eq!(count(), n, "{want:?}");
        }
        assert!(!p.places.menu_entry().exists() && !p.places.envision_entry().exists());
        // While Envision runs, its list waits.
        let sleep = home.join("envision");
        fs::copy("/usr/bin/sleep", &sleep).unwrap();
        let mut envision = Command::new(&sleep).arg("60").spawn().unwrap();
        while processes("envision").is_empty() {
            std::thread::yield_now();
        }
        p.set(Part::Menu, Want::On);
        assert!((count(), look(&p)) == (1, State::Wait) && p.places.menu_entry().exists() && p.places.envision_entry().exists());
        envision.kill().unwrap();
        envision.wait().unwrap();
        p.catch_up();
        assert_eq!((count(), look(&p)), (2, State::On));
        // The user has turned it off in Envision, and here afterwards.
        p.turn(Part::Envision, false).unwrap();
        assert_eq!(look(&p), State::On);
        p.set(Part::Menu, Want::Off);
        assert_eq!((count(), look(&p)), (1, State::None));
    }

    #[test]
    fn envision_keeps_its_other_plugins() {
        let p = parts("envision");
        assert_eq!(p.state(Part::Envision), State::None);
        let entry = p.places.envision_entry();
        fs::write(&entry, "[Desktop Entry]\nExec=\"/moved/tools/halcyon-host-run.sh\"\n").unwrap();
        assert_eq!(p.state(Part::Envision), State::Broken);
        fs::write(&entry, format!("[Desktop Entry]\nExec=\"{}/tools/halcyon-host-run.sh\"\n", p.places.root.display())).unwrap();
        assert_eq!(p.state(Part::Envision), State::Off);
        assert!(p.turn(Part::Envision, true).is_err(), "Envision has no settings yet");
        let file = p.places.config.join("envision/envision.json");
        fs::write(&file, r#"{"z":1,"xr_plugins":["/other.desktop"],"a":{"y":2,"b":3}}"#).unwrap();
        p.turn(Part::Envision, true).unwrap();
        assert_eq!(p.state(Part::Envision), State::On);
        p.turn(Part::Envision, false).unwrap();
        assert_eq!(p.state(Part::Envision), State::Off);
        let left: String = fs::read_to_string(&file).unwrap().split_whitespace().collect();
        assert_eq!(left, r#"{"z":1,"xr_plugins":["/other.desktop"],"a":{"y":2,"b":3}}"#);
        fs::remove_dir_all(p.places.programs.parent().unwrap()).unwrap();
    }

    #[test]
    fn steamvr_starts_it_only_when_that_is_on() {
        let p = parts("steamvr");
        assert_eq!(p.state(Part::SteamVr), State::None);
        let steam = p.places.config.join("steam");
        fs::create_dir_all(&steam).unwrap();
        write(&p.places.config.join("openvr/openvrpaths.vrpath"), &json!({"config": [steam]})).unwrap();
        write(&steam.join("appconfig.json"), &json!({"manifest_paths": [p.places.manifest()]})).unwrap();
        let about = |exe: &Path| write(&p.places.manifest(), &json!({"applications": [{"binary_path_linux": exe}]})).unwrap();
        about(Path::new("/moved/halcyon-host"));
        assert_eq!(p.state(Part::SteamVr), State::Broken);
        about(&p.places.programs.join("halcyon-host"));
        assert_eq!(p.state(Part::SteamVr), State::Off);
        for (on, state) in [(true, State::On), (false, State::Off)] {
            p.turn(Part::SteamVr, on).unwrap();
            assert_eq!(p.state(Part::SteamVr), state);
        }
        fs::remove_dir_all(p.places.programs.parent().unwrap()).unwrap();
    }
}
