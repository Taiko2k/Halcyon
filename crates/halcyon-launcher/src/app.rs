//! How things stand, and what the user can do about it. The window and the tray show the same.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::io::Read;
use std::os::fd::IntoRawFd;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicI32, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use gtk::prelude::*;
use gtk::{gio, glib};
use halcyon_jobs::temp::Temp;

use crate::jobs::{Jobs, Shown, State as Job, World, thread};
use crate::parts::{self, Look, Part, Parts, Places, State, Want};
use crate::server::{Host, Server};
use crate::tray::{Item, Owner, Tray, notify};
use crate::vr::{self, Environment};
use crate::window::Window;

/// While the window is open, things are looked at this often.
const LOOKS: Duration = Duration::from_secs(2);
/// It has started when it is there by then.
const STARTS: Duration = Duration::from_secs(10);

/// The window waits no longer than this for the first look.
const FIRST: Duration = Duration::from_millis(700);

const SHOW: i32 = 1;
const GO: i32 = 2;
const EXIT: i32 = 3;
const RECALL: i32 = 4;
const JOBS: i32 = 5;
const QUIT: i32 = 6;
const LINE: i32 = 7;
/// And the number of the job.
const CANCEL: i32 = 1000;

#[derive(Clone, Copy, Debug)]
pub enum Act {
    Go,
    Exit,
    Recall,
    /// Opens the folder with Halcyon's data.
    Data,
    Set(Part, Want),
    Cancel(u64),
    Retry(u64),
    Quit,
    QuitNow,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Go {
    Ready,
    /// Something is to be done first.
    No,
    Busy,
}

/// Of a part.
pub struct Row {
    pub look: Look,
    /// It is being changed.
    pub working: bool,
    /// The other desktop's bridge is only of interest if it is there.
    pub shown: bool,
}

pub struct View {
    pub running: bool,
    /// And whether it is a warning.
    pub sub: (String, bool),
    pub go: Go,
    pub windows: usize,
    pub parts: Vec<Row>,
    pub jobs: Vec<Shown>,
    pub no_tray: bool,
}

#[derive(Clone, Default)]
struct Now {
    pid: Option<i32>,
    runtime: Option<&'static str>,
    parts: BTreeMap<Part, Look>,
    working: Option<Part>,
    /// Halcyon is being started or ended.
    busy: Option<&'static str>,
    trouble: Option<String>,
    tray: Option<bool>,
}

enum Ask {
    Look,
    Set(Part, Want),
}

pub struct App {
    bus: Option<zbus::blocking::Connection>,
    root: PathBuf,
    data: PathBuf,
    begun: Instant,
    host: Host,
    jobs: OnceLock<Jobs>,
    tray: OnceLock<Tray>,
    now: Mutex<Now>,
    asks: Sender<Ask>,
    /// The window will hear of it.
    told: AtomicBool,
    /// The user has closed the window, though there is no tray.
    away: AtomicBool,
}

static APP: OnceLock<Arc<App>> = OnceLock::new();

thread_local! {
    static WINDOW: RefCell<Option<Window>> = const { RefCell::new(None) };
}

fn on_main(f: impl FnOnce() + Send + 'static) {
    glib::MainContext::default().invoke(f);
}

/// "Install the GNOME extension first", if that is what is missing.
fn first(bridge: State) -> Option<String> {
    let what = match bridge {
        State::None => "Install",
        State::Off => "Turn on",
        State::Broken => "Repair",
        State::Wait => return Some("Log out to finish".into()),
        State::On => return None,
    };
    Some(format!("{what} the {} first", parts::bridge().name()))
}

fn view(now: &Now, told: Option<&halcyon_jobs::wire::Now>, jobs: Vec<Shown>) -> View {
    let running = now.pid.is_some() || told.is_some();
    let bridge = now.parts.get(&parts::bridge()).map_or(State::On, |l| l.state);
    let sub = if let Some(b) = now.busy {
        (b.into(), false)
    } else if let Some(t) = now.trouble.clone().filter(|_| !running) {
        (t, true)
    } else if running {
        match bridge {
            State::None => (format!("The {} is not installed", parts::bridge().name()), true),
            State::Off => (format!("The {} is off", parts::bridge().name()), true),
            _ => (told.map(|t| t.runtime.clone()).filter(|r| !r.is_empty()).or(now.runtime.map(Into::into)).unwrap_or_default(), false),
        }
    } else if let Some(f) = first(bridge) {
        (f, false)
    } else {
        (now.runtime.map_or("Start Monado or SteamVR first".into(), |r| format!("{r} is ready")), false)
    };
    let go = match () {
        () if now.busy.is_some() => Go::Busy,
        () if running || (now.runtime.is_some() && first(bridge).is_none()) => Go::Ready,
        () => Go::No,
    };
    View {
        running,
        sub,
        go,
        windows: told.map_or(0, |t| t.windows),
        parts: parts::all().into_iter().map(|p| {
            let (look, working) = (now.parts.get(&p).cloned().unwrap_or_default(), now.working == Some(p));
            let shown = p != parts::all()[1] || working || look.state != State::None || look.trouble.is_some();
            Row { look, working, shown }
        }).collect(),
        jobs,
        no_tray: now.tray == Some(false),
    }
}

fn menu(v: &View) -> Vec<Item> {
    let mut m = vec![Item::new(SHOW, "Show launcher", true), Item::new(GO, if v.running { "Restart Halcyon" } else { "Launch Halcyon" }, v.go == Go::Ready)];
    if v.running {
        m.push(Item::new(EXIT, "Exit Halcyon", v.go != Go::Busy));
    }
    m.push(Item::new(RECALL, "Recall windows", v.windows > 0));
    let active: Vec<_> = v.jobs.iter().filter(|j| !matches!(j.state, Job::Failed(_))).collect();
    let inside = active.iter().map(|j| Item::new(CANCEL + (j.id % 1_000_000) as i32, format!("Cancel {}", j.label), true)).collect();
    let label = if active.is_empty() { "Jobs".to_owned() } else { format!("Jobs ({})", active.len()) };
    m.push(Item { inside, ..Item::new(JOBS, label, !active.is_empty()) });
    m.push(Item::new(LINE, "", true));
    m.push(Item::new(QUIT, "Quit", true));
    m
}

impl App {
    fn view(&self) -> View {
        let now = self.now.lock().unwrap().clone();
        let told = self.host.now().map(|(_, n)| n);
        view(&now, told.as_ref(), self.jobs.get().map(Jobs::shown).unwrap_or_default())
    }

