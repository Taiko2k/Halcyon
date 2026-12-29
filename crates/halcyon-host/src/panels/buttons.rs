//! The button of browser windows for a link to their page: beside the lower left corner, always
//! shown. It takes a trigger press before anything behind it does. Its place comes from
//! `halcyon_layout::interact`; this file adds the surface placement, the fade and the press routing.
//! The signs that minimize and close a window are among the [`super::window_controls`].

use std::collections::HashMap;

use halcyon_layout::border::{fade_step, srgb_to_linear, BORDER_COLOR_INSERTION};
use halcyon_layout::interact::link_button;
use halcyon_layout::spec::{BUTTON_HIT_RADIUS, BUTTON_RADIUS};
use halcyon_proto::windows::WindowInstance;
use glam::{Mat4, Vec2, Vec3};

use super::placement::WinPanel;
use crate::gfx::scene::ButtonDraw;
use crate::input::actions::InputEvent;
use crate::xr::surface;

/// Quad half size: the disc plus room for its pointed-at halo (must match the halo in scene.frag).
const QUAD_HALF: f32 = BUTTON_RADIUS + 0.010;

/// A window panel that carries buttons and controls: dashboard tiles and detached windows (not docked copies, not popups).
pub fn eligible(p: &WinPanel) -> bool {
    p.popup_of.is_none() && matches!(p.instance, WindowInstance::Tile | WindowInstance::Detached)
}

/// World position and tangent rotation of a button centre `c` (window-plane metres) on the panel's surface.
pub fn pose(p: &WinPanel, c: Vec2) -> (Vec3, glam::Quat) {
    (p.pos + p.rot * surface::point(c.x, c.y, p.curve_radius), surface::tangent(p.rot, c.x, p.curve_radius))
}

fn link_centre(p: &WinPanel) -> Vec2 {
    link_button(Vec2::new(p.size.0, p.size.1))
}

/// The button a laser points at.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ButtonHit {
    /// Index into the panel slice the hit was made on.
    pub index: usize,
    /// Distance along the ray to the window's surface at the laser (buttons sit in that surface).
    pub t: f32,
    /// Laser position in the window's plane (metres from its centre).
    pub local: Vec2,
}

/// Laser position on `p`'s surface: (distance, plane position).
fn laser_on(p: &WinPanel, origin: Vec3, dir: Vec3) -> Option<(f32, Vec2)> {
    let inv = p.rot.inverse();
    let (t, x, y) = surface::ray_hit(inv * (origin - p.pos), inv * dir, p.curve_radius)?;
    Some((t, Vec2::new(x, y)))
}

/// The nearest button under the laser among the windows `pickable` allows.
pub fn pick(panels: &[WinPanel], pickable: impl Fn(&str) -> bool, origin: Vec3, dir: Vec3) -> Option<ButtonHit> {
    panels
        .iter()
        .enumerate()
        .filter(|(_, p)| eligible(p) && p.interactive && pickable(&p.key))
        .filter_map(|(index, p)| {
            let (t, local) = laser_on(p, origin, dir)?;
            let off = link_centre(p).distance(local);
            (off <= BUTTON_HIT_RADIUS).then_some((off, ButtonHit { index, t, local }))
        })
        .min_by(|a, b| a.0.total_cmp(&b.0))
        .map(|a| a.1)
}

/// What the app does with an input event after the buttons saw it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Routed {
    /// Not ours: continue with the other handlers.
    Pass,
    /// Ours, nothing to send (the release of a button press).
    Swallow,
    /// Ours: make a link of the page in the window of this panel.
    Link { hand: usize, index: usize },
}

/// The link button of a browser window.
#[derive(Default)]
struct LinkSlot {
    level: f32,
    hover: [bool; 2],
    hover_next: [bool; 2],
}

/// How bright it is while no laser is on it.
const LINK_IDLE: f32 = 0.7;

