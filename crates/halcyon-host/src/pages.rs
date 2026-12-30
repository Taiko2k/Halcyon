//! Data for the dashboard's pages: host calls from the dashboard module.
//!
//! - `apps.list`: installed apps from the desktop files in the XDG data dirs (All apps page).
//! - `audio.graph`, `audio.connect {out, in}`, `audio.disconnect {out, in}`: the PipeWire
//!   graph at node level (`pw-dump`) and linking two nodes port by port by channel (`pw-link`)
//!   for the patch bay. External commands run on threads; calls return the last result at once.
//! - `system.gpu`: only the graphics card's part of that, with the system memory, for the status row and its card.
//! - `system.stats`: CPU and memory (`/proc`), GPU load and VRAM (amdgpu sysfs) and
//!   temperatures (hwmon) for the system monitor.
//!
//! The audio worker and its profile state live in `patchbay.rs`.

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::cmp::Reverse;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::mpsc::{self, Receiver, TryRecvError};

use crate::bridge::connect::Desktop;

// ---------------------------------------------------------------- apps

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct App {
    /// Desktop file id, e.g. `org.gnome.Console.desktop`.
    pub id: String,
    pub name: String,
    /// Whether an icon was found (the page draws the initial when not).
    pub icon_ok: bool,
}

/// The `[Desktop Entry]` group of a desktop file: a visible application, or None.
pub fn parse_desktop(id: &str, text: &str) -> Option<App> {
    let mut in_entry = false;
    let (mut name, mut kind, mut hidden) = (None, None, false);
    for line in text.lines() {
        let line = line.trim();
        if line.starts_with('[') {
            in_entry = line == "[Desktop Entry]";
            continue;
        }
        if !in_entry {
            continue;
        }
        let Some((k, v)) = line.split_once('=') else { continue };
        match k.trim() {
            "Name" => name = Some(v.trim().to_string()),
            "Type" => kind = Some(v.trim().to_string()),
            "NoDisplay" | "Hidden" if v.trim() == "true" => hidden = true,
            _ => {}
        }
    }
    (kind.as_deref() == Some("Application") && !hidden).then(|| App { id: id.to_string(), name: name.unwrap_or_else(|| id.trim_end_matches(".desktop").into()), icon_ok: true })
}

fn data_home() -> PathBuf {
    let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default();
    std::env::var_os("XDG_DATA_HOME").map(PathBuf::from).filter(|path| path.is_absolute()).unwrap_or_else(|| home.join(".local/share"))
}

pub fn data_dirs() -> Vec<PathBuf> {
    let mut v = vec![data_home()];
    let sys = std::env::var("XDG_DATA_DIRS").unwrap_or_else(|_| "/usr/local/share:/usr/share".into());
    v.extend(sys.split(':').filter(|s| !s.is_empty()).map(PathBuf::from));
    v
}

/// Every visible app, sorted by name; earlier data dirs win for the same id.
pub fn installed_apps() -> Vec<App> {
    let mut seen = std::collections::HashSet::new();
    let mut apps = Vec::new();
    for d in data_dirs() {
        let Ok(rd) = std::fs::read_dir(d.join("applications")) else { continue };
        for e in rd.flatten() {
            let id = e.file_name().to_string_lossy().into_owned();
            if !id.ends_with(".desktop") || !seen.insert(id.clone()) {
                continue;
            }
            if let Some(app) = std::fs::read_to_string(e.path()).ok().and_then(|t| parse_desktop(&id, &t)) {
                apps.push(app);
            }
        }
    }
    apps.sort_by_key(|a| a.name.to_lowercase());
    apps
}

fn gnome_app_usage(home: &Path) -> Option<HashMap<String, u64>> {
    let privacy = Command::new("gsettings").args(["get", "org.gnome.desktop.privacy", "remember-app-usage"]).output().ok()?;
    if !privacy.status.success() || std::str::from_utf8(&privacy.stdout).ok()?.trim() != "true" {
        return None;
    }
    let xml = std::fs::read_to_string(home.join("gnome-shell/application_state")).ok()?;
    let doc = roxmltree::Document::parse(&xml).ok()?;
    Some(doc.descendants().filter(|node| node.has_tag_name("application")).filter_map(|node| {
        Some((node.attribute("id")?.to_owned(), node.attribute("last-seen")?.parse().ok()?))
    }).collect())
}

