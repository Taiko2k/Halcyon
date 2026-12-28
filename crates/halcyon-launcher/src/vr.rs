//! Starting and ending Halcyon itself.

use std::ffi::OsString;
use std::os::unix::ffi::OsStringExt;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use crate::parts::processes;

const HOST: &str = "halcyon-host";
/// It gives windows and sound back when it ends, which takes a moment.
const ENDS: Duration = Duration::from_secs(15);

/// The VR runtime that is up, the one that Halcyon would choose first.
pub fn runtime() -> Option<&'static str> {
    let monado = std::env::var_os("XDG_RUNTIME_DIR").is_some_and(|d| PathBuf::from(d).join("monado_comp_ipc").exists());
    if monado { Some("Monado") } else { (!processes("vrserver").is_empty()).then_some("SteamVR") }
}

pub fn running() -> Option<i32> {
    processes(HOST).first().copied()
}

pub type Environment = Vec<(OsString, OsString)>;

/// What it was started with. Envision and SteamVR set things that it needs.
pub fn environment(pid: i32) -> Option<Environment> {
    let all = std::fs::read(format!("/proc/{pid}/environ")).ok()?;
    let one = |v: &[u8]| {
        let at = v.iter().position(|b| *b == b'=')?;
        Some((OsString::from_vec(v[..at].to_vec()), OsString::from_vec(v[at + 1..].to_vec())))
    };
    Some(all.split(|b| *b == 0).filter_map(one).collect()).filter(|e: &Environment| !e.is_empty())
}

/// It has a process group of its own, so that it doesn't end with us.
pub fn start(root: &Path, with: Option<Environment>) -> std::io::Result<Child> {
    let mut c = Command::new(root.join("tools/halcyon-host-run.sh"));
    match with {
        Some(e) => {
            c.env_clear().envs(e);
        }
        None => {
            // A Monado that Envision built is only found by way of this.
            let home = std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from).or_else(|| Some(PathBuf::from(std::env::var_os("HOME")?).join(".config")));
            let active = home.map(|h| h.join("openxr/1/active_runtime.json"));
            if std::env::var_os("XR_RUNTIME_JSON").is_none()
                && let Some(a) = active.filter(|a| std::fs::read_to_string(a).is_ok_and(|t| t.to_lowercase().contains("monado")))
            {
                c.env("XR_RUNTIME_JSON", a);
            }
        }
    }
    c.env_remove("GSK_RENDERER").process_group(0).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn()
}

/// Asks it to end, and waits for that.
pub fn end(pid: i32) {
    // Asked for by number, so it must still be the same program.
    let there = || std::fs::read_to_string(format!("/proc/{pid}/comm")).is_ok_and(|c| c.trim_end() == HOST) && !std::fs::read_to_string(format!("/proc/{pid}/stat")).is_ok_and(|s| s.contains(") Z "));
    if !there() {
        return;
    }
    unsafe { libc::kill(pid, libc::SIGTERM) };
    let end = Instant::now() + ENDS;
    while there() {
        if Instant::now() > end {
            log::warn!("Halcyon doesn't end by itself");
            unsafe { libc::kill(pid, libc::SIGKILL) };
            break;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}
