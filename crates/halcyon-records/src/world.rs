//! The simulation. Steps of a fixed length, each with one search for contacts and a few short
//! substeps in which the contacts push like very stiff, strongly damped springs; what they pushed
//! with is where the next step starts. That keeps high piles calm with little work. What has come
//! to rest sleeps, and costs nothing until something that moves touches it.

use std::collections::HashMap;

use glam::{Mat3A, Quat, Vec3, Vec3A};

use crate::contact::{self, BOX, Place, Touch};

/// Length of a step, s.
pub const STEP: f32 = 1.0 / 120.0;
const SUBSTEPS: usize = 4;
const H: f32 = STEP / SUBSTEPS as f32;

const GRAVITY: f32 = 9.81;
const MASS: f32 = 0.25;
const FRICTION: f32 = 0.45;
/// Of the speed at which it lands; and slower than this, m/s, it doesn't bounce.
const BOUNCE: f32 = 0.12;
const BOUNCE_FROM: f32 = 0.9;
/// Air: along its flat side and across it, 1/m (times the speed), and for its turning, 1/s.
const AIR: [f32; 2] = [0.04, 0.28];
const AIR_TURN: f32 = 0.9;
const FASTEST: f32 = 12.0;
const FASTEST_TURN: f32 = 25.0;

/// How stiff contacts are, Hz (at most a quarter of the substeps in a second; with less, high piles sag
/// into each other), how damped, and how fast what overlaps is pushed apart, m/s.
const HERTZ: f32 = 0.18 / H;
const DAMPED: f32 = 10.0;
const PUSH: f32 = 1.2;
/// So much overlap is left alone, m.
const SLOP: f32 = 0.0003;
/// Contacts are looked for this far ahead, m, and as far as the two come closer in a step.
const AHEAD: f32 = 0.0015;
/// A contact point is the one of the step before if it is this close to it, m.
const SAME: f32 = 0.02;

/// One falls asleep that has stayed within this, m and rad, for this long, s, as have all that it
/// touches. In a high pile there is always a little trembling, so its speed at one moment says nothing.
const STILL: (f32, f32) = (0.0025, 0.02);
const SLEEP_AFTER: f32 = 0.5;
/// It wakes others while it is faster than this, m/s and rad/s.
const WAKES: (f32, f32) = (0.12, 0.8);
/// One that is nearly still is slowed down by this, 1/s, so that it gets there.
const CALM: f32 = 4.0;

#[derive(Clone, Debug)]
struct Body {
    id: u32,
    pos: Vec3A,
    rot: Quat,
    vel: Vec3A,
    turn: Vec3A,
    still: f32,
    /// Where it began to be still.
    rested: (Vec3A, Quat),
    asleep: bool,
    /// In a hand: it has no weight and meets nothing.
    held: bool,
    // Of the step that goes on.
    inv: Mat3A,
    moved: Vec3A,
    turned: Vec3A,
}

impl Body {
    fn place(&self) -> Place {
        Place { pos: self.pos, axes: Mat3A::from_quat(self.rot) }
    }

    fn reach(&self) -> Vec3A {
        let m = Mat3A::from_quat(self.rot);
        m.x_axis.abs() * BOX[0] + m.y_axis.abs() * BOX[1] + m.z_axis.abs() * BOX[2]
    }

    fn wakes(&self) -> bool {
        self.free() && (self.vel.length_squared() > WAKES.0 * WAKES.0 || self.turn.length_squared() > WAKES.1 * WAKES.1)
    }

    fn free(&self) -> bool {
        !self.asleep && !self.held
    }
}

/// How hard it is to turn about each of its axes, inverted.
fn inverse_inertia() -> Vec3A {
    let [x, y, z] = BOX.map(|h| h * h);
    let m = MASS / 3.0;
    Vec3A::new(1.0 / (m * (y + z)), 1.0 / (m * (x + z)), 1.0 / (m * (x + y)))
}

#[derive(Clone, Copy, Debug, Default)]
struct Pushed {
    /// In the frame of the second box, which every contact has.
    local: Vec3A,
    along: f32,
    side: [f32; 2],
}

