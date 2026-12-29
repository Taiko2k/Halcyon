//! Fading outlines: of slots for placeholders and drop targets, and of the shape a window is to get.

use std::collections::HashMap;

use halcyon_layout::border::{fade_step, outline_half, srgb_to_linear};
pub use halcyon_layout::border::BorderStyle;
use glam::{Mat4, Vec2, Vec3, Vec4};

use super::placement::WinPanel;
use super::resize::Shown;
use crate::gfx::scene::BorderDraw;
use crate::xr::surface;

/// Quad margin past the outline; must match `BORDER_MARGIN` in shaders/common.glsl.
const MARGIN: f32 = 0.03;
/// Outlines stand this far (m) in front of their slot's plane, so the panels hanging off the
/// window's edges (controls, dock), which sit just in front of it, don't cut a piece out of them.
const BORDER_LIFT: f32 = 0.008;
/// A new shape is a faint grey line: sRGB and opacity.
const SHAPE: ([u8; 3], f32) = ([0xB4, 0xB2, 0xBA], 0.5);
pub const DEBUG_ENV: &str = "HALCYON_DEBUG_BORDERS";

#[derive(Default)]
struct Slot {
    style: Option<BorderStyle>,
    opacity: f32,
    level: f32,
    want: Option<(BorderStyle, f32)>,
}

#[derive(Default)]
pub struct Borders {
    slots: HashMap<String, Slot>,
    /// The last new shape, how far it has come up, and whether it is still wanted.
    shape: Option<(Shown, f32, bool)>,
}

impl Borders {
    pub fn show(&mut self, key: &str, style: BorderStyle, opacity: f32) {
        self.slots.entry(key.to_owned()).or_default().want = Some((style, opacity));
    }

    /// The shape a window is about to get. For every frame.
    pub fn reshape(&mut self, shown: Option<&Shown>) {
        match shown {
            Some(s) => {
                let level = self.shape.take().filter(|(was, ..)| was.key == s.key).map_or(0.0, |(_, level, _)| level);
                self.shape = Some((s.clone(), level, true));
            }
            None => self.shape.iter_mut().for_each(|s| s.2 = false),
        }
    }

    pub fn update(&mut self, dt: f32) {
        if let Some((_, level, wanted)) = &mut self.shape {
            *level = fade_step(*level, *wanted, dt);
        }
        self.shape.take_if(|(_, level, wanted)| !*wanted && *level <= 0.0);
        self.slots.retain(|_, slot| {
            let want = slot.want.take();
            if let Some((style, opacity)) = want {
                slot.style = Some(style);
                slot.opacity = opacity.clamp(0.0, 1.0);
            }
            slot.level = fade_step(slot.level, want.is_some(), dt);
            slot.level > 0.0
        });
    }

    pub fn draw(&self, panels: &[WinPanel], out: &mut Vec<BorderDraw>) {
        if let Some((shown, level, _)) = &self.shape
            && let Some(p) = panels.iter().find(|p| p.key == shown.key)
        {
            out.push(outline(p, shown.preview.size_m * 0.5, SHAPE.0, level * SHAPE.1));
        }
        for p in panels {
            let Some(slot) = self.slots.get(&p.key) else { continue };
            let half = outline_half(Vec2::new(p.size.0, p.size.1));
            out.push(outline(p, half, slot.style.unwrap_or(BorderStyle::Normal).srgb(), slot.level * slot.opacity));
        }
    }
}

/// An outline of this half size around the middle of a window.
fn outline(p: &WinPanel, half: Vec2, color: [u8; 3], opacity: f32) -> BorderDraw {
    let [r, g, b] = color.map(srgb_to_linear);
    let (qw, qh) = (half.x + MARGIN, half.y + MARGIN);
    BorderDraw {
        model: Mat4::from_scale_rotation_translation(Vec3::new(qw, qh, qw), p.rot, p.pos + p.normal() * BORDER_LIFT),
        half: half.to_array(),
        half_angle: surface::half_angle(qw, p.curve_radius),
        color: Vec4::new(r, g, b, opacity),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fades_and_forgets() {
        let mut b = Borders::default();
        b.show("a", BorderStyle::Normal, 1.0);
        b.update(0.05);
        assert!((b.slots["a"].level - 0.5).abs() < 1e-5);
        b.update(0.05);
        assert!(b.slots["a"].level < 0.5);
        b.update(0.3);
        assert!(b.slots.is_empty());
    }

    #[test]
    fn a_new_shape_is_outlined_until_the_window_has_it() {
        let window = |key: &str| WinPanel {
            key: key.into(),
            window: "win:1".into(),
            popup_of: None,
            instance: halcyon_proto::windows::WindowInstance::Tile,
            pos: Vec3::ZERO,
            rot: glam::Quat::IDENTITY,
            size: (1.0, 0.6),
            source: [0.0, 0.0, 1000.0, 600.0],
            radius_m: 0.0,
            curve_radius: 0.0,
            interactive: true,
        };
        let panels = [window("a"), window("b")];
        let shown = Shown { key: "b".into(), preview: halcyon_layout::interact::Reshape { size_px: Vec2::new(1200.0, 500.0), size_m: Vec2::new(1.2, 0.5) } };
        let mut b = Borders::default();
        let drawn = |b: &Borders| {
            let mut out = Vec::new();
            b.draw(&panels, &mut out);
            out
        };
        for _ in 0..3 {
            b.reshape(Some(&shown));
            b.update(0.05);
        }
        let [d] = &drawn(&b)[..] else { panic!("one outline") };
        assert_eq!((d.half, d.color.w), ([0.6, 0.25], SHAPE.1), "at the new edge");
        b.reshape(None);
        b.update(0.05);
        assert_eq!(drawn(&b).len(), 1, "it fades");
        b.update(0.3);
        assert!(drawn(&b).is_empty());
    }
}
