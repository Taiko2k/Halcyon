//! Starting and ending VR itself: Monado, WiVRn or SteamVR, and the plugins with it. While Monado runs, the
//! user's OpenXR and OpenVR settings lead to it; afterwards they are put back as they were, also
//! when the launcher itself has ended in between: what was changed is noted in a file.

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::fs;
use std::os::unix::fs::symlink;
use std::os::unix::process::CommandExt;
use std::path::{Component, Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use crate::config::{Config, LIGHTHOUSE, OpenVr, Runtime};
use crate::parts::{Places, base, processes, read, write};
use crate::plugins::Plugin;

/// It looks for devices first, for as long as the user has set, and then a while more.
const STARTS: Duration = Duration::from_secs(60);
/// Steam may have to start, too.
const STEAM: Duration = Duration::from_secs(120);
/// WiVRn is ready when the headset has connected: the user puts it on and opens WiVRn there.
const HEADSET: Duration = Duration::from_secs(300);
/// It puts devices to sleep.
const ENDS: Duration = Duration::from_secs(15);
const PLUGIN_ENDS: Duration = Duration::from_secs(5);
const STEAMVR: &str = "250820";
const PRINT: &str = "XRT_COMPOSITOR_PRINT_MODES";

/// The runtime that is up, the one that Halcyon would choose first.
pub fn running() -> Option<Runtime> {
    let up = |name| !processes(name).is_empty();
    if up("monado-service") {
        Some(Runtime::Monado)
    } else if up("wivrn-server") {
        Some(Runtime::Wivrn)
    } else {
        up("vrserver").then_some(Runtime::SteamVr)
    }
}

/// Where Monado is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Monado {
    pub service: PathBuf,
    /// Tells programs where its OpenXR library is.
    pub manifest: PathBuf,
}

/// The system's, else one that Envision has built.
pub fn monado(data: &Path) -> Option<Monado> {
    let path = std::env::var_os("PATH").unwrap_or_default();
    let mut places: Vec<_> = std::env::split_paths(&path).collect();
    places.extend(["/usr/local/bin", "/usr/bin"].map(PathBuf::from));
    let mut built: Vec<_> = fs::read_dir(data.join("envision/prefixes")).into_iter().flatten().flatten().map(|e| e.path().join("bin")).collect();
    built.sort();
    places.extend(built);
    places.iter().find_map(|bin| {
        let service = bin.join("monado-service");
        let prefix = bin.parent()?;
        let manifest = [prefix, Path::new("/usr/local"), Path::new("/usr")].iter().map(|p| p.join("share/openxr/1/openxr_monado.json")).find(|m| m.is_file())?;
        service.is_file().then_some(Monado { service, manifest })
    })
}

/// Where WiVRn's server is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Wivrn {
    pub server: PathBuf,
    pub manifest: PathBuf,
}

/// The system's.
pub fn wivrn() -> Option<Wivrn> {
    let path = std::env::var_os("PATH").unwrap_or_default();
    let mut places: Vec<_> = std::env::split_paths(&path).collect();
    places.extend(["/usr/local/bin", "/usr/bin"].map(PathBuf::from));
    places.iter().find_map(|bin| {
        let server = bin.join("wivrn-server");
        let prefix = bin.parent()?;
        let manifest = [prefix, Path::new("/usr/local"), Path::new("/usr")].iter().map(|p| p.join("share/openxr/1/openxr_wivrn.json")).find(|m| m.is_file())?;
        server.is_file().then_some(Wivrn { server, manifest })
    })
}

/// The folder of xrizer or OpenComposite.
pub fn openvr(which: OpenVr, data: &Path) -> Option<PathBuf> {
    let names: &[&str] = match which {
        OpenVr::Xrizer => &["xrizer"],
        OpenVr::OpenComposite => &["opencomposite", "OpenComposite"],
    };
    let own = [data.to_path_buf(), data.join("envision")];
    let all = ["/opt", "/usr/local/lib", "/usr/lib", "/usr/local/share", "/usr/share"].map(PathBuf::from).into_iter().chain(own);
    all.flat_map(|d| names.iter().map(move |n| d.join(n))).find(|d| d.join("bin/linux64/vrclient.so").is_file() || d.join("bin/vrclient.so").is_file())
}