/// What a contact pushed with, for the next step.
#[derive(Clone, Copy, Debug)]
struct Kept {
    points: [Pushed; 4],
    count: usize,
    /// In the frame of the second box.
    normal: Vec3A,
    age: u32,
}

#[derive(Clone, Copy, Debug, Default)]
struct Point {
    ra: Vec3A,
    rb: Vec3A,
    /// The distance without what the bodies have moved since the start of the step.
    base: f32,
    mass: f32,
    side_mass: [f32; 2],
    pushed: Pushed,
    /// How fast the two came together at the start, m/s, below 0.
    came: f32,
    most: f32,
}

struct Contact {
    /// None: the ground.
    a: Option<usize>,
    b: usize,
    n: Vec3A,
    sides: [Vec3A; 2],
    points: [Point; 4],
    count: usize,
    key: (u32, u32),
}

/// The ground, in the key of a contact.
const GROUND: u32 = u32::MAX;

pub struct World {
    pub floor: f32,
    bodies: Vec<Body>,
    kept: HashMap<(u32, u32), Kept>,
    step: u32,
    contacts: Vec<Contact>,
    order: Vec<usize>,
}

impl World {
    pub fn new(floor: f32) -> Self {
        Self { floor, bodies: Vec::new(), kept: HashMap::new(), step: 0, contacts: Vec::new(), order: Vec::new() }
    }

    /// A new one, or an old one that is let go of here.
    pub fn put(&mut self, id: u32, pos: Vec3, rot: Quat, vel: Vec3, turn: Vec3) {
        if ![pos.is_finite(), rot.is_finite(), vel.is_finite(), turn.is_finite()].iter().all(|f| *f) {
            return;
        }
        self.remove(id);
        let mut pos = Vec3A::from(pos);
        let rot = rot.normalize();
        let (vel, turn) = (Vec3A::from(vel).clamp_length_max(FASTEST), Vec3A::from(turn).clamp_length_max(FASTEST_TURN));
        let mut b = Body { id, pos, rot, vel, turn, still: 0.0, rested: (pos, rot), asleep: false, held: false, inv: Mat3A::ZERO, moved: Vec3A::ZERO, turned: Vec3A::ZERO };
        // A hand can reach below the ground.
        pos.y = pos.y.max(self.floor + b.reach().y);
        b.pos = pos;
        self.bodies.push(b);
    }

    /// Into a hand: what lay on it falls.
    pub fn hold(&mut self, id: u32) {
        self.wake_around(id);
        if let Some(b) = self.bodies.iter_mut().find(|b| b.id == id) {
            (b.held, b.asleep) = (true, false);
        }
        self.kept.retain(|k, _| k.0 != id && k.1 != id);
    }

    pub fn remove(&mut self, id: u32) {
        self.wake_around(id);
        self.bodies.retain(|b| b.id != id);
        self.kept.retain(|k, _| k.0 != id && k.1 != id);
    }

    /// It touched these, and they may have rested on it.
    fn wake_around(&mut self, id: u32) {
        let near: Vec<u32> = self.kept.keys().filter(|k| k.0 == id || k.1 == id).map(|k| if k.0 == id { k.1 } else { k.0 }).collect();
        for b in self.bodies.iter_mut().filter(|b| near.contains(&b.id)) {
            (b.asleep, b.still) = (false, STEP);
        }
    }

    /// Everything lies still.
    pub fn at_rest(&self) -> bool {
        self.bodies.iter().all(|b| !b.free())
    }

    pub fn awake(&self) -> usize {
        self.bodies.iter().filter(|b| b.free()).count()
    }

