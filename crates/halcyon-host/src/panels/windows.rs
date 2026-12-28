//! Desktop windows from their streams: one footprint-sized quad per window panel,
//! drawn from the picture [`crate::capture::feeds`] has of it, with hysteresis, a transparent
//! border with the window's shadow, rounded corners, and the occluder rects for the lasers layer.
//! Where each quad goes comes from [`super::placement`] (the dashboard module's placement).

use std::collections::HashMap;

use anyhow::Result;
use ash::vk;
use glam::{Mat4, Vec3, Vec4};

use super::placeholder::{IconSlot, PlaceholderIcons};
use super::placement::WinPanel;
use crate::capture::feeds::Picture;
use crate::gfx::device::VkContext;
use crate::gfx::filter::{self, Job, Kernel};
use crate::xr::layers::Layer;
use crate::xr::surface;
use crate::xr::swapchain::{Chain, Factory};

/// Transparent border inside each window swapchain (px): the runtime's bilinear tap then fades
/// the window edge out instead of cutting it.
pub const WIN_BORDER: u32 = 2;
/// Room for a window's shadow (`filter_v.frag`) at its sides, and above and below it, mm. It is part of
/// the window's own image: every layer costs the runtime time in every frame, and with too many
/// Monado misses each second refresh of the headset.
const SHADOW_ROOM: (f32, f32) = (28.0, 40.0);
/// The shadow's scale may be off by this much before the window is drawn anew for it.
const SHADOW_HYSTERESIS: f32 = 0.02;
/// Recreate window swapchains only when the footprint scale changes by more than this.
pub const FOOTPRINT_HYSTERESIS: f32 = 0.15;
/// Occluders sit this far (m) behind the window plane, so the beam's end at the hit point and
/// the ring are in front of them.
pub const OCCLUDER_BEHIND: f32 = 0.0005;

/// One window's quad layer: a footprint-sized swapchain. Its capacity is rounded up; the used
/// part (content + border) is the sub-image.
pub struct WinSurface {
    pub chain: Chain,
    pub cap: vk::Extent2D,
    /// Content size in swapchain px (without the border).
    pub out: (u32, u32),
    pub rect_src: [f32; 4],
    /// Image px per mm of the window for its shadow; 0 = no shadow.
    shadow: f32,
    /// Has a released image (may be submitted).
    pub ready: bool,
    pub dirty: bool,
    /// Opacity the image was drawn with (fade-in).
    pub alpha: f32,
}

pub struct Windows {
    pub surfaces: HashMap<String, WinSurface>,
    pub footprint: filter::Footprint,
    pub kernel: Kernel,
    pub format: vk::Format,
    /// Opacity per panel key (missing = 1); 0 hides the window (its slot shows a placeholder).
    pub alpha: HashMap<String, f32>,
    /// Placeholder symbols: the slots that show one this frame, and the clock
    /// for their breathing.
    pub icons: PlaceholderIcons,
    pub icon_slots: Vec<IconSlot>,
    pub icon_time: f64,
}

/// The size to allocate: rounded up, so interactive resizes don't recreate every frame.
fn roomy(need: vk::Extent2D) -> vk::Extent2D {
    vk::Extent2D { width: need.width.next_multiple_of(128), height: need.height.next_multiple_of(128) }
}

/// Large enough, and not wastefully large. Compared with what would be allocated instead: a
/// small menu needs far less than the smallest allocation.
fn fits(cap: vk::Extent2D, need: vk::Extent2D) -> bool {
    let area = |e: vk::Extent2D| e.width as u64 * e.height as u64;
    cap.width >= need.width && cap.height >= need.height && area(cap) <= 3 * area(roomy(need))
}

impl WinSurface {
    fn border(&self) -> (u32, u32) {
        border(self.shadow)
    }
}

/// Around the content, px: at the sides, and above and below.
fn border(shadow: f32) -> (u32, u32) {
    let room = |mm: f32| (mm * shadow).ceil() as u32 + WIN_BORDER;
    (room(SHADOW_ROOM.0), room(SHADOW_ROOM.1))
}

/// Px per mm for the shadow of `p`, `out` px wide; popups have one of their own, drawn by the app.
fn shadow_scale(p: &WinPanel, out: u32, old: Option<f32>) -> f32 {
    if p.popup_of.is_some() || p.size.0 <= 0.0 || p.size.1 <= 0.0 {
        return 0.0;
    }
    let want = out as f32 / (p.size.0 * 1000.0);
    old.filter(|old| (want / old - 1.0).abs() <= SHADOW_HYSTERESIS).unwrap_or(want)
}

