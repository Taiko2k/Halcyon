//! How things stand, and what the user can do about it. The window and the tray show the same.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::io::Read;
use std::os::fd::IntoRawFd;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicI32, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, OnceLock, TryLockError};
use std::time::{Duration, Instant};

use gtk::prelude::*;
use gtk::{gio, glib};
use halcyon_audio::recovery;
use halcyon_jobs::temp::Temp;

use crate::config::{Config, HALCYON, OpenVr, Runtime};
use crate::devices::{self, Device, Link};
use crate::jobs::{Jobs, Shown, State as Job, World, thread};
use crate::overlays::Overlay;
use crate::parts::{self, Look, Part, Parts, Places, State, Want};
use crate::plugins::{self, Plugin};
use crate::runtime::{self, STOP, STOPPED, Session, Started};
use crate::server::{Host, Server};
use crate::steam::{self, Games};
use crate::tray::{Item, Owner, Tray, notify};
use crate::vr::{self, Environment};
use crate::window::Window;

/// While the window is open, things are looked at this often.
const LOOKS: Duration = Duration::from_secs(2);
/// It has started when it is there by then.
const STARTS: Duration = Duration::from_secs(10);

/// The window waits no longer than this for the first look.
const FIRST: Duration = Duration::from_millis(700);
/// Settings are saved when they have not changed for this long.
const SAVES: Duration = Duration::from_millis(400);

/// With "VR audio" on: a Halcyon that starts waits no longer for the audio.
const HANDS_OVER: Duration = Duration::from_millis(300);
/// The desktop's audio, chosen in Halcyon for so long, switches "VR audio" off.
const CHOSEN: Duration = Duration::from_secs(3);
/// Putting the audio back takes a second or so.
const SOUND_ENDS: Duration = Duration::from_secs(10);

const SHOW: i32 = 1;
const GO: i32 = 2;
const HALCYON_AGAIN: i32 = 3;
const RECALL: i32 = 4;
const JOBS: i32 = 5;
const QUIT: i32 = 6;
const LINE: i32 = 7;
/// And the number of the job.
const CANCEL: i32 = 1000;

#[derive(Clone, Debug)]
pub enum Act {
    Launch,
    Stop,
    /// VR, with the settings as they are now.
    Restart,
    RestartHalcyon,
    Plugin(String, bool),
    Runtime(Runtime),
    OpenVr(OpenVr),
    /// A setting of Monado, by its variable. None: as Monado has it.
    Value(&'static str, Option<String>),
    Variables(Vec<(String, String)>),
    /// The settings of a page; true for the advanced ones.
    Reset(bool),
    Recall,
    /// Applies the profile for VR, or puts the desktop's audio back.
    VrAudio(bool),
    /// Opens the folder with Halcyon's data.
    Data,
    Set(Part, Want),
    /// Lets Steam's games find Monado.
    SteamGames,
    Cancel(u64),
    Retry(u64),
    Quit,
    QuitNow,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Vr {
    Off,
    Starting,
    Stopping,
    /// And whether it was started here.
    On(bool),
}

/// Of a part.
pub struct Row {
    pub look: Look,
    /// It is being changed.
    pub working: bool,
    /// The other desktop's bridge is only of interest if it is there.
    pub shown: bool,
}

/// Of a plugin.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Extra {
    pub id: String,
    pub name: String,
    pub about: String,
    pub icon: String,
    pub on: bool,
    pub there: bool,
    pub trouble: Option<String>,
}

/// What can be done at once about the bridge to the desktop, on the main page.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Fix {
    pub label: &'static str,
    pub want: Want,
    pub working: bool,
}

pub struct View {
    pub vr: Vr,
    pub config: Config,
    pub there: There,
    /// What went wrong, or what is missing.
    pub notice: Option<String>,
    /// The runtime that runs doesn't say which devices there are.
    pub deviceless: bool,
    pub devices: Vec<Device>,
    /// Halcyon, then what starts with the chosen runtime.
    pub plugins: Vec<Extra>,
    /// For Halcyon, the first of them.
    pub fix: Option<Fix>,
    /// All but Halcyon can't be changed while SteamVR runs.
    pub locked: bool,
    /// The headset's display modes, once Monado has listed them.
    pub modes: Vec<String>,
    /// VR runs with other settings than these.
    pub stale: bool,
    /// Halcyon runs.
    pub running: bool,
    pub windows: usize,
    /// The profile for VR is applied rather than the desktop's audio, whether VR runs or not.
    pub vr_audio: bool,
    /// Halcyon runs, but can't be told to change it.
    pub audio_fixed: bool,
    pub parts: Vec<Row>,
    /// With Monado chosen.
    pub games: Games,
    pub games_trouble: Option<String>,
    pub jobs: Vec<Shown>,
    pub no_tray: bool,
}

impl View {
    pub fn can_launch(&self) -> bool {
        self.vr == Vr::Off && self.there.has(self.config.runtime)
    }
}

/// What is installed.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct There {
    pub monado: bool,
    pub wivrn: bool,
    pub steamvr: bool,
    /// As in [`OpenVr::ALL`].
    pub openvr: [bool; 2],
}

impl There {
    pub fn has(self, runtime: Runtime) -> bool {
        match runtime {
            Runtime::Monado => self.monado,
            Runtime::Wivrn => self.wivrn,
            Runtime::SteamVr => self.steamvr,
        }
    }
}

