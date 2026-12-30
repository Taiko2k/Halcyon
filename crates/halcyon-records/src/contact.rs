//! Where two boxes touch, or are about to: the axis that separates them best, and up to four points
//! along it. A point that is still apart counts too, as far as `margin`, so that something fast is
//! stopped at a thin box and never found behind it.

use glam::{Mat3A, Vec3A};

/// Half the size of every box, m. A little thicker than it is drawn: what lies on something doesn't
/// flicker through it.
pub const BOX: [f32; 3] = [super::HALF, super::HALF, super::HALF_THICK + 0.0005];

/// An edge axis has to be better than a face by this, m: faces give steadier piles.
const EDGE_WORSE: f32 = 0.0006;
/// The first box stays the one with the face, unless the other is better by this, m.
const OTHER_WORSE: f32 = 0.0002;

#[derive(Clone, Copy, Debug, Default)]
pub struct Point {
    /// Halfway between the surfaces.
    pub at: Vec3A,
    /// Below 0 they overlap, m.
    pub apart: f32,
}

#[derive(Clone, Copy, Debug)]
pub struct Touch {
    /// From the first box to the second.
    pub normal: Vec3A,
    pub points: [Point; 4],
    pub count: usize,
}

/// A box: its middle and its axes.
#[derive(Clone, Copy)]
pub struct Place {
    pub pos: Vec3A,
    pub axes: Mat3A,
}

fn reach(axes: &Mat3A, n: Vec3A) -> f32 {
    let along = axes.transpose() * n;
    along.abs().dot(Vec3A::from(BOX))
}

/// With the flat ground at the height `floor`. The first "box" is the ground.
pub fn ground(b: &Place, floor: f32, margin: f32) -> Option<Touch> {
    let low = b.pos.y - reach(&b.axes, Vec3A::Y) - floor;
    if low > margin {
        return None;
    }
    let (corners, _) = facing(b, -Vec3A::Y);
    let mut t = Touch { normal: Vec3A::Y, points: Default::default(), count: 0 };
    for c in corners {
        let apart = c.y - floor;
        if apart <= margin {
            t.points[t.count] = Point { at: c - Vec3A::Y * (apart * 0.5), apart };
            t.count += 1;
        }
    }
    (t.count > 0).then_some(t)
}

/// The corners of the face that looks most along `n`, in order around it, and its axis.
fn facing(b: &Place, n: Vec3A) -> ([Vec3A; 4], usize) {
    let along = b.axes.transpose() * n;
    let a = along.abs();
    let k = if a.x >= a.y && a.x >= a.z { 0 } else if a.y >= a.z { 1 } else { 2 };
    let (u, v) = ((k + 1) % 3, (k + 2) % 3);
    let mid = b.pos + b.axes.col(k) * (BOX[k] * along[k].signum());
    let (u, v) = (b.axes.col(u) * BOX[u], b.axes.col(v) * BOX[v]);
    ([mid + u + v, mid - u + v, mid - u - v, mid + u - v], k)
}

/// `was`: the normal of the step before. Under a hard blow the middles of two thin boxes may pass each
/// other; they are still pushed back the way they came.
pub fn boxes(a: &Place, b: &Place, margin: f32, was: Option<Vec3A>) -> Option<Touch> {
    let between = b.pos - a.pos;
    let mut face = (f32::NEG_INFINITY, Vec3A::ZERO, true);
    for (first, p) in [(true, a), (false, b)] {
        let other = if first { b } else { a };
        for k in 0..3 {
            let n = p.axes.col(k);
            let d = between.dot(n);
            let n = match was.map(|w| w.dot(n)) {
                Some(w) if w.abs() > 0.9 => n * w.signum(),
                _ => if d < 0.0 { -n } else { n },
            };
            let apart = between.dot(n) - BOX[k] - reach(&other.axes, n);
            if apart > margin {
                return None;
            }
            let better = if first { 0.0 } else { OTHER_WORSE };
            if apart > face.0 + better {
                face = (apart, n, first);
            }
        }
    }
    let mut edge = (f32::NEG_INFINITY, Vec3A::ZERO, 0, 0);
    for i in 0..3 {
        for j in 0..3 {
            let n = a.axes.col(i).cross(b.axes.col(j));
            let len = n.length();
            if len < 0.02 {
                continue;
            }
            let n = n / len;
            let d = between.dot(n);
            let apart = d.abs() - reach(&a.axes, n) - reach(&b.axes, n);
            if apart > margin {
                return None;
            }
            if apart > edge.0 {
                edge = (apart, if d < 0.0 { -n } else { n }, i, j);
            }
        }
    }
    if edge.0 > face.0 + EDGE_WORSE {
        let (apart, n, i, j) = edge;
        // The middle of the edge that sticks out most that way.
        let mid = |p: &Place, k: usize, n: Vec3A| (0..3).filter(|o| *o != k).fold(p.pos, |at, o| at + p.axes.col(o) * (BOX[o] * p.axes.col(o).dot(n).signum()));
        let (p, q) = (mid(a, i, n), mid(b, j, -n));
        let (u, v, w) = (a.axes.col(i), b.axes.col(j), q - p);
        let c = u.dot(v);
        let den = (1.0 - c * c).max(1e-6);
        let s = ((w.dot(u) - c * w.dot(v)) / den).clamp(-BOX[i], BOX[i]);
        let t = ((c * w.dot(u) - w.dot(v)) / den).clamp(-BOX[j], BOX[j]);
        let at = (p + u * s + q + v * t) * 0.5;
        let mut points = [Point::default(); 4];
        points[0] = Point { at, apart };
        return Some(Touch { normal: n, points, count: 1 });
    }

    let (_, n, first) = face;
    // `out` leaves the box that has the face.
    let (host, guest, out) = if first { (a, b, n) } else { (b, a, -n) };
    let (corners, _) = facing(guest, -out);
    let (top, k) = facing(host, out);
    let level = top[0].dot(out);
    let (mut poly, mut count) = ([Vec3A::ZERO; 8], 4);
    poly[..4].copy_from_slice(&corners);
    for side in [(k + 1) % 3, (k + 2) % 3] {
        for sign in [1.0, -1.0] {
            let axis = host.axes.col(side) * sign;
            let limit = host.pos.dot(axis) + BOX[side];
            (poly, count) = cut(&poly[..count], axis, limit);
        }
    }
    let mut found = [Point::default(); 8];
    let mut m = 0;
    for p in &poly[..count] {
        let apart = p.dot(out) - level;
        if apart <= margin {
            found[m] = Point { at: *p - out * (apart * 0.5), apart };
            m += 1;
        }
    }
    if m == 0 {
        return None;
    }
    let (points, count) = fewer(&found[..m], out);
    Some(Touch { normal: n, points, count })
}

