//! Real-time priority for the frame thread while the dashboard is shown, so that a busy CPU does
//! not make it miss frames. Hidden, it goes back to normal priority and leaves the game alone.
//!
//! RealtimeKit (D-Bus, org.freedesktop.RealtimeKit1) gives it, as desktop audio programs get it;
//! without that service nothing changes. Niceness would not do: the kernel shares the CPU between
//! sessions first, and only then looks at it.
//!
//! RealtimeKit demands a limit on how long a real-time thread may run without a pause
//! (RLIMIT_RTTIME); past the hard limit the kernel kills the process. So the soft limit is lower:
//! its signal puts the thread back to normal priority.

use std::sync::atomic::{AtomicBool, AtomicI32, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};

use anyhow::{Context, Result};

/// Above every normal program, and below what audio and Monado's compositor use.
const RT_PRIORITY: u32 = 5;
/// Hidden for this long, it goes down. RealtimeKit limits how often it can be asked.
const LINGER_S: f64 = 2.0;
/// The first frames prepare a lot.
const SETTLE_S: f64 = 3.0;
/// After it ran too long, it stays at normal priority for this long.
const PENALTY_S: f64 = 30.0;
/// A frame that takes this long without a pause ends the real-time priority, µs.
const SOFT_LIMIT_US: u64 = 100_000;

static FRAME_TID: AtomicI32 = AtomicI32::new(0);
static RAN_TOO_LONG: AtomicBool = AtomicBool::new(false);
static ENDED: AtomicBool = AtomicBool::new(false);

/// Without the reset flag only a privileged process may leave real-time priority again.
fn lower(tid: i32) -> bool {
    let param = libc::sched_param { sched_priority: 0 };
    unsafe { libc::sched_setscheduler(tid, libc::SCHED_OTHER | libc::SCHED_RESET_ON_FORK, &param) == 0 }
}

/// Only calls what is allowed in a signal handler.
extern "C" fn on_limit(_: libc::c_int) {
    let errno = unsafe { *libc::__errno_location() };
    lower(FRAME_TID.load(Ordering::Relaxed));
    RAN_TOO_LONG.store(true, Ordering::Relaxed);
    unsafe { *libc::__errno_location() = errno };
}

/// When to go up and down.
struct Policy {
    raised: bool,
    seen: f64,
    not_before: f64,
}

impl Policy {
    fn new(now: f64) -> Self {
        Self { raised: false, seen: now, not_before: now + SETTLE_S }
    }

    /// The change to make now, if any.
    fn step(&mut self, visible: bool, ran_too_long: bool, now: f64) -> Option<bool> {
        if ran_too_long {
            self.raised = false;
            self.not_before = now + PENALTY_S;
        }
        if visible {
            self.seen = now;
        }
        let want = if visible { self.raised || now >= self.not_before } else { self.raised && now - self.seen < LINGER_S };
        (want != std::mem::replace(&mut self.raised, want)).then_some(want)
    }
}

pub struct FramePriority {
    policy: Policy,
    /// None: switched off.
    tx: Option<Sender<bool>>,
}

impl FramePriority {
    /// Call on the frame thread. It starts at normal priority.
    pub fn new(enabled: bool, now: f64) -> Self {
        let tid = unsafe { libc::gettid() };
        FRAME_TID.store(tid, Ordering::Relaxed);
        let tx = enabled.then(|| {
            let (tx, rx) = channel();
            std::thread::Builder::new().name("priority".into()).spawn(move || worker(tid, rx)).map(|_| tx)
        });
        let tx = tx.and_then(|r| r.map_err(|e| log::warn!("[priority] {e}")).ok());
        Self { policy: Policy::new(now), tx }
    }

    /// Once a frame.
    pub fn update(&mut self, visible: bool, now: f64) {
        let Some(tx) = &self.tx else { return };
        let too_long = RAN_TOO_LONG.swap(false, Ordering::Relaxed);
        if too_long {
            log::warn!("[priority] a frame took over {} ms: normal priority for {PENALTY_S:.0} s", SOFT_LIMIT_US / 1000);
        }
        if let Some(up) = self.policy.step(visible, too_long, now)
            && tx.send(up).is_err()
        {
            self.tx = None;
        }
    }
}

impl Drop for FramePriority {
    /// Closing down takes longer than a frame.
    fn drop(&mut self) {
        if self.tx.take().is_some() {
            ENDED.store(true, Ordering::SeqCst);
            lower(FRAME_TID.load(Ordering::Relaxed));
        }
    }
}

