//! Moving a free panel with the grip: the grabbed point stays on the laser at
//! the distance it was grabbed at, and the panel keeps turning towards the head while it moves.
//! Positions are in the dashboard anchor's frame.
//!
//! Orientation: yaw towards the head, never roll. Pitch is either a fixed lean (the keyboard's
//! 30° back, so its tilt survives the turn) or, with no lean, the full elevation towards the
//! head. The panel's normal is its +Z.

use glam::{Quat, Vec3};
use halcyon_proto::{Hand, Pose, Poses};

/// Time constant of the turn towards the head (seconds): the panel closes about 63% of the
/// remaining angle in this time, whatever the frame rate.
pub const TURN_TAU_S: f32 = 0.12;

/// Up to the first angle from the middle of the page, as the head sees it, a panel is flush with the
/// page, and from the second on it faces the head, rad. The page's edge is at about the second.
const FLUSH: [f32; 2] = [0.2, 0.42];

/// A panel is pushed and pulled between these distances from the hand, m.
const NEAREST: f32 = 0.3;
const FARTHEST: f32 = 4.0;

/// How a dragged panel is tilted.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Tilt {
    /// Leans back by this many radians, whatever the head's height.
    Lean(f32),
    /// Faces the head, up and down as well.
    ToHead,
    /// Flush with the dashboard's page while it is before the middle of that, as the head sees it, and
    /// further out it turns towards the head.
    Page {
        /// The middle of the page.
        middle: Vec3,
        /// Where the axis is that the dashboard is bent around, and none if it is flat.
        axis_z: Option<f32>,
    },
}

/// A pose's position and laser direction in the anchor's frame.
pub fn in_anchor(poses: &Poses, p: Pose) -> Option<(Vec3, Vec3)> {
    let a = poses.anchor?;
    let inv = Quat::from_array(a.rot).inverse();
    Some((inv * (Vec3::from(p.pos) - Vec3::from(a.pos)), inv * (Quat::from_array(p.rot) * Vec3::NEG_Z)))
}

/// The rotation of a panel at `pos` that turns it towards `head`: yaw, then the tilt, no roll.
pub fn facing(pos: Vec3, head: Vec3, tilt: Tilt) -> Quat {
    if let Tilt::Page { middle, axis_z } = tilt {
        let flush = Quat::from_rotation_y(-axis_z.map_or(0.0, |z| pos.x.atan2(z - pos.z)));
        let out = (pos - head).normalize_or_zero().dot((middle - head).normalize_or_zero()).clamp(-1.0, 1.0).acos();
        let way = ((out - FLUSH[0]) / (FLUSH[1] - FLUSH[0])).clamp(0.0, 1.0);
        return flush.slerp(facing(pos, head, Tilt::ToHead), way * way * (3.0 - 2.0 * way));
    }
    let d = head - pos;
    let yaw = if d.x.abs() + d.z.abs() > 1e-4 { d.x.atan2(d.z) } else { 0.0 };
    let pitch = match tilt {
        Tilt::Lean(l) => -l,
        _ => -(d.y / d.length().max(1e-6)).clamp(-1.0, 1.0).asin(),
    };
    Quat::from_rotation_y(yaw) * Quat::from_rotation_x(pitch)
}

