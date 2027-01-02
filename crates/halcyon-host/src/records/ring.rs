//! All records in rings around the user: where the places are, and the way there. They rise, go
//! round the user once while they spin, and stop with their covers towards the eyes.

use std::f32::consts::TAU;

use glam::{Mat3, Quat, Vec3};
use halcyon_records::HALF;

type Pose = (Vec3, Quat);

/// From the middle of one to the next, along a row and up, m.
const CELL: f32 = 2.0 * HALF + 0.05;
/// From the user to the rings, m.
const RADIUS: f32 = 5.0;
/// So many rows may be below the height of the eyes.
const BELOW: i32 = 2;
/// The way there, s; the last one starts this much after the first.
const FLIGHT: f32 = 5.0;
const SPREAD: f64 = 1.1;
/// Times that one turns over on the way.
const SPINS: f32 = 2.0;
/// On the way they rise above their places by this, m.
const RISE: f32 = 0.35;

/// Of a record: its place, and the way there.
#[derive(Clone, Copy, Debug)]
pub struct Place {
    from: Pose,
    begins: f64,
    middle: Vec3,
    /// Around the middle, where it starts and where it ends, rad; and how high it ends.
    angles: [f32; 2],
    high: f32,
    /// Back from a hand it goes straight there.
    direct: bool,
}

/// Around `eye`, one for each of so many, as its angle and height. The first row is at the
/// height of the eyes, then one below and one above it in turn, and with no room left below, up.
/// Each goes from straight ahead to the right.
pub fn places(count: usize, eye: Vec3, look: Quat, floor: f32) -> Vec<(f32, f32)> {
    let most = (TAU * RADIUS / CELL) as usize;
    let rows = count.div_ceil(most).max(1);
    let ahead = (look * Vec3::NEG_Z).with_y(0.0).normalize_or(Vec3::NEG_Z);
    let start = ahead.x.atan2(-ahead.z);
    // Those below stay clear of the floor, also for someone who sits.
    let low = (((eye.y - floor - HALF - 0.05) / CELL).floor() as i32).clamp(0, BELOW);
    let levels = (0..).flat_map(|n: i32| [-n, n].into_iter().skip(usize::from(n == 0 || n > low)));
    levels
        .take(rows)
        .enumerate()
        .flat_map(|(row, level)| {
            // All rows are about as full.
            let here = count / rows + usize::from(row < count % rows);
            (0..here).map(move |i| (start + TAU * i as f32 / here as f32, eye.y + level as f32 * CELL))
        })
        .collect()
}

/// 0 is ahead (-z), and it grows to the right.
fn around(middle: Vec3, radius: f32, angle: f32, high: f32) -> Vec3 {
    Vec3::new(middle.x + angle.sin() * radius, high, middle.z - angle.cos() * radius)
}

/// Upright, with the cover towards the eyes, also from above.
fn towards(pos: Vec3, eye: Vec3) -> Quat {
    let z = (eye - pos).normalize_or(Vec3::Z);
    let x = Vec3::Y.cross(z).normalize_or(Vec3::X);
    Quat::from_mat3(&Mat3::from_cols(x, z.cross(x), z))
}