impl Now {
    /// SteamVR is chosen and knows Halcyon: then SteamVR's setting says whether Halcyon starts.
    fn registered(&self) -> Option<State> {
        let state = self.parts.get(&Part::SteamVr)?.state;
        (self.config.runtime == Runtime::SteamVr && matches!(state, State::On | State::Off)).then_some(state)
    }
}

#[derive(Clone, Default)]
struct Now {
    /// Halcyon's.
    pid: Option<i32>,
    runtime: Option<Runtime>,
    /// The VR that was started here.
    started: Option<Started>,
    modes: Vec<String>,
    devices: Vec<Device>,
    config: Config,
    there: There,
    /// For Monado. SteamVR starts its overlays itself.
    plugins: Vec<Plugin>,
    overlays: Vec<Overlay>,
    parts: BTreeMap<Part, Look>,
    working: Option<Part>,
    games: Games,
    games_trouble: Option<String>,
    /// VR is being started or ended.
    busy: Option<Vr>,
    /// Halcyon is being ended, so that is no trouble.
    ending: bool,
    /// The user has switched "VR audio" on: it outlives Halcyon, but not the launcher.
    vr_audio: bool,
    trouble: Option<String>,
    /// Of the plugins, Halcyon's among them.
    troubles: BTreeMap<String, String>,
    tray: Option<bool>,
}

/// Of the thread that looks after the audio.
enum Sound {
    /// "VR audio" was switched.
    Choose(bool),
    /// The launcher ends.
    End(Sender<()>),
}

enum Ask {
    Look,
    Set(Part, Want),
    SteamGames,
    /// One of SteamVR's, by its key.
    Overlay(String, bool),
}

pub struct App {
    bus: Option<zbus::blocking::Connection>,
    root: PathBuf,
    data: PathBuf,
    home: PathBuf,
    config: PathBuf,
    /// Where all programs have their data, and where the choices are kept.
    shared: PathBuf,
    settings: PathBuf,
    /// SteamVR's, which knows where trackers are worn.
    steamvr: Option<PathBuf>,
    begun: Instant,
    host: Host,
    jobs: OnceLock<Jobs>,
    tray: OnceLock<Tray>,
    now: Mutex<Now>,
    /// Taken for as long as something is started or ended: never by the thread of the window.
    session: Mutex<Session>,
    asks: Sender<Ask>,
    sound: Sender<Sound>,
    /// The choices are still to be saved.
    unsaved: AtomicBool,
    /// The window will hear of it.
    told: AtomicBool,
    /// The window is open, so the devices are of interest.
    seen: AtomicBool,
    /// The user has closed the window, though there is no tray.
    away: AtomicBool,
}

static APP: OnceLock<Arc<App>> = OnceLock::new();

thread_local! {
    static WINDOW: RefCell<Option<Window>> = const { RefCell::new(None) };
    static SAVE: RefCell<Option<glib::SourceId>> = const { RefCell::new(None) };
}

fn on_main(f: impl FnOnce() + Send + 'static) {
    glib::MainContext::default().invoke(f);
}

fn fix(bridge: State, working: bool) -> Option<Fix> {
    let (label, want) = match bridge {
        State::None => ("Install", Want::Installed),
        State::Off => ("Turn on", Want::On),
        State::Broken => ("Repair", Want::Installed),
        State::Wait | State::On => return None,
    };
    Some(Fix { label, want, working })
}

/// "Install the GNOME extension first", if that is what is missing, or why that failed.
fn first(bridge: &Look, fix: Option<Fix>) -> Option<String> {
    match fix {
        Some(Fix { working: true, .. }) => Some("One moment".into()),
        Some(f) => Some(bridge.trouble.clone().unwrap_or_else(|| format!("{} the {} first", f.label, parts::bridge().name()))),
        // GNOME looks for new extensions, and new versions of them, only at a login.
        None if bridge.state == State::Wait => Some("Installed. Log out and back in to finish".into()),
        None => bridge.old.then(|| "Log out and back in to apply the update".into()),
    }
}

