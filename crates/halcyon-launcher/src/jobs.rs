//! The jobs: conversions, one at a time, and unpacking archives and copying and moving files, each at
//! once. A job goes on when who asked for it is gone. Then a new video is kept in the user's folder
//! for videos, what was unpacked in the one for downloads, and what went wrong stays in the list.

use std::fs::File;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use halcyon_jobs::convert::facts::Facts;
use halcyon_jobs::convert::program::{Stop, Trouble};
use halcyon_jobs::convert::settings::Settings;
use halcyon_jobs::convert::work::{self, Going, Shop};
use halcyon_jobs::make::{self, Way};
use halcyon_jobs::temp::Temp;
use halcyon_jobs::unpack::{self, Step};
use halcyon_jobs::wire::{Files, Heard, Job, Line, Next, Say};

/// One that is over sooner is never seen.
const SEEN: Duration = Duration::from_millis(500);
/// How often a job says how far it is.
const SAYS: Duration = Duration::from_millis(200);
/// It takes no longer than this to say that it has the result.
const GOT: Duration = Duration::from_secs(5);
/// Copies that take longer are worth a word when they are done and nobody watches.
const LONG: Duration = Duration::from_secs(5);

#[derive(Clone, Debug, PartialEq)]
pub enum State {
    Waiting,
    /// How much of it is done, if that is known.
    Running(Option<f32>),
    Failed(String),
}

/// A job as it is shown.
#[derive(Clone, Debug, PartialEq)]
pub struct Shown {
    pub id: u64,
    pub label: String,
    pub state: State,
}

/// What is needed to do it, also a second time.
#[derive(Clone)]
enum Work {
    Files(Files),
    /// The open file is the same video under any name.
    Convert { file: Arc<File>, path: PathBuf, settings: Settings, facts: Option<Facts> },
    /// So is this the same archive.
    Unpack { file: Arc<File>, path: PathBuf },
}

impl Work {
    fn label(&self) -> String {
        match self {
            Work::Files(f) => f.label(),
            Work::Convert { path, .. } | Work::Unpack { path, .. } => make::shown(path),
        }
    }
}

struct Entry {
    id: u64,
    work: Work,
    state: State,
    begun: Instant,
    to: Sender<Event>,
}

impl Entry {
    fn seen(&self) -> bool {
        matches!((&self.state, &self.work), (State::Failed(_), _) | (_, Work::Convert { .. })) || self.begun.elapsed() >= SEEN
    }
}

enum Event {
    /// The work says.
    Work(Say),
    Peer(Next),
    /// Who asked for it is gone.
    Gone,
    /// The user doesn't want it.
    Cancel,
}

struct Turn {
    work: Work,
    stop: Stop,
    to: Sender<Event>,
}

/// What the rest of the launcher does for the jobs.
pub trait World: Send + Sync {
    /// The list is another one.
    fn changed(&self);
    /// For the user, who may not have the window open.
    fn tell(&self, title: &str, text: &str);
    /// Where videos go that nobody waits for.
    fn videos(&self) -> PathBuf;
    /// The same for what was in archives.
    fn downloads(&self) -> PathBuf;
}

struct Inner {
    list: Mutex<(u64, Vec<Entry>)>,
    world: Arc<dyn World>,
    conversions: Sender<Turn>,
    temp: Temp,
    /// So much stays free on the disk, bytes.
    reserve: u64,
}

#[derive(Clone)]
pub struct Jobs(Arc<Inner>);

impl Jobs {
    pub fn new(world: Arc<dyn World>, temp: Temp, reserve: u64) -> Self {
        let (conversions, turns) = mpsc::channel();
        let shared = temp.clone();
        thread("conversions", move || convert_all(&turns, &shared, reserve));
        Self(Arc::new(Inner { list: Mutex::default(), world, conversions, temp, reserve }))
    }