impl Windows {
    pub fn new(format: vk::Format, kernel: Kernel, oversample: f32) -> Self {
        Self { surfaces: HashMap::new(), footprint: filter::Footprint { oversample, hysteresis: FOOTPRINT_HYSTERESIS, scale: None }, kernel, format, alpha: HashMap::new(), icons: PlaceholderIcons::default(), icon_slots: Vec::new(), icon_time: 0.0 }
    }

    /// Matches the surfaces to the panels (by key), (re)creates swapchains, and returns the
    /// filter jobs for the surfaces to redraw (their images are acquired). `source`: the
    /// current picture of a panel, if there is one.
    #[allow(clippy::too_many_arguments)]
    pub fn sync(
        &mut self,
        f: &Factory,
        vkc: &VkContext,
        panels: &[WinPanel],
        source: &dyn Fn(&WinPanel) -> Option<Picture>,
        force_dirty: bool,
        draw: bool,
    ) -> Result<(Vec<Job>, Vec<String>)> {
        let mut jobs = Vec::new();
        let mut which = Vec::new();
        // A switch usually replaces one client with another of the same size.
        // Reuse its allocation this frame, never its image or readiness.
        let Some(scale) = self.footprint.scale else { return Ok((jobs, which)) };
        let mut gone: Vec<_> = self.surfaces.keys()
            .filter(|key| !panels.iter().any(|p| &p.key == *key))
            .cloned()
            .collect();
        for p in panels {
            let Some(src) = source(p) else {
                if let Some(s) = self.surfaces.get_mut(&p.key) {
                    s.ready = false;
                    s.dirty = true;
                }
                continue;
            };
            let rect_src = src.rect;
            let out = ((rect_src[2] * scale).round().max(4.0) as u32, (rect_src[3] * scale).round().max(4.0) as u32);
            let shadow = shadow_scale(p, out.0, self.surfaces.get(&p.key).map(|s| s.shadow));
            let border = border(shadow);
            let need = vk::Extent2D { width: out.0 + 2 * border.0, height: out.1 + 2 * border.1 };
            let fits = |s: &WinSurface| fits(s.cap, need);
            if !self.surfaces.contains_key(&p.key)
                && let Some(index) = gone.iter().position(|key| fits(&self.surfaces[key]))
            {
                let mut spare = self.surfaces.remove(&gone.swap_remove(index)).unwrap();
                spare.ready = false;
                spare.dirty = true;
                self.surfaces.insert(p.key.clone(), spare);
            }
            let recreate = !self.surfaces.get(&p.key).is_some_and(fits);
            if recreate {
                let cap = roomy(need);
                let chain = Chain::new(f, vkc, self.format, cap, 1, true)?;
                log::info!(
                    "[windows] {}: swapchain {}x{} for {}x{} content (+{}x{} px border) from {:.0}x{:.0} stream px",
                    p.key,
                    cap.width,
                    cap.height,
                    out.0,
                    out.1,
                    border.0,
                    border.1,
                    rect_src[2],
                    rect_src[3]
                );
                let s = WinSurface { chain, cap, out, rect_src, shadow, ready: false, dirty: true, alpha: 1.0 };
                if let Some(old) = self.surfaces.insert(p.key.clone(), s) {
                    old.chain.destroy(&vkc.device);
                }
            }
            let s = self.surfaces.get_mut(&p.key).unwrap();
            let alpha = self.alpha.get(&p.key).copied().unwrap_or(1.0);
            if s.out != out || s.shadow != shadow || s.rect_src != rect_src || force_dirty || src.fresh || s.alpha != alpha {
                s.dirty = true;
            }
            s.alpha = alpha;
            s.out = out;
            s.shadow = shadow;
            s.rect_src = rect_src;
            if s.dirty && draw && (alpha > 0.0 || !s.ready) {
                s.chain.acquire()?;
                let radius_px = if p.mpp() > 0.0 { p.radius_m / p.mpp() } else { 0.0 } as f64;
                jobs.push(Job {
                    source: src.view,
                    source_extent: src.extent,
                    rect: rect_src,
                    out,
                    border,
                    shadow,
                    radius: (radius_px * rect_src[2] as f64 / p.source[2].max(1.0) * scale as f64) as f32,
                    kernel: self.kernel,
                    phase: (0.0, 0.0),
                    alpha: s.alpha.max(0.0),
                    target: s.chain.image(),
                    target_view: s.chain.view(),
                    target_extent: s.cap,
                });
                which.push(p.key.clone());
            }
        }
        for key in gone {
            self.surfaces.remove(&key).unwrap().chain.destroy(&vkc.device);
        }
        Ok((jobs, which))
    }