    fn set(&self, change: impl FnOnce(&mut Now)) {
        change(&mut self.now.lock().unwrap());
        self.refresh();
    }

    fn refresh(&self) {
        // One is enough for all that happens until then.
        if !self.told.swap(true, Ordering::SeqCst) {
            on_main(|| {
                let Some(app) = APP.get() else { return };
                app.told.store(false, Ordering::SeqCst);
                app.show();
            });
        }
    }

    fn show(&self) {
        let v = self.view();
        if let Some(t) = self.tray.get() {
            t.set(menu(&v));
        }
        let hidden = WINDOW.with_borrow(|w| {
            let open = w.as_ref().filter(|w| w.visible());
            if let Some(w) = open {
                w.show(&v);
            }
            open.is_none()
        });
        // Nobody could find it any more, and it has nothing left to do.
        if hidden && v.no_tray && self.away.load(Ordering::SeqCst) && !v.running && !self.active() {
            quit();
        }
    }

    fn active(&self) -> bool {
        self.jobs.get().is_some_and(Jobs::active)
    }

    fn look(&self, parts: &Parts) {
        let all = parts::all().into_iter().map(|p| (p, parts.look(p))).collect();
        let (pid, runtime) = (vr::running(), vr::runtime());
        self.set(|n| (n.parts, n.pid, n.runtime) = (all, pid, runtime));
    }

    fn begin(&self, with: Option<Environment>) {
        let mut child = match vr::start(&self.root, with) {
            Ok(c) => c,
            Err(e) => return self.set(|n| n.trouble = Some(format!("Halcyon can't be started: {e}"))),
        };
        let end = Instant::now() + STARTS;
        while vr::running().is_none() && Instant::now() < end && matches!(child.try_wait(), Ok(None)) {
            std::thread::sleep(Duration::from_millis(50));
        }
        thread("halcyon", move || {
            let ended = child.wait();
            let Some(app) = APP.get() else { return };
            // When we end it, it says so by itself.
            if !ended.is_ok_and(|s| s.success()) && app.now.lock().unwrap().busy.is_none() {
                app.now.lock().unwrap().trouble = Some("Halcyon stopped unexpectedly".into());
            }
            let _ = app.asks.send(Ask::Look);
        });
    }