    /// All that aren't in a hand.
    pub fn places(&self) -> impl Iterator<Item = (u32, Vec3, Quat)> + '_ {
        self.bodies.iter().filter(|b| !b.held).map(|b| (b.id, b.pos.into(), b.rot))
    }

    pub fn step(&mut self) {
        if self.at_rest() {
            return;
        }
        self.step = self.step.wrapping_add(1);
        self.find();
        let inertia = inverse_inertia();
        for b in &mut self.bodies {
            let m = Mat3A::from_quat(b.rot);
            b.inv = if b.free() { m * Mat3A::from_diagonal(inertia.into()) * m.transpose() } else { Mat3A::ZERO };
            (b.moved, b.turned) = (Vec3A::ZERO, Vec3A::ZERO);
        }
        self.prepare();
        for _ in 0..SUBSTEPS {
            self.fall();
            self.solve(true, true);
            self.go();
            self.solve(false, false);
        }
        self.bounce();
        self.finish();
    }

    // ---- contacts

    fn find(&mut self) {
        self.contacts.clear();
        let place: Vec<Place> = self.bodies.iter().map(Body::place).collect();
        // How far a corner may turn, and the middle go, in this step.
        let swing: Vec<f32> = self.bodies.iter().map(|b| if b.free() { b.turn.length() * HALF_DIAGONAL * STEP } else { 0.0 }).collect();
        let go: Vec<Vec3A> = self.bodies.iter().map(|b| if b.free() { b.vel * STEP } else { Vec3A::ZERO }).collect();
        let boxes: Vec<(Vec3A, Vec3A)> = self.bodies.iter().zip(swing.iter().zip(&go)).map(|(b, (s, go))| {
            let r = b.reach() + Vec3A::splat(AHEAD + s);
            (b.pos - r + go.min(Vec3A::ZERO), b.pos + r + go.max(Vec3A::ZERO))
        }).collect();
        for (i, b) in self.bodies.iter().enumerate().filter(|(_, b)| b.free()) {
            if let Some(t) = contact::ground(&place[i], self.floor, AHEAD + swing[i] + go[i].length()) {
                self.contacts.push(new_contact(None, i, (GROUND, b.id), &t, &self.bodies, self.kept.get(&(GROUND, b.id))));
            }
        }
        // From left to right, each with those that begin before it ends.
        self.order.clear();
        self.order.extend((0..self.bodies.len()).filter(|i| !self.bodies[*i].held));
        self.order.sort_unstable_by(|i, j| boxes[*i].0.x.total_cmp(&boxes[*j].0.x));
        let mut touched = Vec::new();
        for (n, &i) in self.order.iter().enumerate() {
            for &j in &self.order[n + 1..] {
                if boxes[j].0.x > boxes[i].1.x {
                    break;
                }
                if (!self.bodies[i].free() && !self.bodies[j].free()) || boxes[i].0.cmpgt(boxes[j].1).any() || boxes[j].0.cmpgt(boxes[i].1).any() {
                    continue;
                }
                // Always the same one first.
                let (a, b) = if self.bodies[i].id < self.bodies[j].id { (i, j) } else { (j, i) };
                let key = (self.bodies[a].id, self.bodies[b].id);
                let kept = self.kept.get(&key);
                let was = kept.map(|k| place[b].axes * k.normal);
                let Some(t) = contact::boxes(&place[a], &place[b], AHEAD + swing[a] + swing[b] + (go[a] - go[b]).length(), was) else { continue };
                if t.points[..t.count].iter().any(|p| p.apart < SLOP) {
                    touched.push((a, b));
                }
                self.contacts.push(new_contact(Some(a), b, key, &t, &self.bodies, kept));
            }
        }
        // From the ground up, and back down: the weight of a high pile gets through in few rounds.
        let height = |c: &Contact| c.a.map_or(f32::NEG_INFINITY, |a| self.bodies[a].pos.y + self.bodies[c.b].pos.y);
        self.contacts.sort_by_cached_key(|c| ordered(height(c)));
        // One that moves wakes what it touches; the rest of that pile only if these move, too.
        for (a, b) in touched {
            for (one, other) in [(a, b), (b, a)] {
                if self.bodies[one].asleep && self.bodies[other].wakes() {
                    (self.bodies[one].asleep, self.bodies[one].still) = (false, STEP);
                }
            }
        }
    }

    fn prepare(&mut self) {
        let Self { contacts, bodies, .. } = self;
        for c in contacts {
            let (ma, ia) = c.a.map_or((0.0, Mat3A::ZERO), |a| (inv_mass(&bodies[a]), bodies[a].inv));
            let (mb, ib) = (inv_mass(&bodies[c.b]), bodies[c.b].inv);
            for p in &mut c.points[..c.count] {
                let along = |d: Vec3A| {
                    let (x, y) = (p.ra.cross(d), p.rb.cross(d));
                    let k = ma + mb + x.dot(ia * x) + y.dot(ib * y);
                    if k > 0.0 { 1.0 / k } else { 0.0 }
                };
                (p.mass, p.side_mass) = (along(c.n), c.sides.map(along));
                p.came = between(bodies, c.a, c.b, p).dot(c.n);
            }
        }
    }

    /// Weight and air, for one substep.
    fn fall(&mut self) {
        for b in self.bodies.iter_mut().filter(|b| b.free()) {
            let flat = b.rot * Vec3::Z;
            let across = Vec3A::from(flat) * b.vel.dot(flat.into());
            let speed = b.vel.length();
            b.vel -= (across * AIR[1] + (b.vel - across) * AIR[0]) * (speed * H).min(1.0);
            b.vel.y -= GRAVITY * H;
            let calm = if b.still > SLEEP_AFTER * 0.3 { CALM } else { 0.0 };
            b.turn *= 1.0 / (1.0 + (AIR_TURN + calm) * H);
            b.vel *= 1.0 / (1.0 + calm * H);
            b.turn = b.turn.clamp_length_max(FASTEST_TURN);
        }
    }

    fn go(&mut self) {
        for b in self.bodies.iter_mut().filter(|b| b.free()) {
            b.moved += b.vel * H;
            b.turned += b.turn * H;
        }
    }

    /// `soft`: overlaps are pushed apart. Without it only what that added too much is taken away.
    fn solve(&mut self, soft: bool, warm: bool) {
        let omega = std::f32::consts::TAU * HERTZ;
        let a1 = 2.0 * DAMPED + H * omega;
        let a2 = H * omega * a1;
        let (rate, stiff, give) = (omega / a1, a2 / (1.0 + a2), 1.0 / (1.0 + a2));
        let Self { contacts, bodies, .. } = self;
        if warm {
            for c in contacts.iter() {
                let mut sum = [Vec3A::ZERO; 3];
                for p in &c.points[..c.count] {
                    let push = c.n * p.pushed.along + c.sides[0] * p.pushed.side[0] + c.sides[1] * p.pushed.side[1];
                    sum = [sum[0] + push, sum[1] + p.ra.cross(push), sum[2] + p.rb.cross(push)];
                }
                apply(bodies, c, sum);
            }
        }
        let last = contacts.len().wrapping_sub(1);
        for k in 0..contacts.len() {
            let c = &mut contacts[if soft { last - k } else { k }];
            let (ma, ia, mut va, mut wa, sa, ta) = c.a.map_or((0.0, Mat3A::ZERO, Vec3A::ZERO, Vec3A::ZERO, Vec3A::ZERO, Vec3A::ZERO), |a| {
                let b = &bodies[a];
                (inv_mass(b), b.inv, b.vel, b.turn, b.moved, b.turned)
            });
            let b = &bodies[c.b];
            let (mb, ib, mut vb, mut wb, sb, tb) = (inv_mass(b), b.inv, b.vel, b.turn, b.moved, b.turned);
            let shift = sb - sa;
            for p in &mut c.points[..c.count] {
                let swing = |t: Vec3A, r: Vec3A| { let once = t.cross(r); once + t.cross(once) * 0.5 };
                let apart = p.base + (shift + swing(tb, p.rb) - swing(ta, p.ra)).dot(c.n);
                let (want, stiff, give) = if apart > 0.0 {
                    (apart / H, 1.0, 0.0)
                } else if soft {
                    ((rate * (apart + SLOP).min(0.0)).max(-PUSH), stiff, give)
                } else {
                    (0.0, 1.0, 0.0)
                };
                let v = vb + wb.cross(p.rb) - va - wa.cross(p.ra);
                let add = -p.mass * stiff * (v.dot(c.n) + want) - give * p.pushed.along;
                let new = (p.pushed.along + add).max(0.0);
                let push = c.n * (new - p.pushed.along);
                p.pushed.along = new;
                p.most = p.most.max(new);
                (va, wa) = (va - push * ma, wa - ia * p.ra.cross(push));
                (vb, wb) = (vb + push * mb, wb + ib * p.rb.cross(push));
            }
            for p in &mut c.points[..c.count] {
                let v = vb + wb.cross(p.rb) - va - wa.cross(p.ra);
                let mut side = [0, 1].map(|k| p.pushed.side[k] - p.side_mass[k] * v.dot(c.sides[k]));
                let (len, most) = (side[0].hypot(side[1]), FRICTION * p.pushed.along);
                if len > most {
                    side = side.map(|s| s * most / len);
                }
                let push = c.sides[0] * (side[0] - p.pushed.side[0]) + c.sides[1] * (side[1] - p.pushed.side[1]);
                p.pushed.side = side;
                (va, wa) = (va - push * ma, wa - ia * p.ra.cross(push));
                (vb, wb) = (vb + push * mb, wb + ib * p.rb.cross(push));
            }
            if let Some(a) = c.a {
                (bodies[a].vel, bodies[a].turn) = (va, wa);
            }
            (bodies[c.b].vel, bodies[c.b].turn) = (vb, wb);
        }
    }

    fn bounce(&mut self) {
        let Self { contacts, bodies, .. } = self;
        for c in contacts {
            for i in 0..c.count {
                let p = c.points[i];
                if p.came > -BOUNCE_FROM || p.most <= 0.0 {
                    continue;
                }
                let v = between(bodies, c.a, c.b, &p).dot(c.n);
                let new = (p.pushed.along - p.mass * (v + BOUNCE * p.came)).max(0.0);
                let push = c.n * (new - p.pushed.along);
                c.points[i].pushed.along = new;
                apply(bodies, c, [push, p.ra.cross(push), p.rb.cross(push)]);
            }
        }
    }

    fn finish(&mut self) {
        for b in self.bodies.iter_mut().filter(|b| b.free()) {
            b.pos += b.moved;
            let turned = Vec3::from(b.turned);
            b.rot = (Quat::from_scaled_axis(turned) * b.rot).normalize();
            if b.pos.distance_squared(b.rested.0) < STILL.0 * STILL.0 && b.rot.dot(b.rested.1).abs() > (STILL.1 * 0.5).cos() {
                b.still += STEP;
            } else {
                (b.still, b.rested) = (0.0, (b.pos, b.rot));
            }
        }
        for c in &self.contacts {
            let back = self.bodies[c.b].rot.inverse();
            let mut points = c.points.map(|p| p.pushed);
            for (new, old) in points.iter_mut().zip(&c.points) {
                new.local = Vec3A::from(back * Vec3::from(old.rb + self.bodies[c.b].turned.cross(old.rb)));
            }
            self.kept.insert(c.key, Kept { points, count: c.count, normal: Vec3A::from(back * Vec3::from(c.n)), age: self.step });
        }
        // Contacts between sleepers are kept: they say who lies on whom.
        let asleep: HashMap<u32, bool> = self.bodies.iter().map(|b| (b.id, !b.free())).collect();
        let sleeps = |id: u32| id == GROUND || asleep.get(&id).copied().unwrap_or(false);
        self.kept.retain(|k, v| v.age == self.step || sleeps(k.0) && sleeps(k.1));
        self.sleep();
    }

    /// Bit by bit, so that a pile is quiet below while more falls on it.
    fn sleep(&mut self) {
        let mut ready: Vec<bool> = self.bodies.iter().map(|b| b.still >= SLEEP_AFTER).collect();
        for c in &self.contacts {
            // Only near each other doesn't count.
            if let Some(a) = c.a.filter(|_| c.points[..c.count].iter().any(|p| p.pushed.along > 0.0)) {
                let calm = |i: usize| self.bodies[i].asleep || self.bodies[i].still >= SLEEP_AFTER;
                let (x, y) = (calm(a), calm(c.b));
                ready[a] &= y;
                ready[c.b] &= x;
            }
        }
        for (b, ready) in self.bodies.iter_mut().zip(ready) {
            if b.free() && ready {
                (b.asleep, b.vel, b.turn) = (true, Vec3A::ZERO, Vec3A::ZERO);
            }
        }
    }
}

