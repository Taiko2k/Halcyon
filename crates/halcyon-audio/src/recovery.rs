//! Putting the desktop's audio back after a Halcyon that ended without doing so, from outside of it.
//!
//! What is to be put back is in the files of [`crate::devices`] and [`crate::patchbay`]; they
//! exist only while there is something. Every Halcyon holds `$XDG_STATE_HOME/halcyon/audio.lock`
//! shared ([`hold`]) from before it reads them until its process is gone, however it was started
//! and however it ends. [`Watch`] only touches anything while it holds that lock alone, so a
//! Halcyon that starts meanwhile waits for it and finds the files as they are to be.

use std::fs::{File, OpenOptions};
use std::io;
use std::os::fd::AsRawFd;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

use crate::patchbay::{Audio, Backend, Session, recovery_file_path, user_file};

/// How often to call [`Watch::look`].
pub const LOOKS: Duration = Duration::from_secs(2);
/// A device may be away, or PipeWire not up yet.
const AGAIN: Duration = Duration::from_secs(30);

/// Let go of by the kernel when the process ends. Programs that it starts don't inherit it.
#[derive(Debug)]
pub struct Lock(#[allow(dead_code)] File);

/// None: another process has it in a way that rules this one out.
fn lock(path: &Path, how: libc::c_int) -> io::Result<Option<Lock>> {
    if let Some(folder) = path.parent() {
        std::fs::create_dir_all(folder)?;
    }
    let file = OpenOptions::new().create(true).truncate(false).write(true).open(path)?;
    if unsafe { libc::flock(file.as_raw_fd(), how | libc::LOCK_NB) } == 0 {
        return Ok(Some(Lock(file)));
    }
    let e = io::Error::last_os_error();
    if e.kind() == io::ErrorKind::WouldBlock { Ok(None) } else { Err(e) }
}

fn lock_path() -> Option<PathBuf> {
    user_file("XDG_STATE_HOME", ".local/state", "audio.lock")
}

/// For Halcyon, before anything of its audio starts; to be kept until the process ends. Waits
/// while the launcher puts the audio back, which takes a second or so, unless `quit`.
pub fn hold(quit: impl Fn() -> bool) -> Option<Lock> {
    hold_at(&lock_path()?, quit)
}

fn hold_at(path: &Path, quit: impl Fn() -> bool) -> Option<Lock> {
    let mut told = false;
    while !quit() {
        match lock(path, libc::LOCK_SH) {
            Ok(Some(lock)) => return Some(lock),
            Ok(None) if !told => {
                log::info!("[audio] waiting for the launcher to put the desktop's audio back");
                told = true;
            }
            Ok(None) => {}
            Err(e) => {
                log::warn!("[audio] {}: {e}; the launcher may not notice this Halcyon", path.display());
                return None;
            }
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    None
}

/// The launcher's "VR audio": while it is on and no Halcyon runs, the launcher applies the profile
/// for VR itself. A Halcyon that starts takes over, and hands back when it ends. Off, everything
/// is as without it: a Halcyon applies the chosen profile for as long as it runs.
pub struct Keeper {
    lock: PathBuf,
    profiles: PathBuf,
    open: fn() -> Audio,
    /// In this order: the audio is put back before another may have it.
    held: Option<(Audio, Lock)>,
    /// The desktop's audio was chosen, and is to be again.
    was_desktop: bool,
}

impl Keeper {
    pub fn new() -> Option<Self> {
        Some(Self { lock: lock_path()?, profiles: crate::patchbay::profiles_path()?, open: || Audio::start(false), held: None, was_desktop: false })
    }

    pub fn holds(&self) -> bool {
        self.held.is_some()
    }

    /// Applies the profile, or puts the desktop's audio back. To be called often: a Halcyon that
    /// starts waits for it. `runs`: as for [`Watch::look`].
    pub fn look(&mut self, on: bool, runs: impl Fn() -> bool) -> Result<(), String> {
        if !on {
            if let Some((audio, _lock)) = self.held.take() {
                drop(audio);
                if std::mem::take(&mut self.was_desktop) {
                    crate::patchbay::choose_at(&self.profiles, true)?;
                }
            }
            self.was_desktop = false;
        } else if runs() {
            self.held = None;
        } else if self.held.is_none() {
            let Some(lock) = lock(&self.lock, libc::LOCK_EX).map_err(|e| format!("{}: {e}", self.lock.display()))? else { return Ok(()) };
            // It may have started since.
            if runs() {
                return Ok(());
            }
            if crate::patchbay::desktop_at(&self.profiles)? {
                crate::patchbay::choose_at(&self.profiles, false)?;
                self.was_desktop = true;
            }
            let audio = (self.open)();
            audio.activate_profile();
            self.held = Some((audio, lock));
        }
        Ok(())
    }
}

struct Files {
    lock: PathBuf,
    /// The settings page's and the patch bay's.
    left: [PathBuf; 2],
}

/// When each file was written, if it is there.
type Written = [Option<SystemTime>; 2];

impl Files {
    fn written(&self) -> Written {
        self.left.each_ref().map(|p| std::fs::metadata(p).and_then(|m| m.modified()).ok())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Found {
    /// Nothing is left to put back.
    Nothing,
    /// A Halcyon runs; it is its business.
    Runs,
    Restored,
    /// Not everything could be put back. It is still on disk, and tried again later.
    Partly,
}

/// The launcher's side.
pub struct Watch {
    files: Option<Files>,
    /// The last try that left something, and the files after it.
    tried: Option<(Instant, Written)>,
}

impl Default for Watch {
    fn default() -> Self {
        let left = crate::devices::session_file_path().zip(recovery_file_path()).map(|(a, b)| [a, b]);
        Self { files: lock_path().zip(left).map(|(lock, left)| Files { lock, left }), tried: None }
    }
}

impl Watch {
    /// Puts the desktop's audio back if a Halcyon that is gone has not. `runs`: whether one runs
    /// that may be too old to hold the lock. Blocks while it works; else it costs next to nothing.
    pub fn look(&mut self, runs: impl Fn() -> bool) -> io::Result<Found> {
        self.look_with(&mut Backend::default(), runs)
    }

    fn look_with(&mut self, backend: &mut Backend, runs: impl Fn() -> bool) -> io::Result<Found> {
        let Some(files) = &self.files else { return Ok(Found::Nothing) };
        let written = files.written();
        if written == [None, None] {
            self.tried = None;
            return Ok(Found::Nothing);
        }
        if self.tried.is_some_and(|(at, then)| then == written && at.elapsed() < AGAIN) {
            return Ok(Found::Partly);
        }
        let Some(_alone) = lock(&files.lock, libc::LOCK_EX)? else { return Ok(Found::Runs) };
        if runs() {
            return Ok(Found::Runs);
        }
        // It may have ended well since.
        if files.written() == [None, None] {
            return Ok(Found::Nothing);
        }
        let [page, bay] = &files.left;
        let left = crate::devices::recover_session(&mut *backend, Some(page.clone()));
        // Opening it is what recovers. It has changed nothing of its own, so it needs no end.
        let session = Session::open(std::mem::take(backend), None, Some(bay.clone()), left);
        *backend = session.backend;
        let written = files.written();
        if written == [None, None] {
            self.tried = None;
            return Ok(Found::Restored);
        }
        self.tried = Some((Instant::now(), written));
        Ok(Found::Partly)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::patchbay::write_private;

    struct Folder(PathBuf);

    impl Folder {
        fn new(name: &str) -> Self {
            let dir = std::env::temp_dir().join(format!("halcyon-recovery-test-{}-{name}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }
        fn page(&self) -> PathBuf {
            self.0.join("audio-session.json")
        }
        fn bay(&self) -> PathBuf {
            self.0.join("patchbay-recovery.json")
        }
        fn lock(&self) -> PathBuf {
            self.0.join("audio.lock")
        }
        fn watch(&self) -> Watch {
            Watch { files: Some(Files { lock: self.lock(), left: [self.page(), self.bay()] }), tried: None }
        }
        /// The settings page has made `set` the default output, and died.
        fn page_left(&self, set: &str) {
            write_private(&self.page(), &serde_json::json!({"output": {"noted": "Headset", "set": set}, "input": {}})).unwrap();
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn look(w: &mut Watch, b: &mut Backend) -> Found {
        w.look_with(b, || false).unwrap()
    }

    #[test]
    fn a_crash_is_undone_once_the_process_is_gone() {
        let dir = Folder::new("crash");
        let halcyon = hold_at(&dir.lock(), || false).unwrap();
        let mut b = Backend::after_crash(&dir.bay());
        let mut w = dir.watch();
        assert_eq!(look(&mut w, &mut b), Found::Runs, "it may be ending");
        assert_eq!(b.output(), "Desktop speakers");
        drop(halcyon);
        assert_eq!(w.look_with(&mut b, || true).unwrap(), Found::Runs, "one that knows no lock");
        assert_eq!(look(&mut w, &mut b), Found::Restored);
        assert_eq!(b.output(), "Headset");
        b.choose("HDMI display");
        assert_eq!(look(&mut w, &mut b), Found::Nothing);
        assert_eq!(b.output(), "HDMI display");
    }

    #[test]
    fn what_the_settings_page_left_is_undone() {
        let dir = Folder::new("page");
        let mut b = Backend::pretend();
        b.choose("HDMI display");
        dir.page_left("HDMI display");
        assert_eq!(look(&mut dir.watch(), &mut b), Found::Restored);
        assert_eq!(b.output(), "Headset");
        assert!(!dir.page().exists() && !dir.bay().exists());
    }

    #[test]
    fn nothing_is_touched_without_anything_left() {
        let dir = Folder::new("nothing");
        assert_eq!(look(&mut dir.watch(), &mut Backend::pretend()), Found::Nothing);
        assert!(!dir.lock().exists());
    }

    #[test]
    fn a_missing_device_is_restored_when_it_is_back() {
        for page in [false, true] {
            let dir = Folder::new(&format!("missing-{page}"));
            let mut b = if page { Backend::pretend() } else { Backend::after_crash(&dir.bay()) };
            if page {
                b.choose("Desktop speakers");
                dir.page_left("Desktop speakers");
            }
            let headset = b.unplug("Headset", "");
            let mut w = dir.watch();
            assert_eq!(look(&mut w, &mut b), Found::Partly);
            // Then Halcyon's own device goes, too, and the desktop takes what there is.
            b.unplug("Desktop speakers", "HDMI display");
            w.tried = None;
            assert_eq!(look(&mut w, &mut b), Found::Partly);
            b.plug(headset);
            assert_eq!(look(&mut w, &mut b), Found::Partly, "not again so soon");
            assert_eq!(b.output(), "HDMI display");
            w.tried = None;
            assert_eq!(look(&mut w, &mut b), Found::Restored);
            assert_eq!(b.output(), "Headset", "page: {page}");
        }
    }

    #[test]
    fn a_stand_in_is_not_a_choice() {
        for (page, chosen) in [(false, false), (false, true), (true, false), (true, true)] {
            let dir = Folder::new(&format!("stand-in-{page}-{chosen}"));
            let mut b = if page { Backend::pretend() } else { Backend::after_crash(&dir.bay()) };
            if page {
                b.choose("Desktop speakers");
                dir.page_left("Desktop speakers");
            }
            b.unplug("Desktop speakers", "HDMI display");
            if chosen {
                b.choose("HDMI display");
            }
            assert_eq!(look(&mut dir.watch(), &mut b), Found::Restored);
            assert_eq!(b.output(), if chosen { "HDMI display" } else { "Headset" }, "page: {page}");
        }
    }

    #[test]
    fn a_new_crash_is_not_kept_waiting() {
        let dir = Folder::new("again");
        let mut b = Backend::after_crash(&dir.bay());
        let headset = b.unplug("Headset", "");
        let mut w = dir.watch();
        assert_eq!(look(&mut w, &mut b), Found::Partly);
        b.plug(headset);
        std::fs::File::options().write(true).open(dir.bay()).unwrap().set_modified(SystemTime::UNIX_EPOCH).unwrap();
        assert_eq!(look(&mut w, &mut b), Found::Restored);
    }

    #[test]
    fn vr_audio_is_kept_while_no_halcyon_runs() {
        let dir = Folder::new("keeper");
        let profiles = dir.0.join("profiles.json");
        write_private(&profiles, &serde_json::json!({"selected": "Mine", "saved": {"Mine": {}, "VR": {}}})).unwrap();
        let chosen = || serde_json::from_slice::<serde_json::Value>(&std::fs::read(&profiles).unwrap()).unwrap()["selected"].as_str().unwrap().to_owned();
        let mut k = Keeper { lock: dir.lock(), profiles: profiles.clone(), open: || Audio::start(true), held: None, was_desktop: false };
        let (none, one) = (|| false, || true);
        k.look(false, none).unwrap();
        assert_eq!((k.holds(), chosen()), (false, "Mine".into()), "off, nothing changes");
        k.look(true, none).unwrap();
        assert!(k.holds());

        // A Halcyon starts, and gets it.
        let path = dir.lock();
        let halcyon = std::thread::spawn(move || hold_at(&path, || false));
        k.look(true, one).unwrap();
        let halcyon = halcyon.join().unwrap().unwrap();
        assert!(!k.holds());
        k.look(true, none).unwrap();
        assert!(!k.holds(), "it is still ending");
        drop(halcyon);
        k.look(true, none).unwrap();
        assert!(k.holds(), "it is still on");
        k.look(false, none).unwrap();
        assert_eq!((k.holds(), chosen()), (false, "Mine".into()), "the next Halcyon has its profile");

        crate::patchbay::choose_at(&profiles, true).unwrap();
        k.look(true, none).unwrap();
        assert_eq!((k.holds(), chosen()), (true, "Mine".into()));
        k.look(false, none).unwrap();
        assert_eq!((k.holds(), chosen()), (false, "Desktop".into()), "as it was");
    }

    #[test]
    fn halcyon_waits_for_the_launcher() {
        let dir = Folder::new("wait");
        let launcher = lock(&dir.lock(), libc::LOCK_EX).unwrap().unwrap();
        assert!(hold_at(&dir.lock(), || true).is_none(), "asked to end");
        let path = dir.lock();
        let halcyon = std::thread::spawn(move || hold_at(&path, || false));
        std::thread::sleep(Duration::from_millis(100));
        assert!(!halcyon.is_finished());
        drop(launcher);
        let _first = halcyon.join().unwrap().unwrap();
        assert!(hold_at(&dir.lock(), || false).is_some(), "two of them don't rule each other out");
    }
}