fn view(now: &Now, told: Option<&halcyon_jobs::wire::Now>, jobs: Vec<Shown>) -> View {
    let running = now.pid.is_some() || told.is_some();
    let vr = now.busy.unwrap_or(if now.runtime.is_some() { Vr::On(now.started.is_some()) } else { Vr::Off });
    let missing = || (!now.there.has(now.config.runtime)).then(|| format!("{} isn't installed", now.config.runtime.name()));
    let notice = match vr {
        Vr::Off => now.trouble.clone().or_else(missing),
        _ => None,
    };
    let bridge = now.parts.get(&parts::bridge()).cloned().unwrap_or(Look { state: State::On, ..Look::default() });
    let fix = fix(bridge.state, now.working == Some(parts::bridge()));
    let halcyon = Extra {
        id: HALCYON.into(),
        name: "Halcyon Dashboard".into(),
        about: String::new(),
        icon: String::new(),
        there: true,
        // It may have been started elsewhere, or have ended.
        on: if matches!(vr, Vr::On(_)) || running { running } else { now.registered().map_or_else(|| now.config.has(HALCYON), |s| s == State::On) },
        // What the button is for is said before anything else.
        trouble: first(&bridge, fix).filter(|_| fix.is_some()).or_else(|| now.troubles.get(HALCYON).cloned().filter(|_| !running)).or_else(|| first(&bridge, fix)).or_else(|| {
            now.registered()?;
            now.parts.get(&Part::SteamVr)?.trouble.clone()
        }),
    };
    let steamvr = now.config.runtime == Runtime::SteamVr;
    let plugins = now.plugins.iter().map(|p| Extra {
        id: p.id.clone(),
        name: p.name.clone(),
        about: p.about.clone(),
        icon: p.icon.clone(),
        // The choice is kept for when it is there again.
        on: p.there && now.config.has(&p.id),
        there: p.there,
        trouble: now.troubles.get(&p.id).cloned(),
    });
    let overlays = now.overlays.iter().map(|o| Extra {
        id: o.key.clone(),
        name: o.name.clone(),
        about: o.about.clone(),
        // Few have a picture of their own, but the same program may be a plugin, too.
        icon: Some(&o.icon).filter(|i| !i.is_empty()).or_else(|| Some(&now.plugins.iter().find(|p| p.name.eq_ignore_ascii_case(&o.name))?.icon)).cloned().unwrap_or_default(),
        on: o.on,
        there: true,
        trouble: now.troubles.get(&o.key).cloned(),
    });
    let others: Vec<_> = if steamvr { overlays.collect() } else { plugins.collect() };
    View {
        vr,
        notice,
        deviceless: now.runtime == Some(Runtime::SteamVr),
        devices: now.devices.clone(),
        plugins: std::iter::once(halcyon).chain(others).collect(),
        fix,
        locked: steamvr && now.runtime == Some(Runtime::SteamVr),
        modes: now.modes.clone(),
        stale: now.busy.is_none() && now.started.as_ref().is_some_and(|s| s.runtime != now.config.runtime || (s.runtime == Runtime::Monado && s.with != now.config.environment())),
        config: now.config.clone(),
        there: now.there,
        running,
        windows: told.map_or(0, |t| t.windows),
        vr_audio: told.and_then(|t| t.desktop_audio).map_or(now.vr_audio, |desktop| !desktop),
        audio_fixed: running && told.is_none_or(|t| t.desktop_audio.is_none()),
        parts: parts::all().into_iter().map(|p| {
            let (look, working) = (now.parts.get(&p).cloned().unwrap_or_default(), now.working == Some(p));
            let shown = p != parts::all()[1] || working || look.state != State::None || look.trouble.is_some();
            Row { look, working, shown }
        }).collect(),
        games: if steamvr { Games::Ready } else { now.games },
        games_trouble: now.games_trouble.clone(),
        jobs,
        no_tray: now.tray == Some(false),
    }
}

/// "Launch VR (Monado)"
pub fn named(what: &str, runtime: Runtime) -> String {
    format!("{what} VR ({})", runtime.name())
}

