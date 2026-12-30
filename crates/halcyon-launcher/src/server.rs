//! The launcher's end of the socket: one launcher at a time, jobs, and the Halcyon that runs.

use std::fs::{self, File};
use std::io;
use std::os::fd::AsRawFd;
use std::os::unix::fs::DirBuilderExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use halcyon_jobs::wire::{First, Heard, Line, Now, VERSION, Wish};

use crate::jobs::{Jobs, thread};

/// Held for as long as this launcher runs.
pub struct Only(#[allow(dead_code)] File);

/// None: another launcher runs.
pub fn only(folder: &Path) -> io::Result<Option<Only>> {
    fs::DirBuilder::new().recursive(true).mode(0o700).create(folder)?;
    let file = File::options().create(true).truncate(false).write(true).open(folder.join("launcher.lock"))?;
    // The kernel lets go of it, however we end.
    if unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } == 0 {
        return Ok(Some(Only(file)));
    }
    let e = io::Error::last_os_error();
    if e.kind() == io::ErrorKind::WouldBlock { Ok(None) } else { Err(e) }
}

/// Has the launcher that runs show its window. It may be just starting.
pub fn show(socket: &Path, token: Option<String>) -> io::Result<()> {
    let mut last = io::Error::from(io::ErrorKind::NotFound);
    for _ in 0..50 {
        match UnixStream::connect(socket) {
            Ok(s) => return Line::new(s)?.say(&First::Show { token }),
            Err(e) => last = e,
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    Err(last)
}

/// The Halcyon that runs, as it says itself.
pub struct Halcyon {
    pub pid: i32,
    pub now: Now,
    line: UnixStream,
    /// What it was told last about whose VR this is.
    ours: bool,
}

#[derive(Clone, Default)]
pub struct Host(Arc<Mutex<Option<Halcyon>>>);

impl Host {
    pub fn now(&self) -> Option<(i32, Now)> {
        self.0.lock().unwrap().as_ref().map(|h| (h.pid, h.now.clone()))
    }

    pub fn recall(&self) {
        if let Some(h) = self.0.lock().unwrap().as_mut() {
            let _ = halcyon_jobs::wire::say(&mut h.line, &Wish::Recall);
        }
    }

    /// Chooses the desktop's audio or the profile for VR, if it is there and knows of this.
    pub fn audio(&self, desktop: bool) {
        if let Some(h) = self.0.lock().unwrap().as_mut().filter(|h| h.now.desktop_audio.is_some()) {
            // Until it says otherwise.
            h.now.desktop_audio = Some(desktop);
            let _ = halcyon_jobs::wire::say(&mut h.line, &Wish::Audio { desktop });
        }
    }

    /// Tells it whether VR was started here.
    pub fn ours(&self, ours: bool) {
        if let Some(h) = self.0.lock().unwrap().as_mut().filter(|h| h.ours != ours) {
            h.ours = ours;
            let _ = halcyon_jobs::wire::say(&mut h.line, &Wish::Ours(ours));
        }
    }
}

pub struct Server {
    pub jobs: Jobs,
    pub host: Host,
    /// The Halcyon that runs, or what it says, is another.
    pub changed: Box<dyn Fn() + Send + Sync>,
    pub show: Box<dyn Fn(Option<String>) + Send + Sync>,
    /// Halcyon's user wants VR to end.
    pub exit: Box<dyn Fn() + Send + Sync>,
    /// Halcyon's user wants it to start again.
    pub restart: Box<dyn Fn() + Send + Sync>,
}

fn peer(s: &UnixStream) -> Option<libc::ucred> {
    let mut c = libc::ucred { pid: 0, uid: 0, gid: 0 };
    let mut size = size_of::<libc::ucred>() as libc::socklen_t;
    (unsafe { libc::getsockopt(s.as_raw_fd(), libc::SOL_SOCKET, libc::SO_PEERCRED, (&raw mut c).cast(), &mut size) } == 0).then_some(c)
}

impl Server {
    /// Only for who holds [`Only`]: what is left of the last one's socket goes.
    pub fn serve(self, socket: &Path) -> io::Result<()> {
        let _ = fs::remove_file(socket);
        let listener = UnixListener::bind(socket)?;
        let me = Arc::new(self);
        thread("socket", move || {
            for s in listener.incoming() {
                let Ok(s) = s else {
                    std::thread::sleep(Duration::from_millis(100));
                    continue;
                };
                let me = me.clone();
                thread("connection", move || me.connection(s));
            }
        });
        Ok(())
    }

    fn connection(&self, s: UnixStream) {
        let Some(who) = peer(&s).filter(|c| c.uid == unsafe { libc::getuid() }) else { return };
        let Ok(mut line) = Line::new(s) else { return };
        match line.hear(Some(Duration::from_secs(5))) {
            Heard::Said(First::Job { version: VERSION, job }) => self.jobs.take(job, line),
            Heard::Said(First::Show { token }) => (self.show)(token),
            Heard::Said(First::Halcyon { version: VERSION }) => self.halcyon(who.pid, line),
            Heard::Said(_) => log::warn!("the program that connects is of another version"),
            Heard::Quiet | Heard::Ended => {}
        }
    }

    fn halcyon(&self, pid: i32, mut line: Line) {
        let Ok(out) = line.other() else { return };
        *self.host.0.lock().unwrap() = Some(Halcyon { pid, now: Now::default(), line: out, ours: false });
        (self.changed)();
        let mut offered = false;
        loop {
            match line.hear::<Now>(None) {
                Heard::Said(now) => {
                    if now.exit {
                        (self.exit)();
                    }
                    if now.restart == Some(true) {
                        (self.restart)();
                    }
                    if let Some(h) = self.host.0.lock().unwrap().as_mut().filter(|h| h.pid == pid) {
                        // An older one would not understand it.
                        if now.restart.is_some() && !offered {
                            offered = halcyon_jobs::wire::say(&mut h.line, &Wish::Restarts).is_ok();
                        }
                        h.now = now;
                    }
                }
                Heard::Quiet => continue,
                Heard::Ended => break,
            }
            (self.changed)();
        }
        {
            let mut host = self.host.0.lock().unwrap();
            // A new one may be there already.
            if host.as_ref().is_some_and(|h| h.pid == pid) {
                *host = None;
            }
        }
        (self.changed)();
    }
}