fn worker(tid: i32, rx: Receiver<bool>) {
    let mut kit = None;
    while let Ok(mut up) = rx.recv() {
        // Only the latest counts.
        while let Ok(newer) = rx.try_recv() {
            up = newer;
        }
        if !up {
            lower(tid);
            log::info!("[priority] dashboard hidden: the frame thread has normal priority");
            continue;
        }
        let done = match &kit {
            Some(kit) => raise(kit, tid),
            None => connect().and_then(|new| raise(kit.insert(new), tid)),
        };
        if ENDED.load(Ordering::SeqCst) {
            lower(tid);
            return;
        }
        match done {
            Ok(()) => log::info!("[priority] dashboard shown: the frame thread has real-time priority {RT_PRIORITY}"),
            Err(e) => {
                log::warn!("[priority] no real-time priority, a busy CPU can make frames late: {e:#}");
                return;
            }
        }
    }
}

fn connect() -> Result<zbus::blocking::Proxy<'static>> {
    let bus = zbus::blocking::Connection::system().context("system bus")?;
    zbus::blocking::Proxy::new(&bus, "org.freedesktop.RealtimeKit1", "/org/freedesktop/RealtimeKit1", "org.freedesktop.RealtimeKit1").context("RealtimeKit")
}

fn raise(kit: &zbus::blocking::Proxy, tid: i32) -> Result<()> {
    let longest: i64 = kit.get_property("RTTimeUSecMax").context("RealtimeKit")?;
    limit(longest.max(0) as u64)?;
    kit.call_method("MakeThreadRealtime", &(tid as u64, RT_PRIORITY)).context("RealtimeKit")?;
    Ok(())
}

/// Sets the limits. The kernel raises the soft one each time it is reached, so this is done anew
/// every time.
fn limit(longest: u64) -> Result<()> {
    unsafe {
        let mut action: libc::sigaction = std::mem::zeroed();
        action.sa_sigaction = on_limit as *const () as libc::sighandler_t;
        action.sa_flags = libc::SA_RESTART;
        libc::sigemptyset(&mut action.sa_mask);
        if libc::sigaction(libc::SIGXCPU, &action, std::ptr::null_mut()) != 0 {
            return Err(std::io::Error::last_os_error()).context("SIGXCPU");
        }
        let mut now = libc::rlimit { rlim_cur: 0, rlim_max: 0 };
        libc::getrlimit(libc::RLIMIT_RTTIME, &mut now);
        let hard = now.rlim_max.min(longest);
        let new = libc::rlimit { rlim_cur: SOFT_LIMIT_US.min(hard / 2), rlim_max: hard };
        if libc::setrlimit(libc::RLIMIT_RTTIME, &new) != 0 {
            return Err(std::io::Error::last_os_error()).context("RLIMIT_RTTIME");
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn up_while_shown_and_down_a_little_after() {
        let mut p = Policy::new(0.0);
        assert_eq!(p.step(true, false, 0.1), None, "still starting");
        assert_eq!(p.step(true, false, 3.0), Some(true));
        assert_eq!(p.step(true, false, 3.1), None);
        // A quick toggle asks for nothing.
        assert_eq!(p.step(false, false, 4.0), None);
        assert_eq!(p.step(true, false, 4.5), None);
        assert_eq!(p.step(false, false, 6.4), None);
        assert_eq!(p.step(false, false, 6.6), Some(false));
        assert_eq!(p.step(false, false, 60.0), None, "a game");
        assert_eq!(p.step(true, false, 61.0), Some(true), "at once");
    }

    #[test]
    fn a_long_frame_is_not_repeated_at_once() {
        let mut p = Policy::new(0.0);
        assert_eq!(p.step(true, false, 5.0), Some(true));
        assert_eq!(p.step(true, true, 6.0), None, "the signal lowered it already");
        assert_eq!(p.step(true, false, 35.0), None);
        assert_eq!(p.step(true, false, 36.0), Some(true));
    }

    /// `cargo test ... priority -- --ignored`: with RealtimeKit running.
    #[test]
    #[ignore = "needs RealtimeKit"]
    fn a_thread_that_runs_too_long_survives() {
        std::thread::spawn(|| {
            let tid = unsafe { libc::gettid() };
            FRAME_TID.store(tid, Ordering::Relaxed);
            let policy = || unsafe { libc::sched_getscheduler(tid) } & !libc::SCHED_RESET_ON_FORK;
            let kit = connect().unwrap();
            for _ in 0..2 {
                raise(&kit, tid).unwrap();
                assert_eq!(policy(), libc::SCHED_RR);
                let start = std::time::Instant::now();
                while start.elapsed().as_millis() < 400 {
                    std::hint::spin_loop();
                }
                assert_eq!(policy(), libc::SCHED_OTHER, "lowered, not killed");
                assert!(RAN_TOO_LONG.swap(false, Ordering::Relaxed));
            }
            raise(&kit, tid).unwrap();
            assert!(lower(tid) && policy() == libc::SCHED_OTHER);
        })
        .join()
        .unwrap();
    }
}