    pub fn shown(&self) -> Vec<Shown> {
        self.0.list.lock().unwrap().1.iter().filter(|e| e.seen()).map(|e| Shown { id: e.id, label: e.work.label(), state: e.state.clone() }).collect()
    }

    /// Something is being done, or waits for that.
    pub fn active(&self) -> bool {
        self.0.list.lock().unwrap().1.iter().any(|e| !matches!(e.state, State::Failed(_)))
    }

    /// Cancels it; one that has failed only leaves the list.
    pub fn cancel(&self, id: u64) {
        let mut list = self.0.list.lock().unwrap();
        let Some(at) = list.1.iter().position(|e| e.id == id) else { return };
        if matches!(list.1[at].state, State::Failed(_)) {
            list.1.remove(at);
        } else {
            let _ = list.1[at].to.send(Event::Cancel);
        }
        drop(list);
        self.0.world.changed();
    }

    pub fn retry(&self, id: u64) {
        let work = {
            let mut list = self.0.list.lock().unwrap();
            let Some(at) = list.1.iter().position(|e| e.id == id && matches!(e.state, State::Failed(_))) else { return };
            list.1.remove(at).work
        };
        let me = self.clone();
        let (id, stop, events) = self.add(&work);
        thread("job", move || me.follow(id, work, stop, events, None));
        self.0.world.changed();
    }