/// The one that is chosen; without a choice, one that is there.
pub fn chosen(config: &Config, there: [bool; 2]) -> OpenVr {
    config.openvr.unwrap_or(if there == [false, true] { OpenVr::OpenComposite } else { OpenVr::Xrizer })
}

/// Where Steam is. Its own links in the home folder lead to it, wherever a distribution puts it.
/// Not the Flatpak's: neither Monado nor Halcyon can use a SteamVR in there.
pub fn steam(home: &Path, data: &Path) -> Vec<PathBuf> {
    let all = [home.join(".steam/root"), home.join(".steam/steam"), data.join("Steam")];
    let mut found: Vec<PathBuf> = Vec::new();
    for real in all.iter().filter_map(|p| p.canonicalize().ok()).filter(|p| p.join("steamapps").is_dir()) {
        if !found.contains(&real) {
            found.push(real);
        }
    }
    found
}

/// SteamVR is installed in one of Steam's libraries.
pub fn steamvr(home: &Path, data: &Path) -> bool {
    steam(home, data).into_iter().any(|steam| {
        let list = fs::read_to_string(steam.join("steamapps/libraryfolders.vdf")).unwrap_or_default();
        let others = list.lines().filter_map(|l| Some(PathBuf::from(l.trim().strip_prefix("\"path\"")?.trim().trim_matches('"'))));
        std::iter::once(steam).chain(others).any(|l| l.join("steamapps/common/SteamVR/bin/linux64/vrserver").is_file())
    })
}

/// A process, and when it started: its number alone may be another's later.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Proc {
    pid: i32,
    start: u64,
}

impl Proc {
    fn of(pid: i32) -> Option<Self> {
        let stat = fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
        // The name before may have spaces and brackets.
        let mut rest = stat.rsplit_once(") ")?.1.split(' ');
        if matches!(rest.next()?, "Z" | "X") {
            return None;
        }
        Some(Self { pid, start: rest.nth(18)?.parse().ok()? })
    }

    fn lives(self) -> bool {
        Self::of(self.pid) == Some(self)
    }

