//! Our side of the launcher, a program of its own with a window and a tray icon: we start it if it
//! doesn't run, tell it how things stand, and hear what the user wants there. Jobs go to it by
//! [`halcyon_jobs::link`].

use std::os::unix::net::UnixStream;
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use halcyon_jobs::wire::{First, Heard, Line, Now, VERSION, Wish, say, socket};

/// One that has just been started is there soon.
const SOON: Duration = Duration::from_millis(100);
const TRIES: u32 = 50;
/// Later it only comes back if the user starts it.
const LATER: Duration = Duration::from_secs(10);
/// What it needs of the desktop. Of all else, it must not have what a runtime sets for us.
const PASSED: [&str; 8] = ["WAYLAND_DISPLAY", "DISPLAY", "XDG_CURRENT_DESKTOP", "XDG_RUNTIME_DIR", "XDG_DATA_HOME", "XDG_CONFIG_HOME", "XDG_CACHE_HOME", "XDG_STATE_HOME"];

#[derive(Default)]
struct Shared {
    now: Mutex<(Now, Option<UnixStream>)>,
    windows: AtomicUsize,
    recall: AtomicBool,
    ours: AtomicBool,
    restarts: AtomicBool,
    /// What the audio is to change to: 0 nothing, 1 VR, 2 the desktop's.
    audio: AtomicU8,
}

pub struct Launcher {
    shared: Arc<Shared>,
    tell: std::sync::mpsc::Sender<()>,
    /// What was said last.
    desktop_audio: Option<bool>,
}

impl Launcher {
    /// `start`: also starts it. Returns at once.
    pub fn connect(runtime: &str, start: bool) -> Self {
        let shared = Arc::new(Shared::default());
        {
            let mut now = shared.now.lock().unwrap();
            (now.0.runtime, now.0.restart) = (runtime.into(), Some(false));
        }
        let (tell, told) = std::sync::mpsc::channel();
        let me = shared.clone();
        thread("launcher", move || {
            let Some(socket) = socket() else { return };
            me.stay(&socket, start);
        });
        let me = shared.clone();
        thread("launcher-tell", move || {
            while told.recv().is_ok() {
                me.tell();
            }
        });
        Self { shared, tell, desktop_audio: None }
    }

    /// So many of the desktop's windows are in VR. For every frame.
    pub fn windows(&self, n: usize) {
        if self.shared.windows.swap(n, Ordering::Relaxed) != n {
            let _ = self.tell.send(());
        }
    }

    /// Whether the desktop's audio is used. For every frame.
    pub fn audio(&mut self, desktop: bool) {
        if self.desktop_audio != Some(desktop) {
            self.desktop_audio = Some(desktop);
            self.shared.now.lock().unwrap().0.desktop_audio = Some(desktop);
            let _ = self.tell.send(());
        }
    }

    /// The user wants the desktop's audio, or that for VR.
    pub fn audio_wish(&self) -> Option<bool> {
        if self.shared.audio.load(Ordering::Relaxed) == 0 {
            return None;
        }
        match self.shared.audio.swap(0, Ordering::Relaxed) {
            0 => None,
            side => Some(side == 2),
        }
    }

    /// The user wants all windows back on the desktop.
    pub fn recalled(&self) -> bool {
        self.shared.recall.load(Ordering::Relaxed) && self.shared.recall.swap(false, Ordering::Relaxed)
    }

    /// The launcher has started VR, so it can end it.
    pub fn can_exit(&self) -> bool {
        self.shared.ours.load(Ordering::Relaxed)
    }

    /// Has the launcher end all of VR, us too. False: it can't.
    pub fn exit(&self) -> bool {
        self.can_exit() && self.shared.ask(|now, on| now.exit = on)
    }

    /// The launcher is there, and is one that can restart us.
    pub fn can_restart(&self) -> bool {
        self.shared.restarts.load(Ordering::Relaxed)
    }

    /// Has the launcher end us and start us again; VR stays. False: it can't.
    pub fn restart(&self) -> bool {
        self.can_restart() && self.shared.ask(|now, on| now.restart = Some(on))
    }
}

impl Shared {
    fn tell(&self) {
        let mut now = self.now.lock().unwrap();
        now.0.windows = self.windows.load(Ordering::Relaxed);
        let (now, line) = &mut *now;
        if line.as_mut().is_some_and(|l| say(l, now).is_err()) {
            *line = None;
        }
    }

    /// Says something once.
    fn ask(&self, set: impl Fn(&mut Now, bool)) -> bool {
        let mut now = self.now.lock().unwrap();
        let (now, line) = &mut *now;
        set(now, true);
        let said = line.as_mut().is_some_and(|l| say(l, now).is_ok());
        set(now, false);
        said
    }

    fn stay(&self, socket: &Path, mut start: bool) {
        let mut tries = 0;
        loop {
            if let Ok(s) = UnixStream::connect(socket) {
                (start, tries) = (false, TRIES);
                if let Err(e) = self.talk(s) {
                    log::warn!("[launcher] {e}");
                }
            } else if start {
                start = false;
                match std::env::current_exe().map(|p| p.with_file_name("halcyon-launcher")) {
                    Ok(p) if p.is_file() => spawn(&p),
                    _ => log::warn!("[launcher] it is not built, so jobs are done here (tools/build-host.sh builds it)"),
                }
            }
            tries += 1;
            std::thread::sleep(if tries < TRIES { SOON } else { LATER });
        }
    }

