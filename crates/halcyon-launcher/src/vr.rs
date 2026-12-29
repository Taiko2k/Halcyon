//! Starting and ending Halcyon itself.

use std::ffi::OsString;
use std::io::{Read, Seek, SeekFrom};
use std::os::unix::ffi::OsStringExt;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use crate::parts::processes;

const HOST: &str = "halcyon-host";
/// It gives windows and sound back when it ends, which takes a moment.
const ENDS: Duration = Duration::from_secs(15);
/// Characters of a reason that are shown.
const LONGEST: usize = 240;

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

/// How long the log was before the last start.
static LOGGED: AtomicU64 = AtomicU64::new(0);

/// Where tools/halcyon-host-run.sh has it.
fn log() -> PathBuf {
    PathBuf::from(std::env::var_os("XDG_RUNTIME_DIR").unwrap_or_else(|| "/tmp".into())).join("halcyon-host.log")
}

/// Why the one that was started last has ended, for the user.
pub fn why() -> String {
    let mut new = Vec::new();
    if let Ok(mut f) = std::fs::File::open(log()) {
        let _ = f.seek(SeekFrom::Start(LOGGED.load(Ordering::Relaxed))).and_then(|_| f.read_to_end(&mut new));
    }
    reason(&String::from_utf8_lossy(&new), &log())
}

fn reason(new: &str, log: &Path) -> String {
    let fatal = new.lines().rev().find_map(|l| Some(l.split_once("FATAL: ")?.1.trim())).filter(|w| !w.is_empty());
    let what = fatal.map_or("Halcyon stopped unexpectedly".into(), |w| {
        let short: String = w.chars().take(LONGEST).collect();
        let more = if short.len() < w.len() { "…" } else { "" };
        format!("Halcyon stopped: {short}{more}")
    });
    format!("{what}\nLog: {}", log.display())
}

/// It has a process group of its own, so that it doesn't end with us.
pub fn start(root: &Path, with: Option<Environment>) -> std::io::Result<Child> {
    let mut c = Command::new(root.join("tools/halcyon-host-run.sh"));
    // Without one, the script finds Monado's.
    if let Some(e) = with {
        c.env_clear().envs(e);
    }
    LOGGED.store(std::fs::metadata(log()).map_or(0, |m| m.len()), Ordering::Relaxed);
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn says_why_it_ended() {
        let log = Path::new("/run/x.log");
        let two = "[t ERROR halcyon_host] FATAL: first\n[t INFO x] on\n[t ERROR halcyon_host] FATAL: no loader: gone\n";
        assert_eq!(reason(two, log), "Halcyon stopped: no loader: gone\nLog: /run/x.log");
        assert_eq!(reason("[t INFO x] fine\n", log), "Halcyon stopped unexpectedly\nLog: /run/x.log");
        assert!(reason(&format!("FATAL: {}", "é".repeat(300)), log).contains("é…\n"));
    }
}