fn kde_app_usage(home: &Path) -> Option<HashMap<String, u64>> {
    #[derive(Deserialize)]
    struct Usage {
        resource: String,
        last_seen: u64,
    }
    let database = home.join("kactivitymanagerd/resources/database");
    if !database.is_file() {
        return None;
    }
    // Query only application resources in Plasma Activities' existing database.
    let query = "SELECT targettedResource AS resource, MAX(lastUpdate) AS last_seen
                 FROM ResourceScoreCache WHERE targettedResource GLOB 'applications:*'
                 AND lastUpdate > 0 GROUP BY targettedResource";
    let result = Command::new("sqlite3").args(["-batch", "-readonly", "-init", "/dev/null", "-json"])
        .arg(database).arg(query).output().ok()?;
    if !result.status.success() {
        return None;
    }
    let rows: Vec<Usage> = serde_json::from_slice(&result.stdout).ok()?;
    let mut usage = HashMap::<String, u64>::new();
    for row in rows {
        let Some(id) = row.resource.strip_prefix("applications:").filter(|id| !id.is_empty()) else { continue };
        let id = if id.ends_with(".desktop") { id.to_owned() } else { format!("{id}.desktop") };
        let last_seen = usage.entry(id).or_default();
        *last_seen = (*last_seen).max(row.last_seen);
    }
    Some(usage)
}

// ---------------------------------------------------------------- system stats

/// `cpu` totals from `/proc/stat`: (busy, total) jiffies.
pub fn cpu_times(stat: &str) -> Option<(u64, u64)> {
    let line = stat.lines().find(|l| l.starts_with("cpu "))?;
    let v: Vec<u64> = line.split_whitespace().skip(1).filter_map(|x| x.parse().ok()).collect();
    let total: u64 = v.iter().take(8).sum();
    let idle = v.get(3)? + v.get(4).unwrap_or(&0);
    Some((total - idle, total))
}

/// (used, total) bytes from `/proc/meminfo`.
pub fn memory(meminfo: &str) -> Option<(u64, u64)> {
    let get = |k: &str| meminfo.lines().find(|l| l.starts_with(k)).and_then(|l| l.split_whitespace().nth(1)).and_then(|v| v.parse::<u64>().ok());
    let total = get("MemTotal:")? * 1024;
    let avail = get("MemAvailable:")? * 1024;
    Some((total - avail, total))
}

fn read(p: &Path) -> Option<String> {
    std::fs::read_to_string(p).ok().map(|s| s.trim().to_string())
}

/// Load and graphics memory of the first amdgpu card with load figures; null without one.
fn gpu() -> Value {
    if let Ok(rd) = std::fs::read_dir("/sys/class/drm") {
        let mut cards: Vec<_> = rd.flatten().map(|e| e.path()).filter(|p| p.file_name().is_some_and(|n| n.to_string_lossy().starts_with("card") && !n.to_string_lossy().contains('-'))).collect();
        cards.sort();
        for c in cards {
            let d = c.join("device");
            if let Some(busy) = read(&d.join("gpu_busy_percent")).and_then(|v| v.parse::<f64>().ok()) {
                let n = |f: &str| read(&d.join(f)).and_then(|v| v.parse::<u64>().ok());
                return json!({"busy": busy, "vram_used": n("mem_info_vram_used"), "vram_total": n("mem_info_vram_total")});
            }
        }
    }
    Value::Null
}

fn system_memory() -> Option<(u64, u64)> {
    read(Path::new("/proc/meminfo")).and_then(|s| memory(&s))
}

/// [`gpu`] with the system memory added; that one is there without a graphics card's figures too.
fn memories(mut gpu: Value, mem: Option<(u64, u64)>) -> Value {
    if let Some((used, total)) = mem {
        gpu["mem_used"] = json!(used);
        gpu["mem_total"] = json!(total);
    }
    gpu
}

#[derive(Default)]
pub struct Stats {
    last_cpu: Option<(u64, u64)>,
}

impl Stats {
    pub fn sample(&mut self) -> String {
        let cpu = read(Path::new("/proc/stat")).and_then(|s| cpu_times(&s));
        let cpu_pct = match (self.last_cpu, cpu) {
            (Some((b0, t0)), Some((b1, t1))) if t1 > t0 => Some(100.0 * (b1 - b0) as f64 / (t1 - t0) as f64),
            _ => None,
        };
        self.last_cpu = cpu;
        let mem = system_memory();
        let gpu = gpu();
        let mut temps = Vec::new();
        if let Ok(rd) = std::fs::read_dir("/sys/class/hwmon") {
            let mut hw: Vec<_> = rd.flatten().map(|e| e.path()).collect();
            hw.sort();
            for h in hw {
                let name = read(&h.join("name")).unwrap_or_default();
                if let Some(t) = read(&h.join("temp1_input")).and_then(|v| v.parse::<f64>().ok()) {
                    temps.push(json!({"name": name, "c": t / 1000.0}));
                }
            }
        }
        json!({
            "cpu": cpu_pct,
            "mem_used": mem.map(|m| m.0),
            "mem_total": mem.map(|m| m.1),
            "gpu": gpu,
            "temps": temps,
        })
        .to_string()
    }
}