/// Where a panel's centre goes (and how it is turned) so that its grabbed point `grip_local`
/// (panel frame) sits at `cursor`. The turn depends on the position and the position on the
/// turn, so this settles it by iteration (the grab point is centimetres from the centre).
pub fn place(cursor: Vec3, head: Vec3, grip_local: Vec3, tilt: Tilt) -> (Vec3, Quat) {
    let mut pos = cursor - grip_local;
    let mut rot = facing(pos, head, tilt);
    for _ in 0..8 {
        pos = cursor - rot * grip_local;
        rot = facing(pos, head, tilt);
    }
    (cursor - rot * grip_local, rot)
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Drag {
    pub hand: Hand,
    /// The panel's position at the grab.
    pub p0: Vec3,
    grip_local: Vec3,
    tilt: Tilt,
    /// Distance along the laser from the hand to the grabbed point.
    reach: f32,
    /// What the laser misses the grabbed point by at the grab, so that point never jumps.
    bias: Vec3,
    /// The panel's current (eased) rotation and the time it was updated.
    rot: Quat,
    last_ns: u64,
}

impl Drag {
    /// Starts a drag of a panel at `pos` / `rot` (its current pose) by `grip_local`.
    pub fn begin(poses: &Poses, hand: Hand, pos: Vec3, rot: Quat, grip_local: Vec3, tilt: Tilt, now_ns: u64) -> Option<Self> {
        let (h0, d0) = in_anchor(poses, poses.hands[hand as usize]?)?;
        in_anchor(poses, poses.head)?;
        let reach = (pos + rot * grip_local).distance(h0);
        let bias = (pos + rot * grip_local) - (h0 + d0.normalize_or_zero() * reach);
        Some(Self { hand, p0: pos, grip_local, tilt, reach, bias, rot, last_ns: now_ns })
    }

    /// Nearer (below 1) or further away, by this factor.
    pub fn push(&mut self, factor: f32) {
        self.reach = (self.reach * factor).clamp(NEAREST.min(self.reach), FARTHEST.max(self.reach));
    }

    /// The panel's pose now: the rotation eases from where it is towards facing the head
    /// (frame-rate independent), and the position follows from it so the grabbed point stays
    /// under the laser.
    pub fn target(&mut self, poses: &Poses, now_ns: u64) -> Option<(Vec3, Quat)> {
        let (h, d) = in_anchor(poses, poses.hands[self.hand as usize]?)?;
        let (head, _) = in_anchor(poses, poses.head)?;
        let cursor = h + d.normalize_or_zero() * self.reach + self.bias;
        let (_, want) = place(cursor, head, self.grip_local, self.tilt);
        let dt = now_ns.saturating_sub(self.last_ns) as f32 * 1e-9;
        self.last_ns = self.last_ns.max(now_ns);
        let alpha = 1.0 - (-dt / TURN_TAU_S).exp();
        self.rot = self.rot.slerp(want, alpha).normalize();
        Some((cursor - self.rot * self.grip_local, self.rot))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn poses(head: Vec3, hand: Vec3, aim: Vec3) -> Poses {
        let rot = Quat::from_rotation_arc(Vec3::NEG_Z, aim.normalize());
        Poses {
            head: Pose { pos: head.to_array(), rot: [0.0, 0.0, 0.0, 1.0] },
            hands: [None, Some(Pose { pos: hand.to_array(), rot: rot.to_array() })],
            anchor: Some(Pose::default()),
        }
    }

    #[test]
    fn before_the_page_it_is_flush_and_further_out_it_faces_the_head() {
        let (head, middle) = (Vec3::new(0.0, 0.1, 1.2), Vec3::new(0.0, 0.3, -0.3));
        for axis_z in [None, Some(2.7)] {
            let tilt = Tilt::Page { middle, axis_z };
            for pos in [Vec3::new(0.0, 0.28, -0.15), Vec3::new(0.15, 0.2, -0.1), Vec3::new(0.0, 0.35, -0.8)] {
                let page = axis_z.map_or(Vec3::Z, |z| Vec3::new(-pos.x, 0.0, z - pos.z).normalize());
                assert!((facing(pos, head, tilt) * Vec3::Z).distance(page) < 1e-5, "{pos}");
            }
            let pos = Vec3::new(0.9, 0.3, -0.1);
            assert!((facing(pos, head, tilt) * Vec3::Z).distance((head - pos).normalize()) < 1e-5);
            // From one to the other without a jump.
            let mut was = facing(Vec3::new(0.0, 0.3, -0.1), head, tilt);
            for i in 1..=90 {
                let now = facing(Vec3::new(i as f32 * 0.01, 0.3, -0.1), head, tilt);
                assert!((now * Vec3::Z).distance(was * Vec3::Z) < 0.04, "{i}");
                was = now;
            }
        }
    }

    #[test]
    fn normal_points_at_the_head_without_roll() {
        let head = Vec3::new(0.2, 0.1, 0.4);
        for pos in [Vec3::new(-0.5, -0.3, -0.6), Vec3::new(0.7, 0.2, -0.3), Vec3::new(0.0, -0.8, 0.5)] {
            let r = facing(pos, head, Tilt::ToHead);
            assert!((r * Vec3::Z).distance((head - pos).normalize()) < 1e-5);
            assert!((r * Vec3::X).y.abs() < 1e-6, "no roll");
        }
    }

    #[test]
    fn lean_is_kept_while_turning() {
        let lean = 30f32.to_radians();
        let head = Vec3::new(0.0, 0.0, 0.4);
        let r = facing(Vec3::new(-0.6, -0.3, -0.4), head, Tilt::Lean(lean));
        let n = r * Vec3::Z;
        assert!((n.y - lean.sin()).abs() < 1e-5, "leans back 30 degrees");
        assert!((r * Vec3::X).y.abs() < 1e-6, "no roll");
        // Horizontally it looks at the head.
        let to_head = Vec3::new(0.6, 0.0, 0.8).normalize();
        assert!(Vec3::new(n.x, 0.0, n.z).normalize().distance(to_head) < 1e-5);
    }

    #[test]
    fn eases_towards_the_head_without_a_snap_and_keeps_the_point_on_the_laser() {
        let lean = Tilt::Lean(30f32.to_radians());
        let head = Vec3::new(0.0, 0.0, 0.3);
        let local = Vec3::new(0.3, 0.1, 0.0);
        let rot0 = Quat::from_rotation_x(-30f32.to_radians());
        let p0 = Vec3::new(0.0, -0.3, -0.5);
        let grabbed = p0 + rot0 * local;
        let hand0 = Vec3::new(0.1, -0.5, 0.2);
        let mut drag = Drag::begin(&poses(head, hand0, grabbed - hand0), Hand::Right, p0, rot0, local, lean, 0).unwrap();
        // First frame: nothing moves, not even the rotation.
        let (p, r) = drag.target(&poses(head, hand0, grabbed - hand0), 0).unwrap();
        assert!(p.distance(p0) < 1e-5 && r.angle_between(rot0) < 1e-5, "no snap at the grab");
        // Sweep the laser 40 degrees to the left and move the hand, at 90 Hz.
        let hand = hand0 + Vec3::new(0.05, 0.05, 0.0);
        let aim = Quat::from_rotation_y(40f32.to_radians()) * (grabbed - hand0);
        let ps = poses(head, hand, aim);
        let cursor = hand + aim.normalize() * grabbed.distance(hand0);
        let (_, want) = place(cursor, head, local, lean);
        let mut last = rot0.angle_between(want);
        assert!(last > 0.3);
        for i in 1..=90u64 {
            let (pos, rot) = drag.target(&ps, i * 11_111_111).unwrap();
            assert!((pos + rot * local).distance(cursor) < 1e-4, "grabbed point under the laser");
            let now = rot.angle_between(want);
            assert!(now <= last + 1e-3, "approaches monotonically");
            last = now;
            if i == 1 {
                assert!(now > 0.5 * rot0.angle_between(want), "eased, not a jump");
            }
        }
        // After one second (8 time constants) it faces the head with the lean kept.
        assert!(last < 0.01, "converged, {last}");
        let (pos, rot) = drag.target(&ps, 1_000_000_000).unwrap();
        let n = rot * Vec3::Z;
        assert!((n.y - 30f32.to_radians().sin()).abs() < 1e-2, "lean kept");
        let flat = |v: Vec3| Vec3::new(v.x, 0.0, v.z).normalize();
        assert!(flat(n).distance(flat(head - pos)) < 1e-2, "faces the head");
    }
}