    fn talk(&self, s: UnixStream) -> std::io::Result<()> {
        let mut line = Line::new(s)?;
        line.say(&First::Halcyon { version: VERSION })?;
        self.now.lock().unwrap().1 = Some(line.other()?);
        self.tell();
        log::info!("[launcher] connected");
        loop {
            match line.hear::<Wish>(None) {
                Heard::Said(Wish::Recall) => self.recall.store(true, Ordering::Relaxed),
                Heard::Said(Wish::Ours(ours)) => self.ours.store(ours, Ordering::Relaxed),
                Heard::Said(Wish::Audio { desktop }) => self.audio.store(if desktop { 2 } else { 1 }, Ordering::Relaxed),
                Heard::Said(Wish::Restarts) => self.restarts.store(true, Ordering::Relaxed),
                Heard::Quiet => {}
                Heard::Ended => break,
            }
        }
        self.now.lock().unwrap().1 = None;
        self.ours.store(false, Ordering::Relaxed);
        self.restarts.store(false, Ordering::Relaxed);
        log::info!("[launcher] it is gone");
        Ok(())
    }
}

fn spawn(program: &Path) {
    match outlive(program, &["--hidden"], "Halcyon's launcher") {
        Some(true) => log::info!("[launcher] started"),
        Some(false) => log::info!("[launcher] started without systemd"),
        None => log::warn!("[launcher] it can't be started"),
    }
}

/// Starts a program that must outlive us, however we were started: Steam and Envision end all
/// that belongs to us. Takes a moment. Some: whether systemd has it.
pub(crate) fn outlive(program: &Path, args: &[&str], what: &str) -> Option<bool> {
    let set: Vec<(&str, String)> = PASSED.iter().filter_map(|k| Some((*k, std::env::var(k).ok()?))).collect();
    let quiet = |c: &mut Command| c.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).status().is_ok_and(|s| s.success());
    let mut unit = Command::new("systemd-run");
    unit.args(["--user", "--collect", "--quiet", "-p", "KillMode=process"]).arg(format!("--description={what}"));
    unit.args(set.iter().map(|(k, v)| format!("--setenv={k}={v}"))).arg("--").arg(program).args(args);
    // Steam's own libraries are not for the rest of the system.
    unit.env_remove("LD_LIBRARY_PATH").env_remove("LD_PRELOAD");
    if quiet(&mut unit) {
        return Some(true);
    }
    let mut alone = Command::new("setsid");
    alone.arg("-f").arg(program).args(args).env_remove("LD_LIBRARY_PATH").env_remove("LD_PRELOAD").process_group(0);
    quiet(&mut alone).then_some(false)
}

fn thread(name: &str, work: impl FnOnce() + Send + 'static) {
    if let Err(e) = std::thread::Builder::new().name(name.into()).spawn(work) {
        log::warn!("[launcher] no thread: {e}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::net::UnixListener;

    #[test]
    fn it_hears_of_windows_and_can_send_them_back() {
        let dir = std::env::temp_dir().join(format!("halcyon-launcher-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let listener = UnixListener::bind(dir.join("s")).unwrap();
        let shared = Arc::new(Shared::default());
        shared.now.lock().unwrap().0.runtime = "Monado".into();
        let (me, socket) = (shared.clone(), dir.join("s"));
        thread("test", move || me.stay(&socket, false));
        let mut line = Line::new(listener.accept().unwrap().0).unwrap();
        assert!(matches!(line.hear(None), Heard::Said(First::Halcyon { version: VERSION })));
        assert!(matches!(line.hear::<Now>(None), Heard::Said(n) if n.runtime == "Monado" && n.windows == 0));
        shared.windows.store(2, Ordering::Relaxed);
        shared.tell();
        assert!(matches!(line.hear::<Now>(None), Heard::Said(n) if n.windows == 2));
        line.say(&Wish::Recall).unwrap();
        while !shared.recall.load(Ordering::Relaxed) {
            std::thread::sleep(Duration::from_millis(1));
        }
        line.say(&Wish::Ours(true)).unwrap();
        while !shared.ours.load(Ordering::Relaxed) {
            std::thread::sleep(Duration::from_millis(1));
        }
        line.say(&Wish::Audio { desktop: true }).unwrap();
        while shared.audio.load(Ordering::Relaxed) != 2 {
            std::thread::sleep(Duration::from_millis(1));
        }
        assert!(shared.ask(|now, on| now.exit = on));
        assert!(matches!(line.hear::<Now>(None), Heard::Said(n) if n.exit && n.windows == 2));
        shared.tell();
        assert!(matches!(line.hear::<Now>(None), Heard::Said(n) if !n.exit), "said once");
        line.say(&Wish::Restarts).unwrap();
        while !shared.restarts.load(Ordering::Relaxed) {
            std::thread::sleep(Duration::from_millis(1));
        }
        assert!(shared.ask(|now, on| now.restart = Some(on)));
        assert!(matches!(line.hear::<Now>(None), Heard::Said(n) if n.restart == Some(true) && !n.exit));
        drop(line);
        while shared.restarts.load(Ordering::Relaxed) {
            std::thread::sleep(Duration::from_millis(1));
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