fn menu(v: &View) -> Vec<Item> {
    let go = match v.vr {
        Vr::Off => Item::new(GO, named("Launch", v.config.runtime), v.can_launch()),
        Vr::Starting | Vr::On(_) => Item::new(GO, "Stop VR", v.vr != Vr::On(false)),
        Vr::Stopping => Item::new(GO, "Stop VR", false),
    };
    let mut m = vec![Item::new(SHOW, "Show launcher", true), go];
    if v.running {
        m.push(Item::new(HALCYON_AGAIN, "Restart Halcyon", matches!(v.vr, Vr::On(_) | Vr::Off)));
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

/// Waits for it, and then has a look.
fn wait_for(mut child: std::process::Child) {
    thread("child", move || {
        let _ = child.wait();
        if let Some(app) = APP.get() {
            let _ = app.asks.send(Ask::Look);
        }
    });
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
            // Never at once: this may be the window itself, in the middle of something.
            glib::idle_add_full(glib::Priority::DEFAULT, || {
                let Some(app) = APP.get() else { return glib::ControlFlow::Break };
                app.told.store(false, Ordering::SeqCst);
                app.show();
                glib::ControlFlow::Break
            });
        }
    }

    fn show(&self) {
        self.host.ours(self.now.lock().unwrap().started.is_some());
        let v = self.view();
        if let Some(t) = self.tray.get() {
            t.set(menu(&v));
        }
        let hidden = WINDOW.with_borrow(|w| {
            let open = w.as_ref().filter(|w| w.visible());
            if let Some(w) = open {
                w.show(&v);
            }
            self.seen.store(open.is_some(), Ordering::SeqCst);
            open.is_none()
        });
        // Nobody could find it any more, and it has nothing left to do.
        if hidden && v.no_tray && self.away.load(Ordering::SeqCst) && !v.running && v.vr == Vr::Off && !self.active() {
            quit();
        }
    }

    /// VR that was started here runs, or is about to.
    fn ours(&self) -> bool {
        let n = self.now.lock().unwrap();
        n.started.is_some() || n.busy.is_some()
    }

    fn active(&self) -> bool {
        self.jobs.get().is_some_and(Jobs::active)
    }

    fn look(&self, parts: &Parts) {
        let all = parts::all().into_iter().map(|p| (p, parts.look(p))).collect();
        let there = There {
            monado: runtime::monado(&self.shared).is_some(),
            wivrn: runtime::wivrn().is_some(),
            steamvr: runtime::steamvr(&self.home, &self.shared),
            openvr: OpenVr::ALL.map(|o| runtime::openvr(o, &self.shared).is_some()),
        };
        let found = plugins::find(&plugins::folders(&self.shared));
        let overlays = parts.overlays();
        let games = if runtime::steam(&self.home, &self.shared).is_empty() { Games::Ready } else { steam::games(&self.config) };
        self.set(|n| (n.parts, n.there, n.plugins, n.overlays, n.games) = (all, there, found, overlays, games));
        // Something is being started or ended otherwise, and tells of it itself.
        match self.session.try_lock() {
            Ok(mut s) => self.check(&mut s),
            Err(TryLockError::Poisoned(e)) => self.check(&mut e.into_inner()),
            Err(TryLockError::WouldBlock) => {}
        }
    }

    /// Looks after the audio: "VR audio", and what a Halcyon that crashed has left.
    fn sound(&self, asked: &mpsc::Receiver<Sound>) {
        let mut watch = recovery::Watch::default();
        let mut last = Ok(recovery::Found::Nothing);
        let mut keeper = recovery::Keeper::new();
        let (mut on, mut trouble) = (false, None);
        let mut desktop_since = None;
        loop {
            // Halcyon's own audio page can choose the desktop's audio, too.
            let desktop = on && self.host.now().is_some_and(|(_, told)| told.desktop_audio == Some(true));
            desktop_since = desktop.then(|| desktop_since.unwrap_or_else(Instant::now));
            if desktop_since.is_some_and(|t| t.elapsed() >= CHOSEN) {
                on = false;
                self.set(|n| n.vr_audio = false);
            }
            if let Some(k) = &mut keeper {
                let failed = k.look(on, vr::alive).err();
                if failed != trouble {
                    if let Some(e) = &failed {
                        log::warn!("VR audio: {e}");
                    }
                    trouble = failed;
                }
            }
            // While it is held, nothing is left of others, and a Halcyon that starts waits for us.
            let holds = keeper.as_ref().is_some_and(recovery::Keeper::holds);
            if !holds {
                // It says itself that it runs, unless it is older than that.
                let found = watch.look(vr::alive).map_err(|e| e.to_string());
                if found != last {
                    match &found {
                        Ok(recovery::Found::Restored) => log::info!("the desktop's audio is as it was before Halcyon"),
                        Ok(recovery::Found::Partly) => log::warn!("not all of the desktop's audio could be put back yet"),
                        Err(e) => log::warn!("the desktop's audio: {e}"),
                        _ => {}
                    }
                    last = found;
                }
            }
            match asked.recv_timeout(if holds { HANDS_OVER } else { recovery::LOOKS }) {
                Ok(Sound::Choose(vr)) => (on, desktop_since) = (vr, None),
                Ok(Sound::End(done)) => {
                    // A Halcyon that wasn't started here goes on, and puts the audio back itself.
                    if let Some(Err(e)) = keeper.take().map(|mut k| k.look(false, vr::alive)) {
                        log::warn!("VR audio: {e}");
                    }
                    on = false;
                    let _ = done.send(());
                }
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => return,
            }
        }
    }

    /// Switches "VR audio" off, as the launcher ends.
    fn end_sound(&self) {
        let (done, wait) = mpsc::channel();
        if self.sound.send(Sound::End(done)).is_ok() && wait.recv_timeout(SOUND_ENDS).is_err() {
            log::warn!("the desktop's audio was not put back in time");
        }
    }

    /// How VR stands.
    fn check(&self, s: &mut Session) {
        let ended = s.tidy(&self.after(s));
        s.learn();
        // SteamVR has its own ways to say so, and to be ended.
        let why = ended.filter(|r| r.openxr()).map(|r| s.why_of(r));
        self.publish(s);
        if why.is_some() {
            self.set(|n| n.trouble = why.filter(|_| n.runtime.is_none()));
        }
    }

    fn publish(&self, s: &Session) {
        let (pid, runtime, started, modes) = (vr::running(), runtime::running(), s.started(), s.modes());
        self.set(|n| {
            (n.pid, n.runtime, n.started, n.modes) = (pid, runtime, started, modes);
            if runtime != Some(Runtime::Monado) {
                n.devices.clear();
            }
        });
    }

    /// Starts Halcyon. `with`: as it was started before.
    fn begin(&self, with: Option<Environment>) {
        self.set(|n| drop(n.troubles.remove(HALCYON)));
        let trouble = |why: String| self.set(|n| drop(n.troubles.insert(HALCYON.into(), why)));
        let mut child = match vr::start(&self.root, with) {
            Ok(c) => c,
            Err(e) => return trouble(format!("Halcyon can't be started: {e}")),
        };
        let end = Instant::now() + STARTS;
        while vr::running().is_none() && Instant::now() < end && matches!(child.try_wait(), Ok(None)) {
            std::thread::sleep(Duration::from_millis(50));
        }
        thread("halcyon", move || {
            let ended = child.wait();
            let Some(app) = APP.get() else { return };
            // When we end it, that is no news.
            if !ended.is_ok_and(|s| s.success()) && !app.now.lock().unwrap().ending {
                app.now.lock().unwrap().troubles.insert(HALCYON.into(), vr::why());
            }
            let _ = app.asks.send(Ask::Look);
        });
    }

    /// Ends Halcyon, if it runs. Returns what it was started with.
    fn end(&self) -> Option<Environment> {
        let pid = self.host.now().map(|h| h.0).or_else(vr::running)?;
        let with = vr::environment(pid);
        self.now.lock().unwrap().ending = true;
        vr::end(pid);
        with
    }

    /// Does something with VR that takes a while.
    fn work(self: &Arc<Self>, busy: Option<Vr>, what: impl FnOnce(&Arc<App>, &mut Session) -> Result<(), String> + Send + 'static) {
        {
            let mut n = self.now.lock().unwrap();
            if n.busy.is_some() {
                return;
            }
            if busy.is_some() {
                n.busy = busy;
                n.trouble = None;
            }
        }
        STOP.store(false, Ordering::SeqCst);
        self.refresh();
        let me = self.clone();
        thread("change", move || {
            let mut s = me.session.lock().unwrap_or_else(|e| e.into_inner());
            let done = what(&me, &mut s);
            {
                let mut n = me.now.lock().unwrap();
                n.ending = false;
                if busy.is_some() {
                    n.busy = None;
                }
                if let Err(why) = done && why != STOPPED {
                    n.trouble = Some(why);
                }
            }
            me.publish(&s);
        });
    }

    fn launch(&self, s: &mut Session) -> Result<(), String> {
        let config = self.now.lock().unwrap().config.clone();
        s.launch(&config, wait_for)?;
        let (bridge, own, found) = {
            let mut n = self.now.lock().unwrap();
            n.troubles.clear();
            let bridge = n.parts.get(&parts::bridge()).map_or(State::None, |l| l.state);
            // SteamVR starts Halcyon by itself then, or is not to; and its overlays.
            let own = config.runtime == Runtime::SteamVr && n.registered().is_some();
            (bridge, own, if config.runtime.openxr() { n.plugins.clone() } else { Vec::new() })
        };
        for p in found.iter().filter(|p| p.there && !p.after && config.has(&p.id)) {
            if let Err(why) = s.start_plugin(p, wait_for) {
                self.set(|n| drop(n.troubles.insert(p.id.clone(), why)));
            }
        }
        if config.has(HALCYON) && bridge == State::On && !own && vr::running().is_none() {
            self.begin(None);
        }
        s.learn();
        Ok(())
    }

    /// What starts when VR has ended.
    fn after(&self, s: &Session) -> Vec<Plugin> {
        if !s.runtime().openxr() {
            return Vec::new();
        }
        let n = self.now.lock().unwrap();
        n.plugins.iter().filter(|p| p.there && p.after && n.config.has(&p.id)).cloned().collect()
    }

    fn halt(&self, s: &mut Session) {
        self.end();
        s.stop(&self.after(s));
        self.now.lock().unwrap().ending = false;
    }

    /// Changes what the user has chosen. It is saved a moment later. Only on the main thread.
    fn choose(&self, change: impl FnOnce(&mut Config)) {
        self.set(|n| change(&mut n.config));
        self.unsaved.store(true, Ordering::SeqCst);
        let again = glib::timeout_add_local_once(SAVES, || {
            SAVE.take();
            if let Some(app) = APP.get() {
                app.save();
            }
        });
        if let Some(before) = SAVE.replace(Some(again)) {
            before.remove();
        }
    }

    fn save(&self) {
        if !self.unsaved.swap(false, Ordering::SeqCst) {
            return;
        }
        let config = self.now.lock().unwrap().config.clone();
        if let Err(e) = config.save(&self.settings) {
            log::warn!("the settings can't be saved: {e}");
            self.set(|n| n.trouble = Some(e));
        }
    }

    fn plugin(self: &Arc<Self>, id: String, on: bool) {
        let n = self.now.lock().unwrap().clone();
        if n.overlays.iter().any(|o| o.key == id) {
            self.set(|n| n.overlays.iter_mut().filter(|o| o.key == id).for_each(|o| o.on = on));
            let _ = self.asks.send(Ask::Overlay(id, on));
            return;
        }
        if id != HALCYON || n.registered().is_none() {
            self.choose(|c| c.plugin(&id, on));
        } else if n.runtime.is_none() && n.pid.is_none() && self.host.now().is_none() {
            // The same as in the setup. While VR runs, the switch is only for now.
            self.set(|n| n.parts.entry(Part::SteamVr).or_default().state = if on { State::On } else { State::Off });
            act(Act::Set(Part::SteamVr, if on { Want::On } else { Want::Off }));
            return;
        }
        if id == HALCYON {
            if on && n.runtime.is_some() && n.pid.is_none() {
                self.work(None, |me, _| { me.begin(None); Ok(()) });
            } else if !on && (n.pid.is_some() || self.host.now().is_some()) {
                self.work(None, |me, _| { me.end(); Ok(()) });
            }
            return;
        }
        self.set(|n| drop(n.troubles.remove(&id)));
        let Some(p) = n.plugins.into_iter().find(|p| p.id == id && p.there) else { return };
        if !on {
            self.work(None, move |_, s| { s.stop_plugin(&id); Ok(()) });
        } else if n.runtime.is_some_and(Runtime::openxr) && !p.after {
            self.work(None, move |me, s| {
                if let Err(why) = s.start_plugin(&p, wait_for) {
                    me.set(|n| drop(n.troubles.insert(p.id.clone(), why)));
                }
                Ok(())
            });
        }
    }

    /// The devices and their batteries, while somebody looks at them.
    fn watch(&self) {
        let mut link: Option<Link> = None;
        loop {
            std::thread::sleep(if link.is_some() || !self.seen.load(Ordering::SeqCst) { LOOKS } else { LOOKS / 4 });
            let up = { self.now.lock().unwrap().runtime == Some(Runtime::Monado) };
            if !up || !self.seen.load(Ordering::SeqCst) {
                link = None;
                continue;
            }
            if link.is_none() {
                let monado = runtime::monado(&self.shared);
                link = Link::new(monado.as_ref().and_then(|m| m.service.parent()?.parent()));
            }
            let roles = self.steamvr.as_deref().map(devices::roles).unwrap_or_default();
            match link.as_ref().and_then(|l| l.read(&roles)) {
                Some((devices, headset)) => {
                    if let (Some(h), Ok(mut s)) = (headset, self.session.try_lock()) {
                        s.headset(&h);
                    }
                    if self.now.lock().unwrap().devices != devices {
                        self.set(|n| n.devices = devices);
                    }
                }
                None => link = None,
            }
        }
    }
}

