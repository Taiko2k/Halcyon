//! Jobs as Halcyon gives them, over a real socket.

use std::process::Command;

use halcyon_jobs::link::Launcher;
use halcyon_jobs::wire::{First, Now, VERSION};

use super::*;
use crate::server::{Host, Server, only};

#[derive(Default)]
struct Room {
    dir: PathBuf,
    told: Mutex<Vec<String>>,
}

impl World for Room {
    fn changed(&self) {}
    fn tell(&self, title: &str, _: &str) {
        self.told.lock().unwrap().push(title.into());
    }
    fn videos(&self) -> PathBuf {
        self.dir.join("Videos/Halcyon")
    }
    fn downloads(&self) -> PathBuf {
        self.dir.join("Downloads/Halcyon")
    }
}

struct Bench {
    dir: PathBuf,
    room: Arc<Room>,
    jobs: Jobs,
    host: Host,
    socket: PathBuf,
    exits: Arc<std::sync::atomic::AtomicUsize>,
    restarts: Arc<std::sync::atomic::AtomicUsize>,
}

impl Bench {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("halcyon-jobs-{name}-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("to")).unwrap();
        let room = Arc::new(Room { dir: dir.clone(), ..Room::default() });
        let jobs = Jobs::new(room.clone(), Temp::spawn(dir.join("temporary")), 0);
        let (host, socket) = (Host::default(), dir.join("s"));
        let exits = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let restarts = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let [exit, restart] = [&exits, &restarts].map(|asked| {
            let asked = asked.clone();
            Box::new(move || {
                asked.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            })
        });
        Server { jobs: jobs.clone(), host: host.clone(), changed: Box::new(|| {}), show: Box::new(|_| {}), exit, restart }.serve(&socket).unwrap();
        Self { dir, room, jobs, host, socket, exits, restarts }
    }

    fn launcher(&self) -> Launcher {
        Launcher::at(Some(self.socket.clone()))
    }

    fn file(&self, name: &str, bytes: usize) -> PathBuf {
        let p = self.dir.join(name);
        std::fs::write(&p, vec![1; bytes]).unwrap();
        p
    }

    /// Gives a job and says no more: the other end of what comes.
    fn give(&self, job: Job) -> Line {
        let mut line = Line::new(std::os::unix::net::UnixStream::connect(&self.socket).unwrap()).unwrap();
        line.say(&First::Job { version: VERSION, job }).unwrap();
        assert!(matches!(line.hear(None), Heard::Said(Say::Taken)));
        line
    }

    fn told(&self) -> Vec<String> {
        self.room.told.lock().unwrap().clone()
    }

    /// A video of some seconds, if there is an ffmpeg to make it.
    fn video(&self, name: &str, seconds: u32) -> Option<PathBuf> {
        let p = self.dir.join(name);
        let src = format!("testsrc2=size=1280x720:rate=30:duration={seconds}");
        let made = Command::new("ffmpeg").args(["-v", "error", "-f", "lavfi", "-i", &src, "-c:v", "libx264", "-preset", "ultrafast"]).arg(&p).status();
        if !made.is_ok_and(|s| s.success()) {
            eprintln!("skipped: no ffmpeg");
            return None;
        }
        Some(p)
    }
}

