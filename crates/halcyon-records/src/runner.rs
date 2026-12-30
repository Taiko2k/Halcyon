//! A [`World`] on a thread. The frame loop says what happens and which time it is, and reads where
//! everything is, between the last two steps. If the thread is ever too slow, the records are, but
//! no frame is.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, mpsc};

use glam::{Quat, Vec3};

use crate::{STEP, World};

/// More steps than this are not made up for at once.
const CATCH_UP: u32 = 4;

enum Do {
    Put { id: u32, pos: Vec3, rot: Quat, vel: Vec3, turn: Vec3 },
    Hold(u32),
    Remove(u32),
    Floor(f32),
    Until(f64),
}

type Places = HashMap<u32, (Vec3, Quat)>;

#[derive(Default)]
struct Shared {
    /// Before the last step and after it.
    before: Places,
    after: Places,
    /// When the second is right, s.
    at: f64,
    /// So many orders are in it.
    done: u64,
    rest: bool,
}

/// Where one is.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Seen {
    pub id: u32,
    pub pos: Vec3,
    pub rot: Quat,
}

pub struct Runner {
    orders: mpsc::Sender<Do>,
    shared: Arc<Mutex<Shared>>,
    ordered: u64,
    /// The time of the frame before, s.
    last: f64,
    /// Something was ordered that isn't in `shared` yet, or things move.
    busy: bool,
}

impl Runner {
    pub fn new(floor: f32) -> std::io::Result<Self> {
        let (orders, rx) = mpsc::channel();
        let shared = Arc::new(Mutex::new(Shared { rest: true, ..Default::default() }));
        let out = shared.clone();
        std::thread::Builder::new().name("records".into()).spawn(move || run(World::new(floor), &rx, &out))?;
        Ok(Self { orders, shared, ordered: 0, last: f64::NEG_INFINITY, busy: false })
    }

    fn order(&mut self, what: Do) {
        self.busy = true;
        self.ordered += 1;
        let _ = self.orders.send(what);
    }

    pub fn put(&mut self, id: u32, pos: Vec3, rot: Quat, vel: Vec3, turn: Vec3) {
        self.order(Do::Put { id, pos, rot, vel, turn });
    }

    pub fn hold(&mut self, id: u32) {
        self.order(Do::Hold(id));
    }

    pub fn remove(&mut self, id: u32) {
        self.order(Do::Remove(id));
    }

    pub fn floor(&mut self, y: f32) {
        self.order(Do::Floor(y));
    }

    /// Once per frame. `out` gets where all are that no hand has, unless nothing has changed since
    /// the last time: false.
    pub fn frame(&mut self, now: f64, out: &mut Vec<Seen>) -> bool {
        if !self.busy {
            return false;
        }
        let _ = self.orders.send(Do::Until(now));
        let s = self.shared.lock().unwrap();
        // As it was in the frame before, which the thread has worked out by now.
        let t = (1.0 - (s.at - self.last) / f64::from(STEP)).clamp(0.0, 1.0) as f32;
        self.last = now;
        out.clear();
        out.extend(s.after.iter().map(|(&id, &(pos, rot))| {
            let (from, was) = s.before.get(&id).copied().unwrap_or((pos, rot));
            Seen { id, pos: from.lerp(pos, t), rot: was.slerp(rot, t) }
        }));
        self.busy = s.done < self.ordered || !s.rest;
        true
    }
}

fn run(mut world: World, orders: &mpsc::Receiver<Do>, shared: &Mutex<Shared>) {
    // Up to when it has been worked out.
    let (mut time, mut done) = (f64::NEG_INFINITY, 0);
    while let Ok(first) = orders.recv() {
        let (mut until, mut changed) = (None, false);
        for o in std::iter::once(first).chain(std::iter::from_fn(|| orders.try_recv().ok())) {
            if !matches!(o, Do::Until(_)) {
                changed = true;
                done += 1;
            }
            match o {
                Do::Put { id, pos, rot, vel, turn } => world.put(id, pos, rot, vel, turn),
                Do::Hold(id) => world.hold(id),
                Do::Remove(id) => world.remove(id),
                Do::Floor(y) => world.floor = y,
                Do::Until(t) => until = Some(t),
            }
        }
        let step = f64::from(STEP);
        let now = until.unwrap_or(time);
        if now - time > step * f64::from(CATCH_UP) {
            time = now - step * f64::from(CATCH_UP);
        }
        let places = |w: &World| w.places().map(|(id, pos, rot)| (id, (pos, rot))).collect::<Places>();
        let (mut before, mut rest) = (None, world.at_rest());
        while time < now {
            rest = world.at_rest();
            before = Some(places(&world));
            world.step();
            time += step;
        }
        if before.is_none() && !changed {
            continue;
        }
        let after = places(&world);
        let mut s = shared.lock().unwrap();
        s.before = before.unwrap_or_else(|| after.clone());
        // Both places are the last ones then.
        (s.after, s.at, s.done, s.rest) = (after, time, done, rest && world.at_rest());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frames_see_a_fall_and_then_nothing_new() {
        let mut r = Runner::new(0.0).unwrap();
        let mut seen = Vec::new();
        assert!(!r.frame(0.0, &mut seen));
        r.put(7, Vec3::Y, Quat::IDENTITY, Vec3::ZERO, Vec3::ZERO);
        let (mut now, mut lowest, mut frames) = (10.0, f32::INFINITY, 0);
        while r.frame(now, &mut seen) {
            for s in &seen {
                assert_eq!(s.id, 7);
                lowest = lowest.min(s.pos.y);
            }
            now += 1.0 / 90.0;
            frames += 1;
            assert!(frames < 2000);
            std::thread::sleep(std::time::Duration::from_micros(300));
        }
        assert!(lowest < 0.17 && frames > 30, "{lowest} after {frames}");
        r.remove(7);
        while r.frame(now, &mut seen) {
            now += 0.01;
            std::thread::sleep(std::time::Duration::from_micros(300));
        }
        assert!(seen.is_empty());
    }
}
