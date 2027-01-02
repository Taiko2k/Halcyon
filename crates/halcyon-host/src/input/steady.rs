//! Steadies the laser while the trigger is pulled: the further it is down, the less the laser
//! follows the hand, and just before the click it stands still. The click then lands where the
//! laser was, although the pull moves the controller.
//!
//! What the laser misses this way stays as an offset from the real aim, so nothing jumps when
//! the trigger goes up or a drag begins. Later movement wears the offset away.

use glam::{Quat, Vec3};

use super::actions::{TRIGGER_PRESS, trigger_step};

/// A finger that only rests on the trigger changes nothing.
const REST: f32 = 0.05;
/// The laser is never further from the real aim than this, rad and m: whoever moves far with a
/// half pulled trigger takes it along.
const MOST: (f32, f32) = (0.052, 0.015);
/// After the click it stands still until the hand has moved this far: then it is a drag.
const DRAG: (f32, f32) = (0.0175, 0.01);
/// This part of the hand's movement goes into taking the offset back.
const RETURN: f32 = 0.3;

type Pose = (Vec3, Quat);

#[derive(Clone, Copy, Debug, Default)]
pub struct Steady {
    /// The real aim in the frame before, and what the laser was given.
    last: Option<(Pose, Pose)>,
    pressed: bool,
    /// The real aim at the click.
    clicked: Option<Pose>,
    /// It follows in full until the trigger is at rest again.
    loose: bool,
}

impl Steady {
    /// Once per frame. `trigger`: 0..1. `holds`: the hand has something in it, which moves with it.
    pub fn step(&mut self, aim: Option<Pose>, trigger: f32, holds: bool) -> Option<Pose> {
        let Some(real) = aim else {
            *self = Self::default();
            return None;
        };
        match trigger_step(&mut self.pressed, trigger) {
            Some(true) => self.clicked = Some(real),
            Some(false) => self.clicked = None,
            None => {}
        }
        let dragged = self.clicked.is_some_and(|c| real.1.angle_between(c.1) > DRAG.0 || real.0.distance(c.0) > DRAG.1);
        self.loose = holds || dragged || self.loose && trigger > REST;
        let (before, shown) = self.last.unwrap_or((real, real));
        let gain = if self.loose {
            1.0
        } else if self.pressed {
            0.0
        } else {
            1.0 - ((trigger - REST) / (TRIGGER_PRESS - REST)).clamp(0.0, 1.0)
        };
        let moved = (real.0 - before.0, shortest(real.1 * before.1.inverse()));
        // How far the laser is from the real aim now.
        let mut off = (shown.0 + moved.0 * gain - real.0, shortest(Quat::IDENTITY.slerp(moved.1, gain) * shown.1 * real.1.inverse()));
        let mut most = MOST;
        if gain == 1.0 {
            most.0 = most.0.min(angle(off.1) - angle(moved.1) * RETURN).max(0.0);
            most.1 = most.1.min(off.0.length() - moved.0.length() * RETURN).max(0.0);
        }
        off.0 = off.0.clamp_length_max(most.1);
        let turn = angle(off.1);
        if turn > most.0 {
            off.1 = Quat::IDENTITY.slerp(off.1, most.0 / turn);
        }
        let shown = (real.0 + off.0, (off.1 * real.1).normalize());
        self.last = Some((real, shown));
        Some(shown)
    }
}

fn shortest(q: Quat) -> Quat {
    if q.w < 0.0 { -q } else { q }
}

/// Of a small turn too, where `acos` is too coarse.
fn angle(q: Quat) -> f32 {
    2.0 * q.xyz().length().atan2(q.w.abs())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn aim(deg: f32) -> Option<Pose> {
        Some((Vec3::new(0.0, 1.0, 0.0), Quat::from_rotation_x(deg.to_radians())))
    }

    fn deg(p: Option<Pose>) -> f32 {
        let way = p.unwrap().1 * Vec3::NEG_Z;
        way.y.atan2(-way.z).to_degrees()
    }

    #[test]
    fn without_the_trigger_it_is_the_real_aim() {
        let mut s = Steady::default();
        for i in 0..50 {
            let at = i as f32 * 0.7;
            assert!((deg(s.step(aim(at), 0.04, false)) - at).abs() < 1e-3);
        }
    }

    #[test]
    fn it_follows_less_the_further_the_trigger_is() {
        for (trigger, part) in [(0.05, 1.0), (0.475, 0.5), (0.9, 0.0)] {
            let mut s = Steady::default();
            s.step(aim(0.0), trigger, false);
            let got = deg(s.step(aim(0.5), trigger, false));
            assert!((got - 0.5 * part).abs() < 0.002, "{trigger}: {got}");
        }
    }

    #[test]
    fn a_pull_that_jerks_clicks_near_where_it_was_aimed() {
        let mut s = Steady::default();
        s.step(aim(0.0), 0.0, false);
        // The pull turns the controller down by one degree and a bit more at the click.
        for i in 1..=10 {
            let t = i as f32 / 10.0;
            s.step(aim(-t), t, false);
        }
        let click = deg(s.step(aim(-1.3), 1.0, false));
        assert!(click > -0.6, "{click}");
        // Up again, held still: it doesn't creep back.
        s.step(aim(-1.3), 0.0, false);
        let up = deg(s.step(aim(-1.3), 0.0, false));
        assert!((up - click).abs() < 0.01, "{up}");
        // Moving on, it is the real aim soon, without a jump.
        let mut was = up;
        for i in 1..=60 {
            let now = deg(s.step(aim(-1.3 + i as f32 * 0.1), 0.0, false));
            assert!((now - was).abs() < 0.15, "{was} to {now}");
            was = now;
        }
        assert!((was - 4.7).abs() < 0.01, "{was}");
    }

    #[test]
    fn a_drag_gets_going_without_a_jump() {
        let mut s = Steady::default();
        s.step(aim(0.0), 0.0, false);
        s.step(aim(0.0), 1.0, false);
        assert!(deg(s.step(aim(0.8), 1.0, false)).abs() < 0.01, "not yet");
        let mut was = 0.0;
        for i in 1..=100 {
            let now = deg(s.step(aim(0.8 + i as f32 * 0.1), 1.0, false));
            assert!((now - was).abs() < 0.3, "{was} to {now}");
            was = now;
        }
        assert!((was - 10.8).abs() < 0.01, "it follows in full: {was}");
    }

    #[test]
    fn it_is_never_far_off_and_what_is_held_moves_in_full() {
        let mut s = Steady::default();
        s.step(aim(0.0), 0.8, false);
        for i in 1..=40 {
            let at = i as f32;
            assert!((deg(s.step(aim(at), 0.8, false)) - at).abs() < 3.1);
        }
        let mut s = Steady::default();
        s.step(aim(0.0), 1.0, true);
        assert!((deg(s.step(aim(0.5), 1.0, true)) - 0.5).abs() < 0.01);
        assert!(s.step(None, 1.0, false).is_none());
        assert!((deg(s.step(aim(20.0), 0.0, false)) - 20.0).abs() < 0.01, "it starts anew");
    }
}