fn smooth(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

impl Place {
    /// `part`: 0 for the first that starts, 1 for the last.
    pub fn new(from: Pose, part: f32, (angle, high): (f32, f32), eye: Vec3, now: f64) -> Self {
        let off = from.0 - eye;
        let begin = off.x.atan2(-off.z);
        // To the right, and at least half of the way around.
        let end = begin + TAU * 0.5 + (angle - begin - TAU * 0.5).rem_euclid(TAU);
        Self { from, begins: now + f64::from(part) * SPREAD, middle: eye, angles: [begin, end], high, direct: false }
    }

    /// Back to its place from where it is.
    pub fn back(self, from: Pose, now: f64) -> Self {
        Self { from, begins: now, direct: true, ..self }
    }

    pub fn end(&self) -> Pose {
        let pos = around(self.middle, RADIUS, self.angles[1], self.high);
        (pos, towards(pos, self.middle))
    }

    pub fn at(&self, now: f64) -> Pose {
        let t = (now - self.begins) as f32 / if self.direct { 0.7 } else { FLIGHT };
        let (pos, rot) = self.from;
        let end = self.end();
        if t <= 0.0 {
            return self.from;
        }
        if t >= 1.0 {
            return end;
        }
        let u = smooth(t);
        if self.direct {
            return (pos.lerp(end.0, u), rot.slerp(end.1, u));
        }
        // First up and outwards, clear of the user.
        let near = (pos - self.middle).with_y(0.0).length();
        let radius = near + (RADIUS - near) * smooth(t * 2.5);
        let high = pos.y + (self.high - pos.y) * smooth(t * 1.6) + RISE * (t * std::f32::consts::PI).sin().powi(2);
        let pos = around(self.middle, radius, self.angles[0] + (self.angles[1] - self.angles[0]) * u, high);
        let rot = rot.slerp(towards(pos, self.middle), smooth(t * 2.0)) * Quat::from_rotation_y(TAU * SPINS * u);
        (pos, rot.normalize())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const EYE: Vec3 = Vec3::new(0.3, 1.6, -0.2);

    #[test]
    fn every_record_has_its_own_place_in_sight_and_reach() {
        for n in [1, 5, 31, 32, 100, 400, 1000] {
            let all: Vec<Pose> = places(n, EYE, Quat::IDENTITY, 0.0).into_iter().map(|p| Place::new((Vec3::ZERO, Quat::IDENTITY), 0.0, p, EYE, 0.0).end()).collect();
            assert_eq!(all.len(), n);
            for (i, (pos, rot)) in all.iter().enumerate() {
                assert!(*pos == all[i].0 && pos.y > EYE.y - 2.1 * CELL && ((*pos - EYE).with_y(0.0).length() - RADIUS).abs() < 1e-3 && pos.distance(EYE) < 8.0, "{n}: {pos}");
                assert!((*rot * Vec3::Z).dot((EYE - *pos).normalize()) > 0.999 && (*rot * Vec3::Y).y > 0.4, "{n}");
                assert!(all[..i].iter().all(|(p, _)| p.distance(*pos) > 2.0 * HALF + 0.01), "{n}");
            }
        }
        // Two rows below before a third one above; fewer when the eyes are low.
        let rows = |n, high: f32| {
            let mut all: Vec<i32> = places(n, EYE.with_y(high), Quat::IDENTITY, 0.0).iter().map(|p| ((p.1 - high) / CELL).round() as i32).collect();
            all.dedup();
            all
        };
        assert_eq!(rows(500, 1.6), [0, -1, 1, -2, 2, 3]);
        assert_eq!(rows(300, 0.75), [0, -1, 1, 2]);
        assert_eq!(rows(200, 0.3), [0, 1, 2]);
        // The first is straight ahead, the next one to the right.
        let two = places(30, EYE, Quat::IDENTITY, 0.0);
        assert!(two[0].0.abs() < 1e-5 && around(EYE, RADIUS, two[1].0, 0.0).x > EYE.x + 0.1);
    }

    #[test]
    fn the_way_is_smooth_and_keeps_clear_of_the_user() {
        for (from, place) in [(Vec3::new(-1.2, 0.05, -0.9), 3), (Vec3::new(0.35, 0.05, -0.25), 50), (Vec3::new(1.4, 0.02, 1.0), 77)] {
            let start = (from, Quat::from_rotation_x(-1.5));
            let p = Place::new(start, 0.5, places(80, EYE, Quat::IDENTITY, 0.0)[place], EYE, 10.0);
            let (mut was, mut turned) = (p.at(10.0), 0.0);
            assert_eq!(was.0, from);
            for i in 1..=600 {
                let now = p.at(10.0 + f64::from(i) / 100.0);
                assert!(now.0.distance(was.0) < 0.2, "{i}: {} {}", was.0, now.0);
                // It leaves the user's body before it is at the height of the head.
                assert!(now.0.y < 1.2 || (now.0 - EYE).with_y(0.0).length() > 0.5, "{i}: {}", now.0);
                turned += was.1.angle_between(now.1);
                was = now;
            }
            assert!(was.0.distance(p.end().0) < 1e-5 && turned > TAU, "{turned}");
            let back = p.back((EYE, Quat::IDENTITY), 20.0);
            assert!(back.at(20.0).0 == EYE && back.at(21.0) == p.end());
        }
    }
}