#[derive(Default)]
pub struct Buttons {
    /// By the key of the panel, for all browser windows.
    links: HashMap<String, LinkSlot>,
    /// Trigger releases to swallow after a press on a button.
    swallow: [bool; 2],
}

impl Buttons {
    /// These panels show browser windows.
    pub fn browsers(&mut self, keys: Vec<&str>) {
        self.links.retain(|k, _| keys.contains(&k.as_str()));
        for k in keys {
            if !self.links.contains_key(k) {
                self.links.insert(k.to_owned(), LinkSlot::default());
            }
        }
    }

    /// `hand`'s laser is on the button of this window.
    pub fn hover(&mut self, key: &str, hand: usize) {
        if let Some(s) = self.links.get_mut(key) {
            s.hover_next[hand] = true;
        }
    }

    /// Whether the button can be pointed at: there, and not hidden by a drag.
    pub fn pickable(&self, key: &str, hidden: bool) -> bool {
        !hidden && self.links.contains_key(key)
    }

    /// Advance the fades (in 0.1 s, out 0.22 s). `hidden`: a resize or grip drag is on.
    pub fn update(&mut self, dt: f32, hidden: bool) {
        for s in self.links.values_mut() {
            s.level = fade_step(s.level, !hidden, dt);
            s.hover = std::mem::take(&mut s.hover_next).map(|on| on && !hidden);
        }
    }

    /// Route one input event. `hit` is the button `hand`'s laser is on (if any). A trigger press on a button is ours (no click for the window, no
    /// resize); so is its release.
    pub fn route(&mut self, ev: &InputEvent, hit: Option<&ButtonHit>) -> Routed {
        let InputEvent::Select { hand, pressed } = *ev else { return Routed::Pass };
        if !pressed {
            return if std::mem::take(&mut self.swallow[hand]) { Routed::Swallow } else { Routed::Pass };
        }
        let Some(h) = hit else { return Routed::Pass };
        self.swallow[hand] = true;
        Routed::Link { hand, index: h.index }
    }

    /// Drop the swallow flags (dashboard hidden, focus lost).
    pub fn cancel(&mut self) {
        self.swallow = [false; 2];
    }

    /// Buttons whose fade makes them visible this frame: the middle, the opacity, and whether a laser is on it.
    pub fn visible<'a>(&'a self, panels: &'a [WinPanel]) -> impl Iterator<Item = (&'a WinPanel, Vec2, f32, bool)> {
        panels.iter().filter(|p| eligible(p) && p.interactive).filter_map(|p| {
            let s = self.links.get(&p.key).filter(|s| s.level > 0.0)?;
            let hover = s.hover.contains(&true);
            Some((p, link_centre(p), s.level * if hover { 1.0 } else { LINK_IDLE }, hover))
        })
    }

    /// Lasers-layer draws for runtimes that support projection layers.
    pub fn draw(&self, panels: &[WinPanel], out: &mut Vec<ButtonDraw>) {
        // The hover glow is the window border's blue (the shader field is still called `amber`).
        let amber = BORDER_COLOR_INSERTION.map(srgb_to_linear);
        for (p, centre, alpha, hover) in self.visible(panels) {
            let (pos, rot) = pose(p, centre);
            out.push(ButtonDraw {
                model: Mat4::from_scale_rotation_translation(Vec3::splat(QUAD_HALF), rot, pos),
                half: QUAD_HALF,
                hover: if hover { 1.0 } else { 0.0 },
                alpha,
                amber,
            });
        }
    }

}

#[cfg(test)]
mod tests {
    use super::*;
    use glam::Quat;

    fn panel(key: &str, instance: WindowInstance, pos: Vec3, curve: f32) -> WinPanel {
        WinPanel {
            key: key.into(),
            window: "win:7".into(),
            popup_of: None,
            instance,
            pos,
            rot: Quat::IDENTITY,
            size: (0.8, 0.5),
            source: [0.0, 0.0, 800.0, 500.0],
            radius_m: 0.0,
            curve_radius: curve,
            interactive: true,
        }
    }