// ---------------------------------------------------------------- the calls

#[derive(Default)]
pub struct Pages {
    apps: Option<Vec<App>>,
    loading_apps: Option<Receiver<Vec<App>>>,
    simulated: bool,
    audio: halcyon_audio::patchbay::Audio,
    stats: Stats,
    icons: crate::gfx::icons::Icons,
}

impl Pages {
    pub fn new(simulated: bool, icons: crate::gfx::icons::Icons) -> Self {
        Self { icons, simulated, audio: halcyon_audio::patchbay::Audio::start(simulated), ..Self::default() }
    }

    pub fn starts_on_desktop(&self) -> bool {
        self.audio.starts_on_desktop
    }

    pub fn activate_profile(&self) {
        self.audio.activate_profile();
    }

    /// The desktop's audio is used, rather than a profile for VR.
    pub fn on_desktop_audio(&self) -> bool {
        self.audio.on_desktop()
    }

    pub fn choose_audio(&self, desktop: bool) {
        self.audio.choose_side(desktop);
    }

    pub fn shutdown(&mut self) {
        self.audio.shutdown();
    }

    pub fn handles(name: &str) -> bool {
        halcyon_audio::patchbay::Audio::handles(name) || matches!(name, "apps.list" | "system.stats" | "system.gpu")
    }

    pub fn call(&mut self, name: &str, args: &str) -> Result<String, String> {
        match name {
            "apps.list" => {
                if let Some(pending) = &self.loading_apps {
                    match pending.try_recv() {
                        Ok(apps) => {
                            let body = serde_json::to_string(&apps).map_err(|e| e.to_string());
                            self.apps = Some(apps);
                            self.loading_apps = None;
                            return body;
                        }
                        Err(TryRecvError::Empty) => return Err("loading".into()),
                        Err(TryRecvError::Disconnected) => self.loading_apps = None,
                    }
                }
                let (send, receive) = mpsc::channel();
                let cached = self.apps.take();
                let icons = self.icons.clone();
                let simulated = self.simulated;
                std::thread::spawn(move || {
                    let mut apps = cached.unwrap_or_else(|| {
                        let mut apps = installed_apps();
                        for app in &mut apps {
                            app.icon_ok = icons.path(&format!("app:{}", app.id)).is_some();
                        }
                        apps
                    });
                    let usage = if simulated {
                        None
                    } else {
                        let home = data_home();
                        match Desktop::current() {
                            Desktop::Gnome => gnome_app_usage(&home),
                            Desktop::Kde => kde_app_usage(&home),
                        }
                    }.unwrap_or_default();
                    apps.sort_by_cached_key(|app| (Reverse(usage.get(&app.id).copied().unwrap_or_default()), app.name.to_lowercase(), app.id.clone()));
                    let _ = send.send(apps);
                });
                self.loading_apps = Some(receive);
                Err("loading".into())
            }
            name if halcyon_audio::patchbay::Audio::handles(name) => self.audio.call(name, args),
            "system.stats" => Ok(self.stats.sample()),
            // Apart from the stats, whose CPU load is measured since the last call.
            "system.gpu" => Ok(memories(gpu(), system_memory()).to_string()),
            _ => Err(format!("unknown page call {name}")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn desktop_files() {
        let a = parse_desktop("x.desktop", "[Desktop Entry]\nType=Application\nName=Calc\n[Desktop Action new]\nName=New\n").unwrap();
        assert_eq!(a.name, "Calc");
        assert!(parse_desktop("y.desktop", "[Desktop Entry]\nType=Application\nName=Y\nNoDisplay=true\n").is_none());
        assert!(parse_desktop("z.desktop", "[Desktop Entry]\nType=Link\nName=Z\n").is_none());
    }

    #[test]
    fn proc_parsers() {
        assert_eq!(cpu_times("cpu  10 0 10 70 10 0 0 0 0 0\ncpu0 1 2"), Some((20, 100)));
        assert_eq!(memory("MemTotal: 1000 kB\nMemFree: 1 kB\nMemAvailable: 250 kB\n"), Some((750 * 1024, 1000 * 1024)));
        assert_eq!(memories(Value::Null, Some((1, 2))), json!({"mem_used": 1, "mem_total": 2}));
        assert_eq!(memories(json!({"vram_used": 3}), None), json!({"vram_used": 3}));
    }
}