/// The window has changed by itself, such as to another page.
pub fn refresh() {
    if let Some(app) = APP.get() {
        app.refresh();
    }
}

/// Halcyon's user is done with VR. Only what was started here ends.
fn exit() {
    if APP.get().is_some_and(|a| a.now.lock().unwrap().started.is_some()) {
        act(Act::Stop);
    }
}

/// Only on the main thread.
pub fn act(what: Act) {
    let Some(app) = APP.get() else { return };
    let busy = app.now.lock().unwrap().busy;
    match what {
        Act::Launch => app.work(Some(Vr::Starting), |me, s| me.launch(s)),
        Act::Stop if busy == Some(Vr::Starting) => STOP.store(true, Ordering::SeqCst),
        Act::Stop => app.work(Some(Vr::Stopping), |me, s| { me.halt(s); Ok(()) }),
        Act::Restart => app.work(Some(Vr::Starting), |me, s| { me.halt(s); me.launch(s) }),
        Act::RestartHalcyon => app.work(None, |me, _| {
            let with = me.end();
            me.now.lock().unwrap().ending = false;
            me.begin(with);
            Ok(())
        }),
        Act::Plugin(id, on) => app.plugin(id, on),
        Act::Runtime(r) => {
            app.now.lock().unwrap().trouble = None;
            app.choose(|c| c.runtime = r);
        }
        Act::OpenVr(o) => {
            app.choose(|c| c.openvr = Some(o));
            let ours = app.now.lock().unwrap().started.as_ref().is_some_and(|s| s.runtime.openxr());
            // Games look at it when they start, so it is right for the next one.
            if ours {
                app.work(None, move |me, s| s.point_openvr(runtime::openvr(o, &me.shared).as_deref()));
            }
        }
        Act::Value(key, value) => app.choose(|c| c.set(key, value)),
        Act::Variables(all) => app.choose(|c| c.variables = all),
        Act::Reset(advanced) => app.choose(|c| c.reset(advanced)),
        Act::Recall => app.host.recall(),
        Act::VrAudio(on) => {
            app.host.audio(!on);
            app.set(|n| n.vr_audio = on);
            let _ = app.sound.send(Sound::Choose(on));
        }
        Act::Data => open(&app.data),
        Act::Set(part, want) => {
            let _ = app.asks.send(Ask::Set(part, want));
        }
        Act::SteamGames => {
            let _ = app.asks.send(Ask::SteamGames);
        }
        Act::Cancel(id) => app.jobs.get().into_iter().for_each(|j| j.cancel(id)),
        Act::Retry(id) => app.jobs.get().into_iter().for_each(|j| j.retry(id)),
        Act::Quit => {
            let jobs = app.view().jobs.iter().filter(|j| !matches!(j.state, Job::Failed(_))).count();
            let vr = app.ours();
            if jobs == 0 && !vr {
                quit();
            }
            show(None);
            WINDOW.with_borrow(|w| w.iter().for_each(|w| w.ask_quit(jobs, vr)));
        }
        Act::QuitNow => {
            // It may take a while until VR has ended.
            WINDOW.with_borrow(|w| w.iter().for_each(Window::hide));
            thread("quit", || quit());
        }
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

fn quit() -> ! {
    if let Some(app) = APP.get() {
        app.save();
        if app.ours() {
            STOP.store(true, Ordering::SeqCst);
            app.halt(&mut app.session.lock().unwrap_or_else(|e| e.into_inner()));
        }
    }
    if let Some(app) = APP.get() {
        app.end_sound();
    }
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
    if !v.running && v.vr == Vr::Off && !app.active() {
        quit();
    }
    app.away.store(true, Ordering::SeqCst);
    app.tell("The launcher stays open", "It ends when VR and its jobs do. Start it again to see it.");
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

    fn downloads(&self) -> PathBuf {
        glib::user_special_dir(glib::UserDirectory::Downloads).unwrap_or_else(|| glib::home_dir().join("Downloads")).join("Halcyon")
    }
}

impl Owner for App {
    fn chosen(&self, id: i32) {
        on_main(move || match id {
            SHOW => show(None),
            GO => {
                let off = APP.get().is_some_and(|a| a.view().vr == Vr::Off);
                act(if off { Act::Launch } else { Act::Stop });
            }
            HALCYON_AGAIN => act(Act::RestartHalcyon),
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
            (n.pid, n.runtime) = (vr::running(), runtime::running());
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
    let (sound, sounds) = mpsc::channel();
    let icons = places.root.join("data/icons/tray").display().to_string();
    let app = Arc::new(App {
        bus: bus.clone(),
        root: places.root.clone(),
        data: places.own_data(),
        home: places.home.clone(),
        config: places.config.clone(),
        shared: places.data.clone(),
        settings: Config::file(&places.config),
        steamvr: places.steamvr(),
        begun: Instant::now(),
        host: Host::default(),
        jobs: OnceLock::new(),
        tray: OnceLock::new(),
        now: Mutex::new(Now { config: Config::load(&Config::file(&places.config)), ..Now::default() }),
        session: Mutex::new(Session::new(&places)),
        asks,
        sound,
        unsaved: AtomicBool::new(false),
        told: AtomicBool::new(false),
        seen: AtomicBool::new(false),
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
            me.now.lock().unwrap().troubles.remove(HALCYON);
        }
        me.refresh();
        let _ = me.asks.send(Ask::Look);
    };
    let server = Server { jobs, host: app.host.clone(), changed: Box::new(changed), show: Box::new(|t| on_main(move || show(t))), exit: Box::new(|| on_main(exit)), restart: Box::new(|| on_main(|| act(Act::RestartHalcyon))) };
    server.serve(socket).map_err(|e| format!("no socket: {e}"))?;

    let me = app.clone();
    thread("devices", move || me.watch());
    let me = app.clone();
    thread("audio", move || me.sound(&sounds));
    let me = app.clone();
    // Nobody tells of the end of what an earlier launcher has started.
    let adopted = app.session.lock().unwrap().started();
    let mut parts = Parts::new(places, bus.clone());
    thread("parts", move || loop {
        me.look(&parts);
        // Halcyon may still be ending, or a part waits for another program to do so.
        let earlier = adopted.is_some() && me.now.lock().unwrap().started == adopted;
        let soon = earlier || parts.waits() || (me.now.lock().unwrap().pid.is_some() && me.host.now().is_none());
        let ask = if soon { asked.recv_timeout(LOOKS) } else { asked.recv().map_err(|_| RecvTimeoutError::Disconnected) };
        match ask {
            Ok(Ask::Set(part, want)) => {
                me.set(|n| n.working = Some(part));
                parts.set(part, want);
                me.now.lock().unwrap().working = None;
            }
            Ok(Ask::SteamGames) => {
                let done = steam::add(&me.config);
                me.now.lock().unwrap().games_trouble = done.err();
            }
            Ok(Ask::Overlay(key, on)) => {
                let done = parts.set_overlay(&key, on);
                let mut n = me.now.lock().unwrap();
                n.troubles.remove(&key);
                if let Err(why) = done {
                    log::warn!("{key}: {why}");
                    n.troubles.insert(key, why);
                }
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

    const ALL: There = There { monado: true, wivrn: true, steamvr: true, openvr: [true; 2] };

    fn now(bridge: State, runtime: Option<Runtime>) -> Now {
        Now { runtime, there: ALL, parts: [(parts::bridge(), Look { state: bridge, ..Look::default() })].into(), ..Now::default() }
    }

    #[test]
    fn it_says_what_is_missing() {
        let n = now(State::On, None);
        let v = view(&n, None, vec![]);
        assert!(v.can_launch() && v.notice.is_none() && v.plugins[0].trouble.is_none());
        let none = Now { there: There { monado: false, ..ALL }, ..n.clone() };
        let v = view(&none, None, vec![]);
        assert_eq!((v.can_launch(), v.notice), (false, Some("Monado isn't installed".into())));
        // Halcyon needs its bridge; the rest of VR doesn't.
        let v = view(&now(State::None, None), None, vec![]);
        assert_eq!((v.can_launch(), v.plugins[0].trouble.clone()), (true, Some(format!("Install the {} first", parts::bridge().name()))));
        assert_eq!(v.fix, Some(Fix { label: "Install", want: Want::Installed, working: false }));
        // One that was started elsewhere can't be ended here.
        assert_eq!(view(&now(State::On, Some(Runtime::Monado)), None, vec![]).vr, Vr::On(false));
    }

    #[test]
    fn the_bridge_can_be_seen_to_from_the_main_page() {
        let shown = |n: &Now| {
            let v = view(n, None, vec![]);
            (v.fix.map(|f| (f.label, f.want, f.working)), v.plugins[0].trouble.clone())
        };
        let name = parts::bridge().name();
        assert_eq!(shown(&now(State::On, None)), (None, None));
        assert_eq!(shown(&now(State::Off, None)), (Some(("Turn on", Want::On, false)), Some(format!("Turn on the {name} first"))));
        assert_eq!(shown(&now(State::Broken, None)), (Some(("Repair", Want::Installed, false)), Some(format!("Repair the {name} first"))));
        assert_eq!(shown(&now(State::Wait, None)), (None, Some("Installed. Log out and back in to finish".into())));
        let mut old = now(State::On, None);
        old.parts.get_mut(&parts::bridge()).unwrap().old = true;
        assert_eq!(shown(&old), (None, Some("Log out and back in to apply the update".into())));
        // Before the first look, nothing is claimed.
        assert_eq!(shown(&Now::default()), (None, None));
        let mut n = Now { working: Some(parts::bridge()), ..now(State::None, None) };
        assert_eq!(shown(&n), (Some(("Install", Want::Installed, true)), Some("One moment".into())));
        // It failed: that is said, and it can be tried again.
        n.working = None;
        n.parts.get_mut(&parts::bridge()).unwrap().trouble = Some("No space".into());
        assert_eq!(shown(&n), (Some(("Install", Want::Installed, false)), Some("No space".into())));
        // An earlier crash waits until the button is gone.
        n.troubles.insert(HALCYON.into(), "It crashed".into());
        assert_eq!(shown(&n).1, Some("No space".into()));
        n.parts.get_mut(&parts::bridge()).unwrap().state = State::Wait;
        assert_eq!(shown(&n).1, Some("It crashed".into()));
    }

    #[test]
    fn a_change_needs_a_restart() {
        let started = Some(Started { runtime: Runtime::Monado, with: BTreeMap::new() });
        let mut n = Now { started, ..now(State::On, Some(Runtime::Monado)) };
        assert!(!view(&n, None, vec![]).stale);
        n.config.set("XRT_LOG", Some("info".into()));
        assert!(view(&n, None, vec![]).stale);
        n.config.reset(true);
        assert!(!view(&n, None, vec![]).stale);
        n.config.runtime = Runtime::SteamVr;
        assert!(view(&n, None, vec![]).stale);
    }

    #[test]
    fn each_runtime_has_its_own_list() {
        let plugin = Plugin { id: "a.desktop".into(), name: "Same".into(), about: String::new(), icon: "/a.png".into(), run: vec![], after: false, there: true };
        let overlay = |key: &str, name: &str, on| Overlay { key: key.into(), name: name.into(), about: String::new(), icon: String::new(), on };
        let mut n = Now { plugins: vec![plugin], overlays: vec![overlay("x.other", "Other", true), overlay("x.same", "same", false)], ..now(State::On, None) };
        n.config.plugins = vec![HALCYON.into(), "a.desktop".into()];
        let list = |n: &Now| view(n, None, vec![]).plugins.into_iter().map(|p| (p.id, p.on)).collect::<Vec<_>>();
        let is = |id: &str, on| (id.to_owned(), on);
        assert_eq!(list(&n), [is(HALCYON, true), is("a.desktop", true)]);
        n.config.runtime = Runtime::SteamVr;
        assert_eq!(list(&n), [is(HALCYON, true), is("x.other", true), is("x.same", false)]);
        assert_eq!(view(&n, None, vec![]).plugins[2].icon, "/a.png");
        // Once SteamVR knows Halcyon, its setting counts; for Monado it doesn't.
        n.parts.insert(Part::SteamVr, Look { state: State::Off, ..Look::default() });
        assert_eq!(list(&n)[0], is(HALCYON, false));
        n.config.runtime = Runtime::Monado;
        assert_eq!(list(&n)[0], is(HALCYON, true));
        // Only SteamVR's list is locked, and only while it runs.
        n.runtime = Some(Runtime::SteamVr);
        assert!(!view(&n, None, vec![]).locked);
        n.config.runtime = Runtime::SteamVr;
        assert!(view(&n, None, vec![]).locked);
        n.runtime = Some(Runtime::Monado);
        assert!(!view(&n, None, vec![]).locked);
    }

    #[test]
    fn steam_games_need_the_setting_only_for_monado() {
        let mut n = Now { games: Games::Missing, ..now(State::On, None) };
        assert_eq!(view(&n, None, vec![]).games, Games::Missing);
        n.config.runtime = Runtime::SteamVr;
        assert_eq!(view(&n, None, vec![]).games, Games::Ready);
    }

    #[test]
    fn vr_audio_is_as_the_halcyon_that_runs_has_it() {
        let mut n = now(State::On, None);
        n.vr_audio = true;
        let v = view(&n, None, vec![]);
        assert_eq!((v.vr_audio, v.audio_fixed), (true, false), "without VR");
        let mut told = halcyon_jobs::wire::Now { desktop_audio: Some(true), ..Default::default() };
        let v = view(&n, Some(&told), vec![]);
        assert_eq!((v.vr_audio, v.audio_fixed), (false, false));
        told.desktop_audio = None;
        assert!(view(&n, Some(&told), vec![]).audio_fixed, "an older one");
        n.pid = Some(1);
        assert!(view(&n, None, vec![]).audio_fixed, "one that isn't connected");
    }

    #[test]
    fn the_other_bridge_is_shown_if_it_is_there() {
        let shown = |n: &Now| view(n, None, vec![]).parts.iter().map(|r| r.shown).collect::<Vec<_>>();
        let mut n = now(State::None, None);
        assert_eq!(shown(&n), [true, false, true, true]);
        n.parts.insert(parts::all()[1], Look { state: State::Off, ..Look::default() });
        assert_eq!(shown(&n), [true; 4]);
    }

    #[test]
    fn the_menu_has_what_can_be_done() {
        let told = halcyon_jobs::wire::Now { runtime: "Monado".into(), windows: 2, ..Default::default() };
        let job = |id, state| Shown { id, label: format!("{id}.mp4"), state };
        let started = Some(Started { runtime: Runtime::Monado, with: BTreeMap::new() });
        let v = view(&Now { started, ..now(State::On, Some(Runtime::Monado)) }, Some(&told), vec![job(4, Job::Running(None)), job(5, Job::Failed("x".into()))]);
        let m = menu(&v);
        let labels: Vec<_> = m.iter().map(|i| (i.label.as_str(), i.enabled)).collect();
        assert_eq!(labels, [("Show launcher", true), ("Stop VR", true), ("Restart Halcyon", true), ("Recall windows", true), ("Jobs (1)", true), ("", true), ("Quit", true)]);
        assert_eq!(m[4].inside, [Item::new(CANCEL + 4, "Cancel 4.mp4", true)]);
        let off = menu(&view(&now(State::On, None), None, vec![]));
        assert_eq!((off[1].label.as_str(), off[1].enabled), ("Launch VR (Monado)", true));
        assert_eq!(off.iter().filter(|i| !i.enabled).count(), 2, "recall and jobs");
        assert!(!menu(&view(&now(State::On, Some(Runtime::Monado)), None, vec![]))[1].enabled, "it is somebody else's");
    }
}