impl Drop for Bench {
    fn drop(&mut self) {
        self.jobs.stop_all();
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn until(what: &str, mut is: impl FnMut() -> bool) {
    let end = Instant::now() + Duration::from_secs(40);
    while !is() {
        assert!(Instant::now() < end, "never: {what}");
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn files_go_where_they_should_and_leave_the_list() {
    let b = Bench::new("files");
    let (a, to) = (b.file("a", 10), b.dir.join("to"));
    let (done, problem) = b.launcher().files(Files::Put { folder: to.clone(), files: vec![a.clone(), b.dir.join("nowhere")], moved: true });
    assert_eq!((done, problem.as_deref()), (vec![(a.clone(), to.join("a"))], Some(make::GONE)));
    until("empty", || !b.jobs.active());
    assert!(b.jobs.shown().is_empty() && b.told().is_empty(), "Halcyon has said what was wrong");
    // Without a launcher it is done here.
    let alone = Launcher::at(Some(b.dir.join("no-socket")));
    assert_eq!(alone.files(Files::Put { folder: b.dir.clone(), files: vec![to.join("a")], moved: true }).0, [(to.join("a"), a)]);
}

#[test]
fn a_copy_goes_on_when_halcyon_is_gone() {
    let b = Bench::new("gone");
    let files: Vec<PathBuf> = (0..12).map(|n| b.file(&format!("f{n}"), 20 << 20)).collect();
    let line = b.give(Job::Files(Files::Put { folder: b.dir.join("to"), files: files.clone(), moved: false }));
    drop(line);
    until("done", || !b.jobs.active());
    assert!(files.iter().all(|f| b.dir.join("to").join(f.file_name().unwrap()).metadata().unwrap().len() == 20 << 20));
}

#[test]
fn what_goes_wrong_unseen_stays_and_can_be_tried_again() {
    let b = Bench::new("retry");
    let (a, late) = (b.file("a", 10), b.dir.join("late"));
    drop(b.give(Job::Files(Files::Put { folder: b.dir.join("to"), files: vec![a, late.clone()], moved: false })));
    until("failed", || !b.jobs.active() && !b.jobs.shown().is_empty());
    let shown = b.jobs.shown();
    assert_eq!((shown[0].label.as_str(), &shown[0].state), ("late", &State::Failed(make::GONE.into())), "only what is left");
    assert_eq!(b.told().len(), 1);
    std::fs::write(&late, "x").unwrap();
    b.jobs.retry(shown[0].id);
    until("done", || !b.jobs.active());
    assert!(b.jobs.shown().is_empty() && b.dir.join("to/late").exists() && !b.dir.join("to/a 2").exists());
}

#[test]
fn a_video_is_given_back_or_kept_and_the_next_one_waits() {
    let b = Bench::new("video");
    let Some(clip) = b.video("clip.mkv", 1) else { return };
    let set = Settings::default();
    // The second is of a Halcyon that goes away.
    let first = b.launcher().convert(clip.clone(), set, None).unwrap();
    let second = b.give(Job::Convert { path: clip.clone(), settings: set, facts: None });
    until("in line", || b.jobs.shown().iter().map(|s| s.state == State::Waiting).eq([false, true]));
    let mut far = 0;
    let made = first.wait(&Stop::default(), &mut |_| far += 1).unwrap();
    assert!(far > 0 && made.starts_with(b.dir.join("temporary")) && made.ends_with("clip.mp4"), "{made:?}");
    drop(second);
    until("kept", || b.dir.join("Videos/Halcyon/clip.mp4").exists());
    until("told", || b.told() == ["clip.mp4 is ready"]);
    assert!(b.jobs.shown().is_empty());
}

#[test]
fn it_can_be_cancelled_from_both_sides() {
    let b = Bench::new("cancel");
    let Some(clip) = b.video("long.mkv", 20) else { return };
    let mut set = Settings::default();
    set.choose("quality", "high", &Default::default());
    let give = || b.launcher().convert(clip.clone(), set, None).unwrap();
    let (running, waiting) = (give(), give());
    until("in line", || b.jobs.shown().len() == 2 && b.jobs.shown()[0].state != State::Waiting);
    b.jobs.cancel(b.jobs.shown()[1].id);
    assert_eq!(waiting.wait(&Stop::default(), &mut |_| {}).err(), Some(Trouble::Stopped));
    let stop = Stop::default();
    stop.now();
    assert_eq!(running.wait(&stop, &mut |_| {}).err(), Some(Trouble::Stopped));
    until("empty", || !b.jobs.active());
    let left = std::fs::read_dir(b.dir.join("temporary/halcyon")).map_or(0, Iterator::count);
    assert_eq!((left, b.told().len()), (0, 0), "nothing is left behind");
}

impl Bench {
    /// `album.tar` with a folder of so many files.
    fn archive(&self, files: usize, bytes: usize) -> PathBuf {
        let album = self.dir.join("Album");
        std::fs::create_dir(&album).unwrap();
        (0..files).for_each(|n| std::fs::write(album.join(n.to_string()), vec![1; bytes]).unwrap());
        assert!(Command::new("tar").arg("-C").arg(&self.dir).args(["-cf"]).arg(self.dir.join("album.tar")).arg("Album").status().unwrap().success());
        self.dir.join("album.tar")
    }

    fn unpacked(&self) -> usize {
        std::fs::read_dir(self.dir.join("temporary/halcyon")).map_or(0, Iterator::count)
    }
}

#[test]
fn an_archive_is_unpacked_here_and_its_folder_given_back() {
    let b = Bench::new("unpack");
    let (archive, temp) = (b.archive(3, 10), Temp::spawn(b.dir.join("temporary")));
    let mut steps = 0;
    let made = b.launcher().unpack(&archive, &temp, 0, &Stop::default(), &mut |_| steps += 1).unwrap();
    assert!(steps > 0 && temp.holds(&made) && made.ends_with("Album"), "{made:?}");
    assert_eq!(std::fs::read_dir(&made).unwrap().count(), 3);
    until("empty", || !b.jobs.active());
    assert!(b.jobs.shown().is_empty() && b.told().is_empty() && archive.exists());
    let gone = b.launcher().unpack(&b.dir.join("none.zip"), &temp, 0, &Stop::default(), &mut |_| {});
    assert_eq!(gone, Err(Trouble::say("The archive can't be opened")));
    // Without a launcher, the same.
    let alone = Launcher::none().unpack(&archive, &temp, 0, &Stop::default(), &mut |_| {}).unwrap();
    assert!(temp.holds(&alone) && alone.ends_with("Album"));
}

#[test]
fn an_archive_that_is_cancelled_leaves_nothing() {
    let b = Bench::new("unpack-cancel");
    let (archive, temp, stop) = (b.archive(200, 1 << 20), Temp::spawn(b.dir.join("temporary")), Stop::default());
    let r = b.launcher().unpack(&archive, &temp, 0, &stop, &mut |_| stop.now());
    assert_eq!(r, Err(Trouble::Stopped));
    until("clean", || !b.jobs.active() && b.unpacked() == 0);
    // From the launcher's side.
    let line = b.give(Job::Unpack { path: archive });
    b.jobs.0.list.lock().unwrap().1.iter().for_each(|e| drop(e.to.send(Event::Cancel)));
    until("clean", || !b.jobs.active() && b.unpacked() == 0);
    drop(line);
    assert!(b.told().is_empty() && !b.room.downloads().exists());
}

#[test]
fn an_archive_goes_on_when_halcyon_is_gone() {
    let b = Bench::new("unpack-gone");
    drop(b.give(Job::Unpack { path: b.archive(50, 1 << 20) }));
    until("kept", || b.room.downloads().join("Album").exists());
    until("told", || b.told() == ["Album is ready"]);
    assert_eq!(std::fs::read_dir(b.room.downloads().join("Album")).unwrap().count(), 50);
    // What went wrong is still there to see.
    drop(b.give(Job::Unpack { path: b.file("broken.zip", 100) }));
    until("failed", || b.jobs.shown().iter().any(|s| s.label == "broken.zip" && matches!(s.state, State::Failed(_))));
}

#[test]
fn there_is_one_launcher_and_it_knows_halcyon() {
    let b = Bench::new("one");
    let held = only(&b.dir).unwrap();
    assert!(held.is_some() && only(&b.dir).unwrap().is_none());
    drop(held);
    // Another test that just starts a program has it for a moment too.
    until("free", || only(&b.dir).unwrap().is_some());

    let mut line = Line::new(std::os::unix::net::UnixStream::connect(&b.socket).unwrap()).unwrap();
    line.say(&First::Halcyon { version: VERSION }).unwrap();
    let now = Now { runtime: "Monado".into(), windows: 3, ..Now::default() };
    line.say(&now).unwrap();
    until("known", || b.host.now() == Some((std::process::id() as i32, now.clone())));
    b.host.recall();
    assert!(matches!(line.hear(None), Heard::Said(halcyon_jobs::wire::Wish::Recall)));
    for ours in [true, true, false] {
        b.host.ours(ours);
    }
    for ours in [true, false] {
        assert!(matches!(line.hear(None), Heard::Said(halcyon_jobs::wire::Wish::Ours(o)) if o == ours), "said once each");
    }
    assert_eq!(b.exits.load(std::sync::atomic::Ordering::SeqCst), 0);
    line.say(&Now { exit: true, ..now.clone() }).unwrap();
    until("asked", || b.exits.load(std::sync::atomic::Ordering::SeqCst) == 1);
    // Only one that says it knows of it hears that it can be restarted.
    for _ in 0..2 {
        line.say(&Now { restart: Some(false), ..now.clone() }).unwrap();
    }
    assert!(matches!(line.hear(None), Heard::Said(halcyon_jobs::wire::Wish::Restarts)));
    assert_eq!(b.restarts.load(std::sync::atomic::Ordering::SeqCst), 0);
    line.say(&Now { restart: Some(true), ..now }).unwrap();
    until("restarted", || b.restarts.load(std::sync::atomic::Ordering::SeqCst) == 1);
    assert!(matches!(line.hear::<halcyon_jobs::wire::Wish>(Some(std::time::Duration::from_millis(50))), Heard::Quiet), "offered once");
    assert_eq!(b.exits.load(std::sync::atomic::Ordering::SeqCst), 1);
    drop(line);
    until("gone", || b.host.now().is_none());
}