    /// Ends the one that runs, if any, and starts one.
    fn change(self: &Arc<Self>, start: bool) {
        let me = self.clone();
        {
            let mut n = self.now.lock().unwrap();
            if n.busy.is_some() {
                return;
            }
            n.busy = Some(if start { "Starting" } else { "Ending" });
            n.trouble = None;
        }
        self.refresh();
        thread("change", move || {
            let pid = me.host.now().map(|h| h.0).or_else(vr::running);
            let with = pid.and_then(vr::environment);
            if let Some(pid) = pid {
                vr::end(pid);
            }
            if start {
                me.begin(with);
            }
            let (pid, runtime) = (vr::running(), vr::runtime());
            me.set(|n| {
                (n.busy, n.pid, n.runtime) = (None, pid, runtime);
                if start && pid.is_none() && n.trouble.is_none() {
                    n.trouble = Some("Halcyon stopped unexpectedly".into());
                }
            });
        });
    }
}

/// Only on the main thread.
pub fn act(what: Act) {
    let Some(app) = APP.get() else { return };
    match what {
        Act::Go => app.change(true),
        Act::Exit => app.change(false),
        Act::Recall => app.host.recall(),
        Act::Data => open(&app.data),
        Act::Set(part, want) => {
            let _ = app.asks.send(Ask::Set(part, want));
        }
        Act::Cancel(id) => app.jobs.get().into_iter().for_each(|j| j.cancel(id)),
        Act::Retry(id) => app.jobs.get().into_iter().for_each(|j| j.retry(id)),
        Act::Quit if app.active() => {
            show(None);
            let n = app.view().jobs.iter().filter(|j| !matches!(j.state, Job::Failed(_))).count().max(1);
            WINDOW.with_borrow(|w| w.iter().for_each(|w| w.ask_quit(n)));
        }
        Act::Quit | Act::QuitNow => quit(),
    }
}

static SIGNALS: AtomicI32 = AtomicI32::new(-1);

extern "C" fn on_signal(_: libc::c_int) {
    unsafe { libc::write(SIGNALS.load(Ordering::SeqCst), [0u8].as_ptr().cast(), 1) };
}

/// Asked to end, as at a logout, it cleans up first.
fn on_signals() {
    let Ok((mut read, write)) = std::io::pipe() else { return };
    SIGNALS.store(write.into_raw_fd(), Ordering::SeqCst);
    for s in [libc::SIGTERM, libc::SIGINT] {
        unsafe { libc::signal(s, on_signal as *const () as libc::sighandler_t) };
    }
    thread("signals", move || {
        if read.read_exact(&mut [0]).is_ok() {
            quit();
        }
    });
}

fn quit() {
    if let Some(j) = APP.get().and_then(|a| a.jobs.get()) {
        j.stop_all();
    }
    if let Some(s) = halcyon_jobs::wire::socket() {
        let _ = std::fs::remove_file(s);
    }
    std::process::exit(0);
}

/// In the user's file manager.
fn open(folder: &std::path::Path) {
    let done = std::fs::create_dir_all(folder).map_err(|e| e.to_string()).and_then(|()| {
        let with = gtk::gdk::Display::default().map(|d| d.app_launch_context());
        if let Some(w) = &with {
            // That is only for our own window.
            w.unsetenv("GSK_RENDERER");
        }
        gio::AppInfo::launch_default_for_uri(&gio::File::for_path(folder).uri(), with.as_ref()).map_err(|e| e.to_string())
    });
    if let (Err(why), Some(app)) = (done, APP.get()) {
        log::warn!("the data folder can't be opened: {why}");
        app.tell("The data folder can't be opened", &why);
    }
}

/// The user closes the window. True: it is only hidden.
pub fn closing() -> bool {
    let Some(app) = APP.get() else { return false };
    let v = app.view();
    if app.now.lock().unwrap().tray == Some(true) {
        return true;
    }
    if !v.running && !app.active() {
        quit();
    }
    app.away.store(true, Ordering::SeqCst);
    app.tell("The launcher stays open", "It ends when Halcyon and its jobs do. Start it again to see it.");
    true
}

/// Shows the window. `token`: with which it may come to the front.
fn show(token: Option<String>) {
    let Some(app) = APP.get() else { return };
    // At the start, it waits a moment for how things stand, rather than show it wrong first.
    if app.begun.elapsed() < FIRST && app.now.lock().unwrap().parts.is_empty() {
        glib::timeout_add_local_once(Duration::from_millis(10), || show(token));
        return;
    }
    app.away.store(false, Ordering::SeqCst);
    WINDOW.with_borrow_mut(|w| {
        if w.is_none() {
            if let Err(e) = gtk::init() {
                return log::error!("no window: {e}");
            }
            *w = Some(Window::new());
            glib::timeout_add_local(LOOKS, || {
                if WINDOW.with_borrow(|w| w.as_ref().is_some_and(Window::visible)) {
                    let _ = APP.get().map(|a| a.asks.send(Ask::Look));
                }
                glib::ControlFlow::Continue
            });
        }
        if let Some(w) = w {
            w.show(&app.view());
            w.present(token.as_deref());
        }
    });
    let _ = app.asks.send(Ask::Look);
}

impl World for App {
    fn changed(&self) {
        self.refresh();
    }