/// What of the polygon is on this side of a plane.
fn cut(poly: &[Vec3A], axis: Vec3A, limit: f32) -> ([Vec3A; 8], usize) {
    let (mut out, mut n) = ([Vec3A::ZERO; 8], 0);
    let mut add = |p| {
        if n < 8 {
            out[n] = p;
            n += 1;
        }
    };
    for (i, p) in poly.iter().enumerate() {
        let q = poly[(i + 1) % poly.len()];
        let (dp, dq) = (p.dot(axis) - limit, q.dot(axis) - limit);
        if dp <= 0.0 {
            add(*p);
        }
        if (dp < 0.0 && dq > 0.0) || (dp > 0.0 && dq < 0.0) {
            add(*p + (q - *p) * (dp / (dp - dq)));
        }
    }
    (out, n)
}

/// At most four: the deepest, the one farthest from it, and those farthest to either side of these.
fn fewer(all: &[Point], n: Vec3A) -> ([Point; 4], usize) {
    let mut out = [Point::default(); 4];
    if all.len() <= 4 {
        out[..all.len()].copy_from_slice(all);
        return (out, all.len());
    }
    let best = |score: &dyn Fn(&Point) -> f32| (0..all.len()).max_by(|i, j| score(&all[*i]).total_cmp(&score(&all[*j]))).unwrap();
    let a = all[best(&|p| -p.apart)];
    let b = all[best(&|p| p.at.distance_squared(a.at))];
    let side = (b.at - a.at).cross(n);
    let c = all[best(&|p| (p.at - a.at).dot(side))];
    let d = all[best(&|p| -(p.at - a.at).dot(side))];
    out = [a, b, c, d];
    (out, 4)
}

#[cfg(test)]
mod tests {
    use super::*;
    use glam::Quat;

    fn at(pos: Vec3A, rot: Quat) -> Place {
        Place { pos, axes: Mat3A::from_quat(rot) }
    }

    #[test]
    fn two_that_lie_on_each_other_touch_at_four_points() {
        let flat = Quat::from_rotation_x(-std::f32::consts::FRAC_PI_2);
        let a = at(Vec3A::ZERO, flat);
        let b = at(Vec3A::new(0.05, 2.0 * BOX[2] - 0.0002, 0.03), Quat::from_rotation_y(0.4) * flat);
        let t = boxes(&a, &b, 0.01, None).unwrap();
        assert_eq!(t.count, 4);
        assert!(t.normal.dot(Vec3A::Y) > 0.999, "{}", t.normal);
        assert!(t.points.iter().all(|p| (p.apart + 0.0002).abs() < 1e-4), "{:?}", t.points);
        assert!(boxes(&a, &at(Vec3A::new(0.0, 0.1, 0.0), flat), 0.01, None).is_none());
        // The other way round it points the other way.
        assert!(boxes(&b, &a, 0.01, None).unwrap().normal.y < -0.999);
    }

    #[test]
    fn crossed_edges_touch_at_one_point() {
        // Two standing on a corner line, their upper and lower edges crossing.
        let a = at(Vec3A::ZERO, Quat::from_rotation_x(0.6));
        let b = at(Vec3A::new(0.0, 2.0 * BOX[1] * 0.6f32.cos() + 0.003, 0.0), Quat::from_rotation_y(std::f32::consts::FRAC_PI_2) * Quat::from_rotation_x(0.6));
        let t = boxes(&a, &b, 0.02, None).unwrap();
        assert!(t.count >= 1 && t.normal.y > 0.7, "{t:?}");
    }

    #[test]
    fn a_standing_one_touches_the_ground_with_its_edge() {
        let t = ground(&at(Vec3A::new(0.0, BOX[1], 0.0), Quat::IDENTITY), 0.0, 0.01).unwrap();
        assert_eq!(t.count, 4);
        assert!(t.points.iter().all(|p| p.at.y.abs() < 1e-5));
        assert!(ground(&at(Vec3A::Y, Quat::IDENTITY), 0.0, 0.01).is_none());
    }
}
