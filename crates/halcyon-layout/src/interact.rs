//! Window buttons, resize grip, scale sliders, window modes, distance stick and the mover swing.
//! All pure functions of their arguments.
//!
//! Window-plane coordinates: metres from the window centre, +x right, +y up.

use crate::ext::ExtLimits;
use crate::place::{clamp_distance, Anchor};
use crate::spec::*;
use glam::{Vec2, Vec3};
use serde::{Deserialize, Serialize};

// ------------------------------------------------------------------ resize grip

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Edges {
    pub left: bool,
    pub right: bool,
    pub top: bool,
    pub bottom: bool,
}

impl Edges {
    pub fn is_corner(&self) -> bool {
        (self.left || self.right) && (self.top || self.bottom)
    }
    pub fn horizontal(&self) -> bool {
        self.left || self.right
    }
    pub fn vertical(&self) -> bool {
        self.top || self.bottom
    }
}

/// Which edge or corner a laser at `local` (in the window plane, relative to the window centre) points at.
///
/// `showing` = the glow is already up for this window (sticky hover): the reach grows from 80 mm to 120 mm.
/// Inside the window there is no grip. Within 60 mm of a corner point both axes are grabbed.
pub fn resize_hit(local: Vec2, size: Vec2, showing: bool) -> Option<Edges> {
    let half = size * 0.5;
    let ox = local.x.abs() - half.x;
    let oy = local.y.abs() - half.y;
    if ox <= 0.0 && oy <= 0.0 {
        return None;
    }
    let reach = if showing { GLOW_KEEP_REACH } else { GLOW_PICKUP_REACH };
    let (px, py) = (ox.max(0.0), oy.max(0.0));
    if (px * px + py * py).sqrt() > reach {
        return None;
    }
    let corner = Vec2::new(half.x.copysign(local.x), half.y.copysign(local.y));
    let near_corner = local.distance(corner) <= RESIZE_CORNER_ZONE;
    let (use_x, use_y) = if near_corner {
        (true, true)
    } else if ox > 0.0 && oy > 0.0 {
        if ox >= oy { (true, false) } else { (false, true) }
    } else {
        (ox > 0.0, oy > 0.0)
    };
    Some(Edges {
        left: use_x && local.x < 0.0,
        right: use_x && local.x > 0.0,
        top: use_y && local.y > 0.0,
        bottom: use_y && local.y < 0.0,
    })
}

/// A press released within 0.3 s and 12 mm taps (the lock stays until the next press).
pub fn is_tap(held_secs: f32, moved_m: f32) -> bool {
    held_secs <= RESIZE_TAP_MAX_SECS && moved_m <= RESIZE_TAP_MAX_MOVE
}

/// A new shape with the window's own area. The window keeps its centre.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Reshape {
    /// New logical size to send with `ResizeWindow` on release (rounded, within the limits).
    pub size_px: Vec2,
    /// The same in metres.
    pub size_m: Vec2,
}

/// The shape whose corner lies where the line from the window's centre to `corner` (metres in the
/// window's plane, whichever corner it is) meets the shapes of the same area. How large a window is
/// drawn is for the size slider.
pub fn reshape(start_px: Vec2, mpp: f32, corner: Vec2, limits: ExtLimits) -> Reshape {
    let area = start_px.x * start_px.y;
    let min = Vec2::new(limits.min[0].max(RESIZE_MIN_LOGICAL.0), limits.min[1].max(RESIZE_MIN_LOGICAL.1));
    let max = Vec2::from_array(limits.max).max(min);
    // Widths that also leave the height within its limits. The present shape is always one.
    let narrowest = min.x.max(area / max.y).min(start_px.x);
    let widest = max.x.min(area / min.y).max(start_px.x);
    let aspect = corner.x.abs().max(1e-4) / corner.y.abs().max(1e-4);
    let start_aspect = start_px.x / start_px.y;
    // Not moved, or only by the inaccuracy of the sums: exactly as it was.
    let width = if (aspect / start_aspect - 1.0).abs() < 1e-4 { start_px.x } else { (area * aspect).sqrt().clamp(narrowest, widest).round() };
    let size_px = if width == start_px.x { start_px } else { Vec2::new(width, (area / width).round()) };
    Reshape { size_px, size_m: size_px * mpp }
}

/// Square-cornered outline 18 mm outside the window. Returns (half size, radius).
pub fn glow_outline(size: Vec2) -> (Vec2, f32) {
    (size * 0.5 + Vec2::splat(GLOW_OUTLINE_OFFSET), GLOW_CORNER_RADIUS)
}

// ------------------------------------------------------------------ window buttons

/// The middle of the link button of a browser window: beside the left edge, a little higher than the resize grip on
/// the other side.
pub fn link_button(size: Vec2) -> Vec2 {
    Vec2::new(-size.x * 0.5 - LINK_BUTTON_OUT, -size.y * 0.5 + LINK_BUTTON_UP)
}

// ------------------------------------------------------------------ sliders

/// Snap a window-scale value to the 0.05 step inside 0.5 to 1.6.
pub fn quantize_window_scale(v: f32) -> f32 {
    let q = (v / WINDOW_SCALE_STEP).round() * WINDOW_SCALE_STEP;
    // strip float noise: values are multiples of 0.05
    ((q * 100.0).round() / 100.0).clamp(WINDOW_SCALE_MIN, WINDOW_SCALE_MAX)
}

/// Slider value for a pointer at `u` metres from the track centre of a track `width` wide.
pub fn slider_value(u: f32, width: f32, min: f32, max: f32) -> f32 {
    let f = (u / width + 0.5).clamp(0.0, 1.0);
    min + f * (max - min)
}