    fn tell(&self, title: &str, text: &str) {
        if let Some(b) = &self.bus {
            notify(b, title, text);
        }
    }

    fn videos(&self) -> PathBuf {
        glib::user_special_dir(glib::UserDirectory::Videos).unwrap_or_else(|| glib::home_dir().join("Videos")).join("Halcyon")
    }
}

impl Owner for App {
    fn chosen(&self, id: i32) {
        on_main(move || match id {
            SHOW => show(None),
            GO => act(Act::Go),
            EXIT => act(Act::Exit),
            RECALL => act(Act::Recall),
            QUIT => act(Act::Quit),
            id if id > CANCEL => act(Act::Cancel((id - CANCEL) as u64)),
            _ => {}
        });
    }

    fn activated(&self) {
        on_main(|| show(None));
    }

    fn menu(&self) -> Vec<Item> {
        {
            let mut n = self.now.lock().unwrap();
            (n.pid, n.runtime) = (vr::running(), vr::runtime());
        }
        menu(&self.view())
    }

    fn tray(&self, there: bool) {
        let before = std::mem::replace(&mut self.now.lock().unwrap().tray, Some(there));
        if !there && before != Some(false) {
            // Without a tray, this is the only way to it.
            on_main(|| show(None));
        }
        self.refresh();
    }
}

/// Runs until it is quit. `hidden`: only in the tray.
pub fn run(hidden: bool, places: Places, socket: &std::path::Path, token: Option<String>) -> Result<(), String> {
    let bus = zbus::blocking::Connection::session().inspect_err(|e| log::warn!("no session bus: {e}")).ok();
    let (asks, asked) = mpsc::channel();
    let icons = places.root.join("data/icons/tray").display().to_string();
    let app = Arc::new(App {
        bus: bus.clone(),
        root: places.root.clone(),
        data: places.own_data(),
        begun: Instant::now(),
        host: Host::default(),
        jobs: OnceLock::new(),
        tray: OnceLock::new(),
        now: Mutex::default(),
        asks,
        told: AtomicBool::new(false),
        away: AtomicBool::new(false),
    });
    let _ = APP.set(app.clone());
    let cache = std::env::var_os("XDG_CACHE_HOME").map(PathBuf::from).filter(|p| p.is_absolute()).unwrap_or_else(|| glib::home_dir().join(".cache"));
    let jobs = Jobs::new(app.clone(), Temp::spawn(cache.join("halcyon/temporary")), halcyon_jobs::convert::work::RESERVE);
    let _ = app.jobs.set(jobs.clone());
    let me = app.clone();
    let changed = move || {
        // An older crash is of no interest when it runs again.
        if me.host.now().is_some() {
            me.now.lock().unwrap().trouble = None;
        }
        me.refresh();
        let _ = me.asks.send(Ask::Look);
    };
    let server = Server { jobs, host: app.host.clone(), changed: Box::new(changed), show: Box::new(|t| on_main(move || show(t))) };
    server.serve(socket).map_err(|e| format!("no socket: {e}"))?;

    let me = app.clone();
    let mut parts = Parts::new(places, bus.clone());
    thread("parts", move || loop {
        me.look(&parts);
        // Halcyon may still be ending, or a part waits for another program to do so.
        let soon = parts.waits() || (me.now.lock().unwrap().pid.is_some() && me.host.now().is_none());
        let ask = if soon { asked.recv_timeout(LOOKS) } else { asked.recv().map_err(|_| RecvTimeoutError::Disconnected) };
        match ask {
            Ok(Ask::Set(part, want)) => {
                me.set(|n| n.working = Some(part));
                parts.set(part, want);
                me.now.lock().unwrap().working = None;
            }
            Ok(Ask::Look) | Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return,
        }
        parts.catch_up();
    });

    match bus.map(|b| Tray::new(b, icons, app.clone())) {
        Some(Ok(t)) => drop(app.tray.set(t)),
        _ => app.tray(false),
    }
    if !hidden {
        show(token);
    }
    on_signals();
    glib::MainLoop::new(None, false).run();
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn now(bridge: State, runtime: Option<&'static str>) -> Now {
        Now { runtime, parts: [(parts::bridge(), Look { state: bridge, ..Look::default() })].into(), ..Now::default() }
    }

    #[test]
    fn it_says_what_is_to_be_done_first() {
        let say = |n: &Now| {
            let v = view(n, None, vec![]);
            (v.sub.0, v.go)
        };
        let bridge = parts::bridge().name();
        assert_eq!(say(&now(State::On, Some("Monado"))), ("Monado is ready".into(), Go::Ready));
        assert_eq!(say(&now(State::On, None)), ("Start Monado or SteamVR first".into(), Go::No));
        assert_eq!(say(&now(State::None, Some("Monado"))), (format!("Install the {bridge} first"), Go::No));
        assert_eq!(say(&now(State::Wait, Some("Monado"))), ("Log out to finish".into(), Go::No));
        assert_eq!(say(&Now { busy: Some("Starting"), ..now(State::On, Some("Monado")) }).1, Go::Busy);
        // It can be ended and started again, whatever is missing.
        let v = view(&Now { pid: Some(1), ..now(State::Off, None) }, None, vec![]);
        assert_eq!((v.running, v.sub.1, v.go), (true, true, Go::Ready));
    }

    #[test]
    fn the_other_bridge_is_shown_if_it_is_there() {
        let shown = |n: &Now| view(n, None, vec![]).parts.iter().map(|r| r.shown).collect::<Vec<_>>();
        let mut n = now(State::None, None);
        assert_eq!(shown(&n), [true, false, true, true, true]);
        n.parts.insert(parts::all()[1], Look { state: State::Off, ..Look::default() });
        assert_eq!(shown(&n), [true; 5]);
        // Whether that one is on has nothing to do with starting here.
        assert_eq!(view(&Now { runtime: Some("Monado"), ..n }, None, vec![]).go, Go::No);
    }

    #[test]
    fn the_menu_has_what_can_be_done() {
        let told = halcyon_jobs::wire::Now { runtime: "Monado".into(), windows: 2 };
        let job = |id, state| Shown { id, label: format!("{id}.mp4"), state };
        let v = view(&now(State::On, None), Some(&told), vec![job(4, Job::Running(None)), job(5, Job::Failed("x".into()))]);
        let m = menu(&v);
        let labels: Vec<_> = m.iter().map(|i| (i.label.as_str(), i.enabled)).collect();
        assert_eq!(labels, [("Show launcher", true), ("Restart Halcyon", true), ("Exit Halcyon", true), ("Recall windows", true), ("Jobs (1)", true), ("", true), ("Quit", true)]);
        assert_eq!(m[4].inside, [Item::new(CANCEL + 4, "Cancel 4.mp4", true)]);
        let off = menu(&view(&now(State::On, None), None, vec![]));
        assert_eq!(off.iter().filter(|i| !i.enabled).count(), 3, "launch, recall and jobs");
    }
}