    fn flat() -> WinPanel {
        panel("a", WindowInstance::Tile, Vec3::new(0.0, 1.5, -1.0), 0.0)
    }

    /// A ray from the origin at the point `world`.
    fn ray_at(world: Vec3) -> (Vec3, Vec3) {
        (Vec3::ZERO, world.normalize())
    }

    #[test]
    fn it_follows_a_curved_window() {
        let r = 2.0;
        let p = panel("a", WindowInstance::Tile, Vec3::new(0.0, 1.5, -1.0), r);
        let centre = link_centre(&p);
        let (c, rot) = pose(&p, centre);
        assert!((c.x - r * (centre.x / r).sin()).abs() < 1e-5);
        assert!(c.z > p.pos.z, "bends towards the viewer at the sides: {}", c.z);
        assert!((rot * Vec3::Z - Quat::from_rotation_y(-centre.x / r) * Vec3::Z).length() < 1e-5);
        let (o, d) = ray_at(c);
        assert!(pick(&[p], |_| true, o, d).expect("hit").local.distance(centre) < 1e-3);
    }

    #[test]
    fn only_tiles_and_floating_windows_have_it() {
        let p = flat();
        let (o, d) = ray_at(pose(&p, link_centre(&p)).0);
        let hit = |p: WinPanel| pick(&[p], |_| true, o, d).is_some();
        assert!(hit(p.clone()) && hit(WinPanel { instance: WindowInstance::Detached, ..p.clone() }));
        assert!(!hit(WinPanel { popup_of: Some("win:1".into()), ..p.clone() }));
        assert!(!hit(WinPanel { instance: WindowInstance::DockedLeft, ..p.clone() }));
        let (o, d) = ray_at(pose(&p, link_centre(&p) + Vec2::new(0.0, 0.04)).0);
        assert!(pick(&[p], |_| true, o, d).is_none());
    }

    #[test]
    fn a_browser_window_has_a_link_button_at_its_lower_left() {
        let mut other = flat();
        (other.key, other.pos) = ("b".into(), Vec3::new(1.2, 1.5, -1.0));
        let panels = [flat(), other];
        let mut b = Buttons::default();
        b.browsers(vec!["a"]);
        b.update(0.3, false);
        let c = link_button(Vec2::new(0.8, 0.5));
        // Outside the left edge, and a little above the height of the resize grip.
        assert!(c.x + BUTTON_RADIUS < -0.4 && c.y - BUTTON_RADIUS > -0.25 && c.y < -0.15, "{c}");
        let at = |b: &Buttons, i: usize, hidden| {
            let (o, d) = ray_at(pose(&panels[i], c).0);
            pick(&panels, |k| b.pickable(k, hidden), o, d)
        };
        let hit = at(&b, 0, false).unwrap();
        assert_eq!(hit.index, 0);
        assert!(at(&b, 0, true).is_none() && at(&b, 1, false).is_none(), "not in a drag, and on no other window");
        // It is there with no laser close by, and brighter under one.
        let drawn = |b: &Buttons| {
            let mut out = Vec::new();
            b.draw(&panels, &mut out);
            out.iter().map(|d| (d.hover, d.alpha)).collect::<Vec<_>>()
        };
        assert_eq!(drawn(&b), [(0.0, LINK_IDLE)]);
        b.hover("a", 1);
        b.update(0.01, false);
        assert_eq!(drawn(&b), [(1.0, 1.0)]);
        // A press on it is no click in the window, and neither is its release.
        let select = |pressed| InputEvent::Select { hand: 1, pressed };
        assert_eq!(b.route(&select(true), Some(&hit)), Routed::Link { hand: 1, index: 0 });
        assert_eq!(b.route(&select(false), None), Routed::Swallow);
        b.browsers(vec![]);
        assert!(drawn(&b).is_empty());
    }
}