/// Dock scale slider (11.4 cm, 0.5 to 1.6), snapped like the window slider.
pub fn dock_slider_value(u: f32) -> f32 {
    quantize_window_scale(slider_value(u, DOCK_SLIDER_WIDTH, DOCK_SCALE_MIN, DOCK_SCALE_MAX))
}

/// A haptic pulse fires when a drag passes 1.0 in either direction.
pub fn crossed_unity(prev: f32, new: f32) -> bool {
    (prev < 1.0 && new >= 1.0) || (prev > 1.0 && new <= 1.0)
}

// ------------------------------------------------------------------ distance stick

/// Dead-zone-rescaled stick value in -1..1 (0 inside the 0.2 dead zone).
pub fn stick_deflection(v: f32) -> f32 {
    let a = v.abs();
    if a <= DISTANCE_DEAD_ZONE {
        0.0
    } else {
        v.signum() * ((a - DISTANCE_DEAD_ZONE) / (1.0 - DISTANCE_DEAD_ZONE)).min(1.0)
    }
}

/// If both lasers are on the bar the stronger deflection wins.
pub fn stronger_stick(a: f32, b: f32) -> f32 {
    if a.abs() >= b.abs() { a } else { b }
}

/// Push forward (stick y > 0) to move the dashboard away. Frame step capped at 50 ms. Range 0.60 to 1.90 m.
pub fn dashboard_distance_step(distance: f32, stick_y: f32, dt: f32) -> f32 {
    let dt = dt.clamp(0.0, DISTANCE_MAX_DT);
    clamp_distance(distance + stick_deflection(stick_y) * DISTANCE_SPEED * dt)
}

/// Detached window: 0.35 to 4.0 m from the head, up to 0.9 m/s.
pub fn detached_distance_step(distance: f32, stick_y: f32, dt: f32) -> f32 {
    let dt = dt.clamp(0.0, DISTANCE_MAX_DT);
    (distance + stick_deflection(stick_y) * DETACHED_SPEED * dt).clamp(DETACHED_DISTANCE_MIN, DETACHED_DISTANCE_MAX)
}

// ------------------------------------------------------------------ mover swing

/// Unit direction for yaw/pitch as used by `Anchor` (yaw 0, pitch 0 = -z).
pub fn dir_from_angles(yaw: f32, pitch: f32) -> Vec3 {
    Vec3::new(-yaw.sin() * pitch.cos(), pitch.sin(), -yaw.cos() * pitch.cos())
}

pub fn angles_of(dir: Vec3) -> (f32, f32) {
    (( -dir.x).atan2(-dir.z), dir.y.clamp(-1.0, 1.0).asin())
}

fn wrap(a: f32) -> f32 {
    let tau = core::f32::consts::TAU;
    let mut x = (a + core::f32::consts::PI) % tau;
    if x < 0.0 {
        x += tau;
    }
    x - core::f32::consts::PI
}

/// Where a ray crosses the sphere of `radius` round `centre` (the far crossing when the origin is inside).
pub fn ray_sphere(origin: Vec3, dir: Vec3, centre: Vec3, radius: f32) -> Option<Vec3> {
    let oc = origin - centre;
    let b = oc.dot(dir);
    let c = oc.length_squared() - radius * radius;
    let disc = b * b - c;
    if disc < 0.0 {
        return None;
    }
    let s = disc.sqrt();
    let (t1, t2) = (-b - s, -b + s);
    let t = if t1 >= 0.0 { t1 } else if t2 >= 0.0 { t2 } else { return None };
    Some(origin + dir * t)
}

/// Hold-the-trigger-on-the-mover drag. The dashboard keeps its distance and keeps facing the head; the grab
/// offset is kept so it doesn't jump when you press.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct SphereDrag {
    pub head: Vec3,
    pub radius: f32,
    pub max_pitch: f32,
    offset_yaw: f32,
    offset_pitch: f32,
}

impl SphereDrag {
    /// `current` = current (yaw, pitch) of the dashboard (or detached window).
    pub fn begin(head: Vec3, radius: f32, max_pitch: f32, current: (f32, f32), ray_origin: Vec3, ray_dir: Vec3) -> Option<Self> {
        let hit = ray_sphere(ray_origin, ray_dir, head, radius)?;
        let (y, p) = angles_of((hit - head).normalize_or_zero());
        Some(Self { head, radius, max_pitch, offset_yaw: wrap(current.0 - y), offset_pitch: current.1 - p })
    }
    /// New (yaw, pitch); `None` while the ray misses the sphere (hold the last value).
    pub fn update(&self, ray_origin: Vec3, ray_dir: Vec3) -> Option<(f32, f32)> {
        let hit = ray_sphere(ray_origin, ray_dir, self.head, self.radius)?;
        let (y, p) = angles_of((hit - self.head).normalize_or_zero());
        Some((wrap(y + self.offset_yaw), (p + self.offset_pitch).clamp(-self.max_pitch, self.max_pitch)))
    }
}

impl Anchor {
    /// Start a mover drag (sphere radius = the anchor distance, elevation limited to +-65 degrees).
    pub fn begin_swing(&self, ray_origin: Vec3, ray_dir: Vec3) -> Option<SphereDrag> {
        SphereDrag::begin(self.head, self.distance, MOVER_MAX_ELEVATION, (self.yaw, self.pitch), ray_origin, ray_dir)
    }
    pub fn swing(&mut self, drag: &SphereDrag, ray_origin: Vec3, ray_dir: Vec3) {
        if let Some((y, p)) = drag.update(ray_origin, ray_dir) {
            self.yaw = y;
            self.pitch = p;
        }
    }
    /// Reopening puts the dashboard straight ahead again.
    pub fn recentre(&mut self, head_yaw: f32) {
        self.yaw = head_yaw;
        self.pitch = 0.0;
    }
}