    /// After the frame's fence: release what was drawn.
    pub fn release(&mut self, which: &[String]) -> Result<()> {
        self.icons.release()?;
        for k in which {
            if let Some(s) = self.surfaces.get_mut(k) {
                if s.chain.acquired.is_some() {
                    s.chain.release()?;
                    s.ready = true;
                    s.dirty = false;
                }
            }
        }
        Ok(())
    }

    fn shown<'a>(&'a self, panels: &'a [WinPanel]) -> impl Iterator<Item = (&'a WinPanel, &'a WinSurface)> {
        panels
            .iter()
            .filter(|p| self.alpha.get(&p.key).is_none_or(|a| *a > 0.0))
            .filter_map(|p| self.surfaces.get(&p.key).filter(|s| s.ready || s.chain.acquired.is_some()).map(|s| (p, s)))
    }

    /// Whether the window's surface has an image yet.
    pub fn has_frame(&self, key: &str) -> bool {
        self.surfaces.get(key).is_some_and(|s| s.ready)
    }

    /// Quads in panel order (tiles first, popups last = on top).
    pub fn layers<'a>(&'a self, panels: &'a [WinPanel], out: &mut Vec<Layer<'a>>) {
        self.icons.layers(&self.icon_slots, self.icon_time, out);
        for (p, s) in self.shown(panels) {
            let border = s.border();
            let used = (s.out.0 + 2 * border.0, s.out.1 + 2 * border.1);
            // The quad grows by the border so the content's size doesn't change.
            let size = (p.size.0 * used.0 as f32 / s.out.0 as f32, p.size.1 * used.1 as f32 / s.out.1 as f32);
            out.push(Layer::Panel { chain: &s.chain, used, pos: p.pos, rot: p.rot, size, radius: p.curve_radius, family: family_of(p), popup: p.popup_of.is_some() });
        }
    }

    /// Window rectangles (content area, rounded corners) for the lasers layer's depth buffer.
    pub fn occluders(&self, panels: &[WinPanel], out: &mut Vec<(Mat4, Vec4)>) {
        for (p, s) in self.shown(panels) {
            if !s.ready {
                continue;
            }
            let half = (p.size.0 / 2.0, p.size.1 / 2.0);
            let pos = p.pos - p.normal() * OCCLUDER_BEHIND;
            out.push((
                Mat4::from_scale_rotation_translation(Vec3::new(half.0, half.1, half.0), p.rot, pos),
                Vec4::new(half.0, half.1, p.radius_m, surface::half_angle(half.0, p.curve_radius)),
            ));
        }
    }

    pub fn mark_all_dirty(&mut self) {
        for s in self.surfaces.values_mut() {
            s.dirty = true;
        }
    }

    pub fn destroy(self, d: &ash::Device) {
        self.icons.destroy(d);
        for (_, s) in self.surfaces {
            s.chain.destroy(d);
        }
    }
}

/// Layer-order family of a panel: its window (the parent's, for a popup) and instance, never 0.
pub(super) fn family_of(p: &WinPanel) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    (p.popup_of.as_deref().unwrap_or(&p.window), p.instance as u8).hash(&mut h);
    h.finish() | 1
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_new_allocation_always_fits() {
        // Even for a tiny menu; else it is made anew every frame and never drawn.
        for (width, height) in [(5, 5), (42, 59), (128, 128), (816, 455), (3000, 20)] {
            let need = vk::Extent2D { width, height };
            assert!(fits(roomy(need), need), "{width}x{height}");
        }
        let small = vk::Extent2D { width: 100, height: 100 };
        assert!(!fits(vk::Extent2D { width: 1024, height: 640 }, small));
    }

    #[test]
    fn windows_have_room_for_a_shadow_and_popups_do_not() {
        let mut p = WinPanel {
            key: "a".into(),
            window: "a".into(),
            popup_of: None,
            instance: halcyon_proto::windows::WindowInstance::Tile,
            pos: Vec3::ZERO,
            rot: glam::Quat::IDENTITY,
            size: (1.0, 0.6),
            source: [0.0, 0.0, 1000.0, 600.0],
            radius_m: 0.012,
            curve_radius: 2.0,
            interactive: true,
        };
        let shadow = shadow_scale(&p, 2000, None);
        assert_eq!((shadow, border(shadow)), (2.0, (56 + WIN_BORDER, 80 + WIN_BORDER)));
        // A window that grows a little is not drawn anew for it, one that grows more is.
        p.size = (1.01, 0.606);
        assert_eq!(shadow_scale(&p, 2000, Some(shadow)), shadow);
        p.size = (1.1, 0.66);
        assert_ne!(shadow_scale(&p, 2000, Some(shadow)), shadow);
        p.popup_of = Some("b".into());
        assert_eq!(border(shadow_scale(&p, 2000, Some(shadow))), (WIN_BORDER, WIN_BORDER));
    }
}