    /// Ends all of them, and waits a moment until they have cleaned up.
    pub fn stop_all(&self) {
        self.0.list.lock().unwrap().1.iter().for_each(|e| drop(e.to.send(Event::Cancel)));
        let end = Instant::now() + Duration::from_secs(3);
        while self.active() && Instant::now() < end {
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    /// Takes a job from a connection, and stays with it to its end.
    pub fn take(&self, job: Job, mut line: Line) {
        let work = match job {
            Job::Files(f) => Ok(Work::Files(f)),
            Job::Convert { path, settings, facts } => work::open(&path).map(|file| Work::Convert { file: Arc::new(file), path, settings, facts }),
            Job::Unpack { path } => unpack::open(&path).map(|file| Work::Unpack { file: Arc::new(file), path }),
        };
        let work = match work {
            Ok(w) => w,
            Err(t) => {
                let _ = line.say(&Say::Taken).and_then(|()| line.say(&failed(t)));
                return;
            }
        };
        let (id, stop, events) = self.add(&work);
        if line.say(&Say::Taken).is_err() {
            // Whoever it is does it without us.
            self.leave(id);
            return stop.now();
        }
        let Ok(writer) = line.other() else {
            self.leave(id);
            return stop.now();
        };
        let to = self.0.list.lock().unwrap().1.iter().find(|e| e.id == id).map(|e| e.to.clone());
        if let Some(to) = to {
            thread("job-peer", move || loop {
                let _ = match line.hear::<Next>(None) {
                    Heard::Said(n) => to.send(Event::Peer(n)),
                    Heard::Quiet => Ok(()),
                    Heard::Ended => {
                        let _ = to.send(Event::Gone);
                        return;
                    }
                };
            });
        }
        self.follow(id, work, stop, events, Some(writer));
    }

    fn add(&self, work: &Work) -> (u64, Stop, Receiver<Event>) {
        let (to, events) = mpsc::channel();
        let stop = Stop::default();
        let mut list = self.0.list.lock().unwrap();
        list.0 += 1;
        let id = list.0;
        list.1.push(Entry { id, work: work.clone(), state: State::Waiting, begun: Instant::now(), to: to.clone() });
        // In the order of the list, so while that is held.
        match work {
            Work::Convert { .. } => drop(self.0.conversions.send(Turn { work: work.clone(), stop: stop.clone(), to })),
            Work::Files(f) => {
                let (f, stop) = (f.clone(), stop.clone());
                thread("job-files", move || {
                    let mut last = Instant::now();
                    let mut report = |done: u64, total: u64| {
                        if last.elapsed() >= SAYS {
                            last = Instant::now();
                            let _ = to.send(Event::Work(Say::Going { part: (total > 0).then(|| (done as f64 / total as f64) as f32), finishing: false }));
                        }
                    };
                    let (done, problem) = f.run(&mut Way::new(&stop, &mut report));
                    let _ = to.send(Event::Work(Say::Placed { done, problem }));
                });
            }
            Work::Unpack { file, path } => {
                let (file, path, stop, temp, reserve) = (file.clone(), path.clone(), stop.clone(), self.0.temp.clone(), self.0.reserve);
                thread("job-unpack", move || {
                    let mut last = None;
                    let mut report = |s: Step| {
                        if last.is_none_or(|l: Instant| l.elapsed() >= SAYS) {
                            last = Some(Instant::now());
                            let _ = to.send(Event::Work(Say::Unpacking(s)));
                        }
                    };
                    let made = unpack::unpack(&file, path.file_name().unwrap_or_default(), &temp, reserve, &stop, &mut report);
                    let last = made.map_or_else(failed, |file| Say::Made { file });
                    if let Err(mpsc::SendError(Event::Work(Say::Made { file }))) = to.send(Event::Work(last)) {
                        temp.discard(file);
                    }
                });
            }
        }
        (id, stop, events)
    }

    fn leave(&self, id: u64) {
        self.0.list.lock().unwrap().1.retain(|e| e.id != id);
        self.0.world.changed();
    }

    fn state(&self, id: u64, state: State) {
        if let Some(e) = self.0.list.lock().unwrap().1.iter_mut().find(|e| e.id == id) {
            e.state = state;
        }
        self.0.world.changed();
    }

    fn follow(&self, id: u64, work: Work, stop: Stop, events: Receiver<Event>, mut peer: Option<std::os::unix::net::UnixStream>) {
        let begun = Instant::now();
        let mut waiting = matches!(work, Work::Convert { .. });
        let mut unseen = !waiting;
        if waiting {
            self.0.world.changed();
        }
        let last = loop {
            let event = if unseen {
                match events.recv_timeout(SEEN.saturating_sub(begun.elapsed()) + Duration::from_millis(1)) {
                    Err(RecvTimeoutError::Timeout) => {
                        unseen = false;
                        self.0.world.changed();
                        continue;
                    }
                    e => e.map_err(|_| ()),
                }
            } else {
                events.recv().map_err(|_| ())
            };
            match event {
                Ok(Event::Work(say @ (Say::Going { part, .. } | Say::Unpacking(Step { part, .. })))) => {
                    waiting = false;
                    if !stop.asked() {
                        self.state(id, State::Running(part));
                    }
                    if let Some(p) = &mut peer {
                        let _ = halcyon_jobs::wire::say(p, &say);
                    }
                }
                Ok(Event::Work(end)) => break end,
                Ok(Event::Peer(Next::Got)) => {}
                Ok(Event::Gone) => peer = None,
                Ok(Event::Cancel | Event::Peer(Next::Stop)) => {
                    stop.now();
                    // One that has not begun has nothing to clean up.
                    if waiting {
                        break Say::Stopped;
                    }
                }
                Err(()) => break Say::Failed("It can't be started".into()),
            }
        };
        let got = peer.is_some_and(|mut p| {
            halcyon_jobs::wire::say(&mut p, &last).is_ok() && {
                // Without a result, there is nothing to lose.
                if !matches!(last, Say::Made { .. } | Say::Placed { .. }) {
                    return true;
                }
                let end = Instant::now() + GOT;
                loop {
                    match events.recv_timeout(end.saturating_duration_since(Instant::now())) {
                        Ok(Event::Peer(Next::Got)) => break true,
                        Ok(Event::Gone) | Err(_) => break false,
                        Ok(_) => {}
                    }
                }
            }
        });
        if got {
            return self.leave(id);
        }
        self.alone(id, &work, &stop, last, begun.elapsed());
    }

    /// Nobody waits for the result any more.
    fn alone(&self, id: u64, work: &Work, stop: &Stop, last: Say, took: Duration) {
        let label = work.label();
        let world = &self.0.world;
        let fail = |why: &str| {
            self.state(id, State::Failed(why.into()));
            world.tell(&format!("{label} failed"), why);
        };
        match last {
            // It was done before it heard that it isn't wanted.
            Say::Made { file } if stop.asked() => {
                self.0.temp.discard(file);
                self.leave(id);
            }
            Say::Made { file } => {
                let folder = if matches!(work, Work::Unpack { .. }) { world.downloads() } else { world.videos() };
                let made = std::fs::create_dir_all(&folder).map_err(|e| make::why(&e));
                let placed = made.and_then(|()| match make::give(&folder, std::slice::from_ref(&file), &mut Way::new(&Stop::default(), &mut |_, _| {})) {
                    (done, _) if !done.is_empty() => Ok(make::shown(&done[0].1)),
                    (_, problem) => Err(problem.unwrap_or_default()),
                });
                match placed {
                    Ok(name) => {
                        self.leave(id);
                        world.tell(&format!("{name} is ready"), &format!("It is in {}", short(&folder)));
                    }
                    Err(why) => fail(&why),
                }
            }
            Say::Placed { problem: Some(why), done } if !stop.asked() => {
                // Only what is left is tried again.
                if let (Work::Files(f), Some(e)) = (work, self.0.list.lock().unwrap().1.iter_mut().find(|e| e.id == id))
                    && let Some(rest) = f.rest(&done)
                {
                    e.work = Work::Files(rest);
                }
                fail(&why);
            }
            Say::Failed(why) => fail(&why),
            Say::Placed { problem: None, .. } => {
                self.leave(id);
                if took > LONG {
                    world.tell(&format!("{label}: done"), "");
                }
            }
            _ => self.leave(id),
        }
    }
}

/// "Videos/Halcyon"
fn short(folder: &Path) -> String {
    let home = std::env::var_os("HOME").map(PathBuf::from);
    home.and_then(|h| folder.strip_prefix(h).ok()).unwrap_or(folder).display().to_string()
}

fn failed(t: Trouble) -> Say {
    match t {
        Trouble::Stopped => Say::Stopped,
        Trouble::Said(why) => Say::Failed(why),
    }
}

fn convert_all(turns: &Receiver<Turn>, temp: &Temp, reserve: u64) {
    let mut can = None;
    for Turn { work, stop, to } in turns {
        let Work::Convert { file, path, settings, facts } = work else { continue };
        if stop.asked() {
            continue;
        }
        let _ = to.send(Event::Work(Say::Going { part: None, finishing: false }));
        // Asked again if it was not there: it may have been installed since.
        can = can.or_else(work::able);
        let made = match &can {
            None => Err(Trouble::say("ffmpeg isn't installed")),
            Some(can) => {
                let shop = Shop { can: can.clone(), temp: temp.clone(), threads: work::threads(), reserve };
                let mut report = |g: Going| {
                    let (part, finishing) = match g {
                        Going::On(part) => (part, false),
                        Going::Finishing => (Some(1.0), true),
                    };
                    let _ = to.send(Event::Work(Say::Going { part, finishing }));
                };
                shop.convert(&file, path.file_name().unwrap_or_default(), facts, &settings, &stop, &mut report)
            }
        };
        let last = made.map_or_else(failed, |file| Say::Made { file });
        if let Err(mpsc::SendError(Event::Work(Say::Made { file }))) = to.send(Event::Work(last)) {
            temp.discard(file);
        }
    }
}

pub fn thread(name: &str, work: impl FnOnce() + Send + 'static) {
    if let Err(e) = std::thread::Builder::new().name(name.into()).spawn(work) {
        log::warn!("no thread for {name}: {e}");
    }
}

#[cfg(test)]
mod tests;