    /// With all that it has started, if `group`. It is asked first.
    fn end(self, group: bool, wait: Duration) {
        if !self.lives() {
            return;
        }
        let to = if group { -self.pid } else { self.pid };
        unsafe { libc::kill(to, libc::SIGTERM) };
        let end = Instant::now() + wait;
        while self.lives() {
            if Instant::now() > end {
                log::warn!("{} doesn't end by itself", self.pid);
                unsafe { libc::kill(to, libc::SIGKILL) };
                return;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    fn to_json(self) -> Value {
        json!([self.pid, self.start])
    }

    fn from_json(v: &Value) -> Option<Self> {
        Some(Self { pid: v[0].as_i64()?.try_into().ok().filter(|p| *p > 1)?, start: v[1].as_u64()? })
    }
}

/// Somebody waits at the socket, though that may be systemd.
fn listened(socket: &Path) -> bool {
    let all = fs::read_to_string("/proc/net/unix").unwrap_or_default();
    all.lines().any(|l| l.split_whitespace().last().is_some_and(|p| Path::new(p) == socket))
}

/// Another program with the same command, such as one that Envision has started.
fn same_command(run: &[OsString]) -> bool {
    use std::os::unix::ffi::OsStrExt;
    let all = fs::read_dir("/proc").into_iter().flatten().flatten().filter(|e| e.file_name().to_str().is_some_and(|n| n.parse::<i32>().is_ok()));
    all.filter_map(|e| fs::read(e.path().join("cmdline")).ok()).any(|c| {
        let mut words: Vec<_> = c.split(|b| *b == 0).collect();
        words.pop();
        let is = |w: &[&[u8]]| w.len() == run.len() && w.iter().zip(run).all(|(a, b)| *a == b.as_bytes());
        // A script has its shell before it.
        is(&words) || (words.len() > 1 && is(&words[1..]))
    })
}

/// Replaces it, or the link that it is. Never half of it.
fn replace(file: &Path, make: impl Fn(&Path) -> std::io::Result<()>) -> Result<(), String> {
    let new = file.with_file_name(format!(".halcyon-{}", std::process::id()));
    let done = file.parent().map_or(Ok(()), fs::create_dir_all).and_then(|()| make(&new)).and_then(|()| fs::rename(&new, file));
    done.inspect_err(|_| drop(fs::remove_file(&new))).map_err(|e| format!("{} can't be written: {e}", file.file_name().unwrap_or_default().to_string_lossy()))
}

/// Without `..`, which would mean something else where the file is copied to.
fn plain(path: &Path) -> PathBuf {
    path.components().fold(PathBuf::new(), |mut all, c| {
        if c == Component::ParentDir { let _ = all.pop(); } else { all.push(c) }
        all
    })
}

/// Monado's manifest, so that it can be anywhere.
fn manifest(file: &Path) -> Option<String> {
    let mut v = read(file)?;
    let folder = file.parent()?;
    let about = v["runtime"].as_object_mut()?;
    for key in ["library_path", "MND_libmonado_path"] {
        // Only a name is looked for among the system's libraries.
        if let Some(p) = about.get(key).and_then(Value::as_str).filter(|p| p.contains('/')).map(|p| plain(&folder.join(p))) {
            about.insert(key.into(), json!(p));
        }
    }
    serde_json::to_string_pretty(&v).ok()
}

/// The display modes that Monado has listed: `| 0 | 5088x2544@75.00`.
fn modes(log: &str) -> Vec<String> {
    let one = |l: &str| {
        let (_, l) = l.split_once("| ")?;
        let (number, mode) = l.split_once('|')?;
        number.trim().parse::<u32>().ok()?;
        let (size, rate) = mode.trim().split_once('@')?;
        let (w, h) = size.split_once('x')?;
        let rate: f64 = rate.trim().parse().ok()?;
        Some(format!("{}×{}, {rate:.0} Hz", w.parse::<u32>().ok()?, h.parse::<u32>().ok()?))
    };
    log.lines().filter_map(one).collect()
}

pub struct Session {
    home: PathBuf,
    data: PathBuf,
    config: PathBuf,
    state: PathBuf,
    /// Monado's.
    socket: PathBuf,
    /// What was changed and started; kept in a file.
    note: Value,
}

/// VR that was started here.
#[derive(Clone, Debug, PartialEq)]
pub struct Started {
    pub runtime: Runtime,
    pub with: BTreeMap<String, String>,
}

/// The user doesn't want to wait for it any longer.
pub static STOP: AtomicBool = AtomicBool::new(false);
/// Why it did not start then. Nothing to tell.
pub const STOPPED: &str = "";

impl Session {
    pub fn new(places: &Places) -> Self {
        let run = PathBuf::from(std::env::var_os("XDG_RUNTIME_DIR").unwrap_or_else(|| "/tmp".into()));
        Self::at(places.home.clone(), places.data.clone(), places.config.clone(), base("XDG_STATE_HOME", ".local/state").join("halcyon"), run.join("monado_comp_ipc"))
    }

    fn at(home: PathBuf, data: PathBuf, config: PathBuf, state: PathBuf, socket: PathBuf) -> Self {
        let note = read(&state.join("launcher.json")).filter(Value::is_object).unwrap_or_else(|| json!({}));
        Self { home, data, config, state, socket, note }
    }

    fn keep(&self) -> Result<(), String> {
        write(&self.state.join("launcher.json"), &self.note)
    }

    pub fn log(&self) -> PathBuf {
        self.log_of(self.runtime())
    }

    fn log_of(&self, runtime: Runtime) -> PathBuf {
        self.state.join(if runtime == Runtime::Wivrn { "wivrn.log" } else { "monado.log" })
    }

    /// Where WiVRn waits for OpenXR programs once a headset has connected.
    fn wivrn_socket(&self) -> PathBuf {
        self.socket.with_file_name("wivrn/comp_ipc")
    }

    fn main(&self) -> Option<Proc> {
        Proc::from_json(&self.note["process"])
    }

    pub fn started(&self) -> Option<Started> {
        self.main().filter(|p| p.lives())?;
        Some(Started {
            runtime: self.runtime(),
            with: serde_json::from_value(self.note["environment"].clone()).unwrap_or_default(),
        })
    }

    pub fn modes(&self) -> Vec<String> {
        serde_json::from_value(self.note["modes"].clone()).unwrap_or_default()
    }

    /// The headset that runs. Another one has other display modes.
    pub fn headset(&mut self, name: &str) {
        if self.note["headset"] != name {
            let before = !self.note["headset"].is_null();
            self.note["headset"] = name.into();
            if before {
                self.note["modes"] = json!([]);
            }
            let _ = self.keep();
        }
    }

    /// It was started here and has ended by itself. What is left of it goes, too.
    pub fn tidy(&mut self, after: &[Plugin]) -> Option<Runtime> {
        let gone = self.main().is_some_and(|p| !p.lives()).then(|| self.runtime());
        if gone.is_some() {
            self.stop(after);
        } else if self.main().is_none() && self.changed() {
            self.stop(&[]);
        }
        gone
    }

    /// What was started here last.
    pub fn runtime(&self) -> Runtime {
        Runtime::ALL.into_iter().find(|r| self.note["runtime"] == r.name()).unwrap_or_default()
    }

    fn changed(&self) -> bool {
        !self.note["openxr"].is_null() || !self.note["openvr"].is_null()
    }

    fn openxr_file(&self) -> PathBuf {
        self.config.join("openxr/1/active_runtime.json")
    }

    fn openvr_file(&self) -> PathBuf {
        self.config.join("openvr/openvrpaths.vrpath")
    }

    fn point_openxr(&mut self, runtime: Runtime, to: &Path) -> Result<(), String> {
        let file = self.openxr_file();
        let ours = manifest(to).ok_or_else(|| format!("{}'s OpenXR manifest can't be read", runtime.name()))?;
        let before = match (fs::read_link(&file), fs::read_to_string(&file)) {
            (Ok(to), _) => json!({"link": to}),
            (_, Ok(text)) => json!({"text": text}),
            _ if file.symlink_metadata().is_ok() => return Err("active_runtime.json can't be read".into()),
            _ => json!({}),
        };
        self.note["openxr"] = json!({"before": before, "ours": ours});
        self.keep()?;
        replace(&file, |f| fs::write(f, &ours))
    }

    /// Other things in that file are SteamVR's, and stay.
    pub fn point_openvr(&mut self, to: Option<&Path>) -> Result<(), String> {
        self.restore_openvr();
        let (Some(to), file) = (to, self.openvr_file()) else { return Ok(()) };
        let there = file.exists();
        let mut all = if there { read(&file).filter(Value::is_object).ok_or("openvrpaths.vrpath can't be read")? } else { json!({"jsonid": "vrpathreg", "version": 1}) };
        self.note["openvr"] = json!({"there": there, "before": all["runtime"], "ours": to});
        self.keep()?;
        all["runtime"] = json!([to]);
        write(&file, &all)
    }

    fn restore_openvr(&mut self) {
        let note = self.note["openvr"].take();
        let file = self.openvr_file();
        // If somebody else has changed it since, it is theirs.
        let Some(mut all) = read(&file).filter(|v| !note.is_null() && v["runtime"][0] == note["ours"]) else { return };
        let done = if note["there"] != true {
            fs::remove_file(&file).map_err(|e| e.to_string())
        } else {
            match &note["before"] {
                Value::Null => drop(all.as_object_mut().map(|o| o.shift_remove("runtime"))),
                before => all["runtime"] = before.clone(),
            }
            write(&file, &all)
        };
        if let Err(e) = done {
            log::warn!("the OpenVR setting can't be put back: {e}");
        }
    }

    fn restore(&mut self) {
        self.restore_openvr();
        let note = self.note["openxr"].take();
        let file = self.openxr_file();
        let ours = fs::read_to_string(&file).is_ok_and(|t| note["ours"] == t) && fs::read_link(&file).is_err();
        if ours {
            let before = &note["before"];
            let done = if let Some(to) = before["link"].as_str() {
                replace(&file, |f| symlink(to, f))
            } else if let Some(text) = before["text"].as_str() {
                replace(&file, |f| fs::write(f, text))
            } else {
                fs::remove_file(&file).map_err(|e| e.to_string())
            };
            if let Err(e) = done {
                log::warn!("the OpenXR setting can't be put back: {e}");
            }
        }
    }

    /// Returns when it runs. `child`: gets what is to be waited for.
    pub fn launch(&mut self, config: &Config, child: impl Fn(Child)) -> Result<(), String> {
        if running().is_some() {
            return Err("VR is running already".into());
        }
        self.stop(&[]);
        let done = match config.runtime {
            Runtime::Monado => self.launch_monado(config, child),
            Runtime::Wivrn => self.launch_wivrn(config, child),
            Runtime::SteamVr => self.launch_steamvr(child),
        };
        if done.is_err() {
            self.stop(&[]);
        }
        done
    }

    fn launch_monado(&mut self, config: &Config, child: impl Fn(Child)) -> Result<(), String> {
        let monado = monado(&self.data).ok_or("Monado isn't installed")?;
        if listened(&self.socket) {
            return Err("Another program has Monado's socket, perhaps systemd's monado.socket".into());
        }
        // Left by one that has crashed, it would keep the new one from starting.
        let _ = fs::remove_file(&self.socket);
        let there = OpenVr::ALL.map(|o| openvr(o, &self.data));
        let which = chosen(config, [there[0].is_some(), there[1].is_some()]);
        self.point_openxr(Runtime::Monado, &monado.manifest)?;
        self.point_openvr(there[OpenVr::ALL.iter().position(|o| *o == which).unwrap_or(0)].as_deref())?;

        let with = config.environment();
        let mut c = Command::new(&monado.service);
        // Without a terminal, it would end at once.
        c.env("XRT_NO_STDIN", "true").env(PRINT, "true").env_remove("GSK_RENDERER");
        if self.modes().is_empty() {
            // Only then it lists them.
            c.env("XRT_LOG", "info");
        }
        if steamvr(&self.home, &self.data) {
            // The user's own setting comes after it.
            c.env(LIGHTHOUSE, "true");
        }
        c.envs(&with);
        let started = self.spawn(&mut c, &self.log()).map_err(|e| format!("Monado can't be started: {e}"))?;
        let process = Proc::of(started.id() as i32);
        self.note["process"] = process.map_or(Value::Null, Proc::to_json);
        self.note["runtime"] = Runtime::Monado.name().into();
        self.note["environment"] = json!(with);
        child(started);
        self.keep()?;
        let end = Instant::now() + STARTS;
        while !listened(&self.socket) {
            if !process.is_some_and(Proc::lives) {
                return Err(self.why());
            }
            if STOP.load(Ordering::SeqCst) {
                return Err(STOPPED.into());
            }
            if Instant::now() > end {
                return Err(format!("Monado doesn't get ready\nLog: {}", self.log().display()));
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        Ok(())
    }

    fn launch_wivrn(&mut self, config: &Config, child: impl Fn(Child)) -> Result<(), String> {
        let wivrn = wivrn().ok_or("WiVRn isn't installed")?;
        let socket = self.wivrn_socket();
        if listened(&socket) {
            return Err("Another WiVRn runs already, perhaps systemd's wivrn.service".into());
        }
        let there = OpenVr::ALL.map(|o| openvr(o, &self.data));
        let which = chosen(config, [there[0].is_some(), there[1].is_some()]);
        // The launcher sets it, and puts it back afterwards, so WiVRn must leave it alone.
        self.point_openxr(Runtime::Wivrn, &wivrn.manifest)?;
        self.point_openvr(there[OpenVr::ALL.iter().position(|o| *o == which).unwrap_or(0)].as_deref())?;

        let mut c = Command::new(&wivrn.server);
        c.arg("--no-manage-active-runtime").env_remove("GSK_RENDERER");
        self.note["runtime"] = Runtime::Wivrn.name().into();
        let started = self.spawn(&mut c, &self.log()).map_err(|e| format!("WiVRn can't be started: {e}"))?;
        let process = Proc::of(started.id() as i32);
        self.note["process"] = process.map_or(Value::Null, Proc::to_json);
        child(started);
        self.keep()?;
        let end = Instant::now() + HEADSET;
        while !listened(&socket) {
            if !process.is_some_and(Proc::lives) {
                return Err(self.why());
            }
            if STOP.load(Ordering::SeqCst) {
                return Err(STOPPED.into());
            }
            if Instant::now() > end {
                return Err(format!("No headset has connected to WiVRn. Open WiVRn on the headset and choose this computer.\nLog: {}", self.log().display()));
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        Ok(())
    }

    /// Looks for the display modes once more; they come a little after the start.
    pub fn learn(&mut self) {
        if self.modes().is_empty() && self.main().is_some() {
            let all = modes(&String::from_utf8_lossy(&fs::read(self.log()).unwrap_or_default()));
            if !all.is_empty() {
                self.note["modes"] = json!(all);
                let _ = self.keep();
            }
        }
    }

    fn launch_steamvr(&mut self, child: impl Fn(Child)) -> Result<(), String> {
        if !steamvr(&self.home, &self.data) {
            return Err("SteamVR isn't installed".into());
        }
        let mut c = Command::new("steam");
        c.args(["-applaunch", STEAMVR]).env_remove("GSK_RENDERER").process_group(0).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
        child(c.spawn().map_err(|e| format!("Steam can't be started: {e}"))?);
        let end = Instant::now() + STEAM;
        let server = loop {
            if let Some(p) = processes("vrserver").first().and_then(|p| Proc::of(*p)) {
                break p;
            }
            if STOP.load(Ordering::SeqCst) {
                return Err(STOPPED.into());
            }
            if Instant::now() > end {
                return Err("SteamVR didn't start".into());
            }
            std::thread::sleep(Duration::from_millis(250));
        };
        self.note["process"] = server.to_json();
        self.note["runtime"] = Runtime::SteamVr.name().into();
        self.note["environment"] = json!({});
        self.keep()
    }

    /// In a group of its own, so that it doesn't end with us.
    fn spawn(&self, c: &mut Command, log: &Path) -> std::io::Result<Child> {
        fs::create_dir_all(&self.state)?;
        let to = fs::File::create(log)?;
        c.process_group(0).stdin(Stdio::null()).stdout(to.try_clone()?).stderr(to).spawn()
    }

    /// Why Monado or WiVRn has ended, for the user.
    pub fn why(&self) -> String {
        self.why_of(self.runtime())
    }

    /// The same, after what was noted about it is gone.
    pub fn why_of(&self, runtime: Runtime) -> String {
        let (name, file) = (runtime.name(), self.log_of(runtime));
        let log = fs::read(&file).unwrap_or_default();
        let log = String::from_utf8_lossy(&log);
        let said = log.lines().rev().find_map(|l| Some(l.trim_start().strip_prefix("ERROR")?.trim())).filter(|l| !l.is_empty());
        let what = said.map_or(format!("{name} stopped unexpectedly"), |l| format!("{name} stopped: {}", l.chars().take(200).collect::<String>()));
        format!("{what}\nLog: {}", file.display())
    }

    pub fn start_plugin(&mut self, plugin: &Plugin, child: impl Fn(Child)) -> Result<(), String> {
        let ours = Proc::from_json(&self.note["plugins"][&plugin.id]).is_some_and(Proc::lives);
        if ours || same_command(&plugin.run) {
            return Ok(());
        }
        let mut c = Command::new(&plugin.run[0]);
        c.args(&plugin.run[1..]).env_remove("GSK_RENDERER");
        let log = self.state.join(format!("plugin-{}.log", plugin.id.trim_end_matches(".desktop")));
        let started = self.spawn(&mut c, &log).map_err(|e| format!("It can't be started: {e}"))?;
        if !self.note["plugins"].is_object() {
            self.note["plugins"] = json!({});
        }
        self.note["plugins"][&plugin.id] = Proc::of(started.id() as i32).map_or(Value::Null, Proc::to_json);
        child(started);
        self.keep()
    }

    /// Only if it was started here.
    pub fn stop_plugin(&mut self, id: &str) {
        let of = self.note["plugins"].as_object_mut().and_then(|p| p.shift_remove(id));
        if let Some(p) = of.and_then(|v| Proc::from_json(&v)) {
            p.end(true, PLUGIN_ENDS);
            let _ = self.keep();
        }
    }

    /// Ends what was started here, and puts back what was changed. `after`: start then.
    pub fn stop(&mut self, after: &[Plugin]) {
        let ids: Vec<String> = self.note["plugins"].as_object().into_iter().flatten().map(|(k, _)| k.clone()).collect();
        ids.iter().for_each(|id| self.stop_plugin(id));
        let main = self.main();
        if let Some(p) = main {
            if self.runtime() == Runtime::SteamVr {
                // Its window ends all of it in order.
                for m in processes("vrmonitor").into_iter().filter_map(Proc::of) {
                    m.end(false, ENDS);
                }
            }
            // WiVRn serves each headset connection from a process of its own.
            p.end(self.runtime() == Runtime::Wivrn, ENDS);
        }
        if main.is_none() && !self.changed() {
            return;
        }
        self.restore();
        for key in ["process", "runtime", "environment", "plugins", "openxr", "openvr"] {
            self.note.as_object_mut().map(|o| o.shift_remove(key));
        }
        if let Err(e) = self.keep() {
            log::warn!("{e}");
        }
        for p in after {
            let mut c = Command::new(&p.run[0]);
            c.args(&p.run[1..]).env_remove("GSK_RENDERER").process_group(0).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
            match c.spawn() {
                Ok(mut c) => drop(std::thread::spawn(move || c.wait())),
                Err(e) => log::warn!("{} can't be started: {e}", p.name),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn session(name: &str) -> (PathBuf, Session) {
        let dir = std::env::temp_dir().join(format!("halcyon-runtime-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("config/openvr")).unwrap();
        let s = again(&dir);
        (dir, s)
    }

    fn again(dir: &Path) -> Session {
        Session::at(dir.join("home"), dir.join("data"), dir.join("config"), dir.join("state"), dir.join("socket"))
    }

    fn a_monado(dir: &Path) -> Monado {
        let file = dir.join("usr/share/openxr/1/openxr_monado.json");
        write(&file, &json!({"runtime": {"name": "Monado", "library_path": "../../../lib/libopenxr_monado.so"}})).unwrap();
        Monado { service: "none".into(), manifest: file }
    }

    #[test]
    fn openxr_is_put_back_as_it_was() {
        let (dir, mut s) = session("openxr");
        let (m, file) = (a_monado(&dir), s.openxr_file());
        // There was none.
        s.point_openxr(Runtime::Monado, &m.manifest).unwrap();
        assert_eq!(read(&file).unwrap()["runtime"]["library_path"], json!(dir.join("usr/lib/libopenxr_monado.so")));
        s.stop(&[]);
        assert!(!file.exists());
        // A link stays a link, and what it leads to stays as it is, also over a crash.
        fs::write(dir.join("other.json"), "other").unwrap();
        symlink(dir.join("other.json"), &file).unwrap();
        s.point_openxr(Runtime::Monado, &m.manifest).unwrap();
        assert!(fs::read_link(&file).is_err());
        let mut s = again(&dir);
        assert_eq!(s.tidy(&[]), None, "nothing of ours has ended");
        assert_eq!(fs::read_link(&file).unwrap(), dir.join("other.json"));
        assert_eq!(fs::read_to_string(&file).unwrap(), "other");
        // What somebody else has written since is theirs.
        s.point_openxr(Runtime::Monado, &m.manifest).unwrap();
        fs::write(&file, "theirs").unwrap();
        s.stop(&[]);
        assert_eq!(fs::read_to_string(&file).unwrap(), "theirs");
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn openvr_keeps_the_rest_of_its_file() {
        let (dir, mut s) = session("openvr");
        let file = s.openvr_file();
        let text = r#"{"config":["/c"],"runtime":["/steamvr"],"version":1}"#;
        fs::write(&file, text).unwrap();
        s.point_openvr(Some(Path::new("/opt/xrizer"))).unwrap();
        // The other one, while it runs: SteamVR is still what was before.
        s.point_openvr(Some(Path::new("/opt/opencomposite"))).unwrap();
        assert_eq!(read(&file).unwrap(), json!({"config": ["/c"], "runtime": ["/opt/opencomposite"], "version": 1}));
        s.stop(&[]);
        assert_eq!(fs::read_to_string(&file).unwrap().split_whitespace().collect::<String>(), text);
        fs::remove_file(&file).unwrap();
        s.point_openvr(Some(Path::new("/opt/xrizer"))).unwrap();
        s.stop(&[]);
        assert!(!file.exists());
        fs::write(&file, "broken").unwrap();
        assert!(s.point_openvr(Some(Path::new("/opt/xrizer"))).is_err());
        assert_eq!(fs::read_to_string(&file).unwrap(), "broken");
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn plugins_end_with_what_they_started() {
        let (dir, mut s) = session("plugins");
        let run = ["sh", "-c", "sleep 61.5 & wait"].map(OsString::from).to_vec();
        let p = Plugin { id: "p.desktop".into(), name: "p".into(), about: String::new(), icon: String::new(), run: run.clone(), after: false, there: true };
        s.start_plugin(&p, |mut c| drop(std::thread::spawn(move || c.wait()))).unwrap();
        assert!(same_command(&run));
        // The launcher was started again in between.
        let mut s = again(&dir);
        std::thread::sleep(Duration::from_millis(200));
        s.stop_plugin("p.desktop");
        let end = Instant::now() + Duration::from_secs(5);
        while same_command(&run) || same_command(&["sleep", "61.5"].map(OsString::from)) {
            assert!(Instant::now() < end, "it still runs");
            std::thread::sleep(Duration::from_millis(20));
        }
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_number_that_is_used_again_is_another_process() {
        let me = Proc::of(std::process::id() as i32).unwrap();
        assert!(me.lives());
        assert_eq!(Proc::from_json(&me.to_json()), Some(me));
        assert!(!Proc { start: me.start + 1, ..me }.lives());
        assert_eq!(Proc::from_json(&json!([-1, 5])), None, "that would be everything");
    }

    #[test]
    fn reads_the_display_modes() {
        let log = " INFO [print_modes] Available Vk modes for direct mode\n INFO [print_modes] |  0 | 5088x2544@75.00\n INFO [print_modes] |  1 | 3840x1920@90.02\nx | y | z\n";
        assert_eq!(modes(log), ["5088×2544, 75 Hz", "3840×1920, 90 Hz"]);
    }

    #[test]
    fn finds_steamvr_wherever_steam_is() {
        let (dir, _) = session("steam");
        let (home, data) = (dir.join("home"), dir.join("data"));
        let install = |library: &Path| {
            let bin = library.join("steamapps/common/SteamVR/bin/linux64");
            fs::create_dir_all(&bin).unwrap();
            fs::write(bin.join("vrserver"), "").unwrap();
        };
        assert!(!steamvr(&home, &data));
        // Steam's links lead to a folder of the distribution's, which has a second library.
        let own = home.join(".steam/debian-installation");
        fs::create_dir_all(own.join("steamapps")).unwrap();
        for link in ["root", "steam"] {
            symlink(&own, home.join(".steam").join(link)).unwrap();
        }
        assert_eq!(steam(&home, &data), [own.canonicalize().unwrap()]);
        assert!(!steamvr(&home, &data));
        let other = dir.join("games");
        install(&other);
        fs::write(own.join("steamapps/libraryfolders.vdf"), format!("\t\t\"path\"\t\t\"{}\"\n", other.display())).unwrap();
        assert!(steamvr(&home, &data));
        // The usual place, without the links.
        install(&data.join("Steam"));
        assert!(steamvr(&dir.join("nobody"), &data));
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn without_a_choice_it_takes_what_is_there() {
        let mut c = Config::default();
        assert_eq!([[true, true], [false, true], [false, false]].map(|t| chosen(&c, t)), [OpenVr::Xrizer, OpenVr::OpenComposite, OpenVr::Xrizer]);
        c.openvr = Some(OpenVr::Xrizer);
        assert_eq!(chosen(&c, [false, true]), OpenVr::Xrizer);
    }
}