/// Sorts like the number.
fn ordered(x: f32) -> i32 {
    let b = x.to_bits() as i32;
    b ^ (((b >> 31) as u32) >> 1) as i32
}

/// From the middle to a corner, m.
const HALF_DIAGONAL: f32 = 0.223;

fn inv_mass(b: &Body) -> f32 {
    if b.free() { 1.0 / MASS } else { 0.0 }
}

/// How fast the second moves away from the first, at a point.
fn between(bodies: &[Body], a: Option<usize>, b: usize, p: &Point) -> Vec3A {
    let of = |b: &Body, r: Vec3A| b.vel + b.turn.cross(r);
    of(&bodies[b], p.rb) - a.map_or(Vec3A::ZERO, |a| of(&bodies[a], p.ra))
}

/// The push on the second, and how it turns the first and the second.
fn apply(bodies: &mut [Body], c: &Contact, [push, ta, tb]: [Vec3A; 3]) {
    if let Some(a) = c.a {
        let a = &mut bodies[a];
        a.vel -= push * inv_mass(a);
        a.turn -= a.inv * ta;
    }
    let b = &mut bodies[c.b];
    b.vel += push * inv_mass(b);
    b.turn += b.inv * tb;
}

fn new_contact(a: Option<usize>, b: usize, key: (u32, u32), t: &Touch, bodies: &[Body], kept: Option<&Kept>) -> Contact {
    let n = t.normal;
    let one = if n.x.abs() < 0.7 { Vec3A::X } else { Vec3A::Z }.cross(n).normalize();
    let mut points = [Point::default(); 4];
    let back = bodies[b].rot.inverse();
    for (p, t) in points.iter_mut().zip(&t.points[..t.count]) {
        p.ra = a.map_or(Vec3A::ZERO, |a| t.at - bodies[a].pos);
        p.rb = t.at - bodies[b].pos;
        p.base = t.apart;
        let local = Vec3A::from(back * Vec3::from(p.rb));
        let old = kept.and_then(|k| k.points[..k.count].iter().filter(|o| o.local.distance_squared(local) < SAME * SAME).min_by(|x, y| x.local.distance_squared(local).total_cmp(&y.local.distance_squared(local))));
        p.pushed = old.copied().unwrap_or_default();
    }
    Contact { a, b, n, sides: [one, n.cross(one)], points, count: t.count, key }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f32::consts::FRAC_PI_2;

    fn flat() -> Quat {
        Quat::from_rotation_x(-FRAC_PI_2)
    }

    /// Runs until all lie still; panics if that takes longer than `most` seconds.
    fn settle(w: &mut World, most: f32) -> f32 {
        let mut t = 0.0;
        while !w.at_rest() {
            assert!(t < most, "{} of {} still move after {most} s", w.awake(), w.bodies.len());
            w.step();
            check(w);
            t += STEP;
        }
        t
    }

    fn check(w: &World) {
        for b in &w.bodies {
            assert!(b.pos.is_finite() && b.rot.is_finite());
            let low = b.pos.y - b.reach().y;
            assert!(low > w.floor - 0.015, "{} is {} under the floor", b.id, w.floor - low);
            assert!(b.vel.length() < 14.0, "{} has {}", b.id, b.vel.length());
        }
    }

    /// The deepest overlap of two, m.
    fn overlap(w: &World) -> f32 {
        let mut most: f32 = 0.0;
        for (i, a) in w.bodies.iter().enumerate() {
            for b in &w.bodies[i + 1..] {
                if let Some(t) = contact::boxes(&a.place(), &b.place(), 0.0, None) {
                    most = t.points[..t.count].iter().fold(most, |m, p| m.max(-p.apart));
                }
            }
        }
        most
    }

    fn rain(w: &mut World, n: u32, every: usize) {
        let mut r = 12345u32;
        let mut next = move || {
            r ^= r << 13;
            r ^= r >> 17;
            r ^= r << 5;
            r as f32 / u32::MAX as f32 * 2.0 - 1.0
        };
        for id in 0..n {
            let rot = Quat::from_rotation_y(next() * 3.1) * Quat::from_rotation_x(-FRAC_PI_2 + next() * 0.6) * Quat::from_rotation_y(next() * 0.5);
            let angle = id as f32 * 2.4;
            let r = 0.45 * ((id * 7 % 10) as f32 / 10.0).sqrt();
            w.put(id, Vec3::new(r * angle.cos(), 4.0, r * angle.sin()), rot, Vec3::NEG_Y, Vec3::new(next(), next(), next()) * 1.5);
            for _ in 0..every {
                w.step();
                check(w);
            }
        }
    }

    #[test]
    fn one_falls_and_lies_on_the_floor() {
        let mut w = World::new(0.1);
        w.put(1, Vec3::new(0.0, 3.0, 0.0), Quat::from_rotation_x(-1.2), Vec3::ZERO, Vec3::X);
        let t = settle(&mut w, 6.0);
        let (_, pos, rot) = w.places().next().unwrap();
        assert!((pos.y - 0.1 - BOX[2]).abs() < 0.002, "at {pos} after {t} s");
        assert!((rot * Vec3::Z).y.abs() > 0.999);
    }

    #[test]
    fn a_stack_grows_and_stays_as_it_is() {
        let mut w = World::new(0.0);
        for i in 0..30 {
            w.put(i, Vec3::new(0.0, BOX[2] * (2 * i + 1) as f32 + 0.02, 0.0), flat(), Vec3::ZERO, Vec3::ZERO);
            (0..30).for_each(|_| w.step());
        }
        settle(&mut w, 3.0);
        for (id, pos, _) in w.places() {
            assert!(pos.with_y(0.0).length() < 0.005, "{id} at {pos}");
        }
        let mut heights: Vec<(u32, f32)> = w.places().map(|p| (p.0, p.1.y)).collect();
        heights.sort_by(|a, b| a.1.total_cmp(&b.1));
        assert!(heights.windows(2).all(|h| h[0].0 < h[1].0), "in another order: {heights:?}");
        // They give way a little under the weight, but as they are drawn, none cuts into another.
        assert!(heights.windows(2).all(|h| h[1].1 - h[0].1 > 2.0 * crate::HALF_THICK), "{heights:?}");
    }

    #[test]
    fn a_hundred_pile_up_and_come_to_rest() {
        let mut w = World::new(0.0);
        rain(&mut w, 100, 8);
        let t = settle(&mut w, 15.0);
        let deep = overlap(&w);
        let high = w.places().map(|p| p.1.y).fold(0.0, f32::max);
        println!("rest after {t:.1} s, overlap {:.1} mm, {high:.2} m high", deep * 1000.0);
        assert!(deep < 0.004 && high < 1.0);
        assert!(w.places().all(|p| p.1.with_y(0.0).length() < 2.5));
    }

    #[test]
    fn a_fast_one_does_not_pass_through_another() {
        let mut w = World::new(0.0);
        w.put(1, Vec3::new(0.0, BOX[2], 0.0), flat(), Vec3::ZERO, Vec3::ZERO);
        settle(&mut w, 2.0);
        w.put(2, Vec3::new(0.0, 1.0, 0.0), flat(), Vec3::NEG_Y * 12.0, Vec3::ZERO);
        settle(&mut w, 5.0);
        let y = |id| w.places().find(|p| p.0 == id).unwrap().1.y;
        assert!(y(2) > y(1) + BOX[2], "{} on {}", y(2), y(1));
    }

    #[test]
    fn taking_one_wakes_what_lay_on_it() {
        let mut w = World::new(0.0);
        for i in 0..5 {
            w.put(i, Vec3::new(0.0, BOX[2] * (2 * i + 1) as f32, 0.0), flat(), Vec3::ZERO, Vec3::ZERO);
        }
        settle(&mut w, 2.0);
        w.hold(0);
        assert!(!w.at_rest());
        assert_eq!(w.places().count(), 4);
        settle(&mut w, 3.0);
        assert!(w.places().find(|p| p.0 == 1).unwrap().1.y < 2.0 * BOX[2]);
        // Let go inside the others, it is pushed out without a bang.
        w.put(0, Vec3::new(0.02, BOX[2] * 3.0, 0.0), Quat::from_rotation_x(0.3) * flat(), Vec3::ZERO, Vec3::ZERO);
        settle(&mut w, 6.0);
        assert!(w.places().all(|p| p.1.length() < 0.8));
        w.put(9, Vec3::NAN, flat(), Vec3::ZERO, Vec3::ZERO);
        assert_eq!(w.places().count(), 5);
    }
}
