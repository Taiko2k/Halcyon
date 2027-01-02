//! Module panels: one quad layer per retained panel, drawn by the halcyon-ui renderer into an
//! footprint-sized sRGB swapchain (premultiplied alpha), placed per [`Placement`], hit-tested for
//! pointer events in logical panel px.
//!
//! A panel redraws only when its display list changes, its swapchain is recreated, the glass
//! lighting changes (home / over a game), or, for panels with glass, the head moved more than
//! 5 mm relative to the panel since the last draw (design/launcher-smoked-island.md). While a
//! module is busy or sends an invalid list, the last good image stays.
//!
//! The dashboard's pages and the host's notices fade and grow in, and fade out: a removed one
//! keeps its last picture for [`FADE_OUT`], without taking input.

use std::collections::BTreeMap;
use std::time::{Duration, Instant};

use anyhow::Result;
use ash::vk;
use glam::{Mat4, Quat, Vec2, Vec3, Vec4};
use halcyon_layout::spec::FILE_SHORTCUTS_RIGHT_PX;
use halcyon_proto::display::{DISPLAY_LIST_VERSION, DisplayList, Primitive};
use halcyon_proto::{ModuleId, PanelId, Placement};
use halcyon_ui::render::Renderer;

use super::windows::FOOTPRINT_HYSTERESIS;
use crate::gfx::scene::ObjectDraw;
use crate::gfx::device::VkContext;
use crate::gfx::ui::{UiGfx, glass_view};
use crate::modules::retained::Retained;
use crate::xr::layers::Layer;
use crate::xr::math::from_proto;
use crate::xr::surface;
use crate::xr::swapchain::{Chain, Factory};

pub type Key = (ModuleId, PanelId);
type PanelHit = (Key, f32, (f32, f32), Vec3, Quat);

/// Head motion (m, relative to the panel) that re-renders a glass panel.
const GLASS_REDRAW_M: f32 = 0.005;
/// Preparing a panel for longer than this is worth a line in the log, ms.
const SLOW_MS: f32 = 3.0;
const PANEL_BORDER: u32 = 2;
const PANEL_OVERSAMPLE: f32 = 1.25;
// Give small icons and glass highlights a denser raster before compositor filtering.
const APP_DOCK: PanelId = PanelId(1);
const STATUS_ROW: PanelId = PanelId(4);
const DASHBOARD_RAIL: PanelId = PanelId(7);
const ICON_RASTER_MULTIPLIER: f32 = 1.4;
const MIN_PANEL_SPAN: u32 = 64;
const MAX_PANEL_EXTENT: u32 = 4096;
const FILES_PAGE: PanelId = crate::files::browser::PANEL;
/// The dashboard's page panels: apps, settings, the patch bay on them, files.
const PAGES: [PanelId; 4] = [PanelId(6), PanelId(20), PanelId(21), FILES_PAGE];
/// The large preview of a file.
const PREVIEW: PanelId = crate::files::browser::PREVIEW;
/// The dashboard's gizmo drawer.
pub const DRAWER: PanelId = PanelId(32);
/// Opacity of the system icons and Files shortcuts behind a fully open preview.
const COVERED: f32 = 0.15;
/// What is left of the rest of the dashboard behind a preview in the middle, and how long it takes to dim.
const DIMMED: f32 = 0.25;
const DIM: Duration = Duration::from_millis(250);
/// The dashboard's media bars: they come and go with their players.
pub(super) const MEDIA: [PanelId; 3] = [PanelId(8), PanelId(9), PanelId(10)];
/// The dashboard's keyboard button and the slider below the main window.
const KEYBOARD_BUTTON: PanelId = PanelId(2);
const WINDOW_SLIDER: PanelId = PanelId(5);
/// What pointing at the status row opens.
const STATUS_CARD: PanelId = PanelId(11);
/// The dashboard's small panels, which are there nearly all the time.
const SMALL: [PanelId; 6] = [APP_DOCK, KEYBOARD_BUTTON, STATUS_ROW, STATUS_CARD, WINDOW_SLIDER, DASHBOARD_RAIL];
/// The card and what it opens over sort as one, with an odd number that no file object has either.
const CARD_FAMILY: u64 = u64::MAX;
const FADE_IN: Duration = Duration::from_millis(160);
const FADE_OUT: Duration = Duration::from_millis(100);
/// Size of a page as it starts to appear.
const GROW_FROM: f32 = 0.97;
/// The agent module's panels from here on are the names at the orbs (its `LABELS`).
const AGENT_LABELS: u32 = 10;
const RESIZE_INTERVAL: Duration = Duration::from_millis(500);

fn footprint_scale(logical: [f32; 2], size_m: (f32, f32), radius: f32, panel_eye: Vec3, density: [f32; 2]) -> f32 {
    let eye = panel_eye.try_normalize().unwrap_or(Vec3::Z) * panel_eye.length().max(0.15);
    let angle = |x: f32, y: f32| {
        let a = surface::point(x, y, radius) - eye;
        let b = surface::point(-x, -y, radius) - eye;
        a.cross(b).length().atan2(a.dot(b)).to_degrees()
    };
    // Use a common scale for vectors and glyphs while covering both angular dimensions.
    let x = angle(size_m.0 * 0.5, 0.0) * density[0] / logical[0];
    let y = angle(0.0, size_m.1 * 0.5) * density[1] / logical[1];
    x.max(y) * PANEL_OVERSAMPLE
}

fn clamp_scale(logical: [f32; 2], scale: f32) -> f32 {
    let span = logical[0].max(logical[1]);
    // Leave room for both borders and rounding up to a whole pixel.
    let max = ((MAX_PANEL_EXTENT - 2 * PANEL_BORDER) as f32 / span).next_down();
    scale.clamp(MIN_PANEL_SPAN as f32 / span, max)
}

/// Opacity of a page `age` after it opened: quick at first, then settling.
fn fade_in(age: Duration) -> f32 {
    let left = 1.0 - (age.as_secs_f32() / FADE_IN.as_secs_f32()).min(1.0);
    1.0 - left * left * left
}

fn retain_scale(previous: f32, desired: f32, since_resize: Duration) -> f32 {
    let band = previous * (1.0 - FOOTPRINT_HYSTERESIS)..=previous * (1.0 + FOOTPRINT_HYSTERESIS);
    if since_resize >= RESIZE_INTERVAL && !band.contains(&desired) {
        desired
    } else {
        previous
    }
}

fn view_px_per_degree(extent: vk::Extent2D, fov: openxr::Fovf) -> [f32; 2] {
    // Convert the projection's pixel density at the optical axis from tan(angle) to degrees.
    let x = extent.width as f32 / (fov.angle_right.tan() - fov.angle_left.tan());
    let y = extent.height as f32 / (fov.angle_up.tan() - fov.angle_down.tan());
    [x.to_radians(), y.to_radians()]
}

pub struct Surface {
    chain: Chain,
    /// Drawn into the lasers layer ([`ModulePanels::in_scene`]); its image is made for that.
    in_scene: bool,
    extent: (u32, u32),
    scale: f32,
    allocated_at: Instant,
    drawn_revision: Option<u64>,
    drawn_eye: Option<Vec3>,
    drawn_over_game: bool,
    /// Drawn while some of its icons were still loading: how many there had been by then.
    awaits_icons: Option<u64>,
    /// The revision that failed validation (logged once).
    bad_revision: Option<u64>,
    pub pos: Vec3,
    pub rot: Quat,
    curve_radius: f32,
    pub size_m: (f32, f32),
    pub logical: [f32; 2],
    pub interactive: bool,
    input_regions: Vec<halcyon_proto::display::Rect>,
    /// The part with something on it, px ([`painted`]).
    painted: halcyon_proto::display::Rect,
    /// The parts one can't see through ([`solid`]).
    solid: Vec<(halcyon_proto::display::Rect, f32)>,
    ready: bool,
    born: Instant,
    opacity: f32,
    shortcut_opacity: f32,
    /// The picture to fade out with (fading panels only).
    last: Option<DisplayList>,
    /// Removed at this time, with this opacity.
    dying: Option<(Instant, f32)>,
}

impl Surface {
    fn hides_beams(&self) -> bool {
        self.interactive && self.input_regions.is_empty()
    }

    fn layer(&self, family: u64, popup: bool) -> Layer<'_> {
        let pad = 2 * PANEL_BORDER;
        let size = (
            self.size_m.0 * self.extent.0 as f32 / (self.extent.0 - pad) as f32,
            self.size_m.1 * self.extent.1 as f32 / (self.extent.1 - pad) as f32,
        );
        Layer::Panel { chain: &self.chain, used: self.extent, pos: self.pos, rot: self.rot, size, radius: self.curve_radius, family, popup }
    }
}

/// The dashboard's small panels, then the card that opens over them, then the file objects.
fn depth_group(dashboard: bool, panel: PanelId) -> u8 {
    match (dashboard, panel) {
        (true, STATUS_CARD) => 1,
        (true, _) => 0,
        _ => 2,
    }
}

/// By group, and in one by distance.
fn far_to_near(a: (u8, f32), b: (u8, f32)) -> std::cmp::Ordering {
    a.0.cmp(&b.0).then(b.1.total_cmp(&a.1))
}

/// The rectangle around everything drawn on a panel, px. Shadows and halos do not count.
fn painted(dl: &DisplayList) -> halcyon_proto::display::Rect {
    use halcyon_proto::display::{Fill, Rect};
    let whole = Rect::new(0.0, 0.0, dl.size[0], dl.size[1]);
    let mut on: Option<[f32; 4]> = None;
    for prim in &dl.prims {
        let r = match prim {
            Primitive::Rect { fill, border, .. } if *fill == Fill::None && border.is_none() => continue,
            Primitive::Rect { rect, .. } | Primitive::Glass { rect, .. } => *rect,
            Primitive::Image(image) => image.rect,
            Primitive::Text(run) => {
                let (from, to) = run.glyphs.iter().fold((f32::INFINITY, f32::NEG_INFINITY), |(a, b), g| (a.min(g.x), b.max(g.x)));
                if from > to {
                    continue;
                }
                Rect::new(run.origin[0] + from, run.origin[1] - run.size, to - from + run.size, 1.3 * run.size)
            }
            Primitive::Line { from, to, width, .. } => {
                let (x, y) = (from[0].min(to[0]), from[1].min(to[1]));
                Rect::new(x - width / 2.0, y - width / 2.0, (from[0] - to[0]).abs() + width, (from[1] - to[1]).abs() + width)
            }
            _ => continue,
        };
        let r = r.intersect(&whole);
        if r.w > 0.0 && r.h > 0.0 {
            let o = on.unwrap_or([r.x, r.y, r.right(), r.bottom()]);
            on = Some([o[0].min(r.x), o[1].min(r.y), o[2].max(r.right()), o[3].max(r.bottom())]);
        }
    }
    on.map_or(Rect::new(0.0, 0.0, 0.0, 0.0), |[x, y, r, b]| Rect::new(x, y, r - x, b - y))
}

/// Parts of a panel smaller than this hide nothing worth the drawing, px.
const SOLID_MIN: f32 = 12.0;
/// At most so many of them, the largest.
const SOLID_MAX: usize = 24;

/// The parts of a panel that one can't see through, px, each with its corner radius: surfaces, keys
/// and pictures, but neither text and icons nor what is empty around them.
fn solid(dl: &DisplayList) -> Vec<(halcyon_proto::display::Rect, f32)> {
    use halcyon_proto::display::{Fill, Rect};
    let opaque = |f: &Fill| match f {
        Fill::None => false,
        Fill::Solid(c) => c.a() > 0.5,
        Fill::Linear { stops, .. } | Fill::Radial { stops, .. } => !stops.is_empty() && stops.iter().all(|s| s.color.a() > 0.5),
    };
    let largest = |r: &halcyon_proto::display::Radii| r.0.into_iter().fold(0.0, f32::max);
    let mut clips = vec![(Rect::new(0.0, 0.0, dl.size[0], dl.size[1]), 0.0)];
    let mut out: Vec<(Rect, f32)> = Vec::new();
    for prim in &dl.prims {
        let &(clip, clip_radius) = clips.last().unwrap();
        let (rect, radius) = match prim {
            Primitive::PushClip { rect, radii } => {
                clips.push((rect.intersect(&clip), largest(radii)));
                continue;
            }
            Primitive::PushFade { rect, .. } => {
                clips.push((rect.intersect(&clip), 0.0));
                continue;
            }
            Primitive::PopClip => {
                if clips.len() > 1 {
                    clips.pop();
                }
                continue;
            }
            Primitive::Rect { rect, radii, fill, .. } if opaque(fill) => (*rect, largest(radii)),
            Primitive::Glass { rect, params } => (*rect, largest(&params.radii)),
            // A picture is cut to its shape; an icon is not.
            Primitive::Image(image) if image.tint.is_none() && clips.len() > 1 => (image.rect, clip_radius),
            _ => continue,
        };
        let r = rect.intersect(&clip);
        let inside = |o: &Rect| r.x >= o.x && r.y >= o.y && r.right() <= o.right() && r.bottom() <= o.bottom();
        if r.w >= SOLID_MIN && r.h >= SOLID_MIN && !out.iter().any(|(o, _)| inside(o)) {
            out.push((r, radius));
        }
    }
    out.sort_by(|(a, _), (b, _)| (b.w * b.h).total_cmp(&(a.w * a.h)));
    out.truncate(SOLID_MAX);
    out
}

/// Poses the placements are relative to.
pub struct Frames {
    pub anchor: Option<(Vec3, Quat)>,
    pub head: Option<(Vec3, Quat)>,
    pub hands: [Option<(Vec3, Quat)>; 2],
}

pub struct ModulePanels {
    pub map: BTreeMap<Key, Surface>,
    pub dashboard_curve: Option<(ModuleId, f32)>,
    /// The pop-up of a dictation: in front of everything, see [`Self::prompt_layer`].
    pub prompt: Option<Key>,
    pub window_control_families: Vec<u64>,
    /// The dashboard is hidden and pinned windows are not: only their controls are there.
    pub only_window_controls: bool,
    pub show_video: bool,
    /// Panels of file objects that are not opaque.
    pub file_opacity: std::collections::HashMap<PanelId, f32>,
    /// Those that are not in their own size.
    pub file_scale: std::collections::HashMap<PanelId, f32>,
    /// File objects and other small things ([`Self::in_scene`]) are drawn into the lasers layer
    /// ([`Self::objects`]) instead of being layers of their own: there can be many, and each layer
    /// costs the runtime time in every frame.
    pub small_in_scene: bool,
    /// How far the icons have faded behind the preview (0 to 1), and when that was so.
    covered: (f32, Option<Instant>),
    /// The large preview is in the middle, over the file manager and no longer over the icons; and how
    /// far everything else of the dashboard is dimmed for it.
    pub enlarged: bool,
    dimmed: f32,
    /// The preview has been pushed into the file manager, which fades out for it; and how far it has.
    pub page_gives_way: bool,
    given_way: f32,
    /// The moving pictures on them.
    pub films: super::film::Films,
    format: vk::Format,
    drawing: Vec<Key>,
    font_hash: u64,
    pub redraws: u64,
    px_per_degree: Option<[f32; 2]>,
    #[cfg(test)]
    gpu_ms: Vec<f32>,
    #[cfg(test)]
    reallocated: usize,
}

pub fn resolve(p: &Placement, f: &Frames) -> Option<(Vec3, Quat)> {
    let rel = |base: Option<(Vec3, Quat)>, pose| {
        let (bp, br) = base?;
        let (p, r) = from_proto(pose);
        Some((bp + br * p, br * r))
    };
    match p {
        Placement::Anchor(pose) | Placement::AnchorFlat(pose) => rel(f.anchor, pose),
        Placement::Stage(pose) => Some(from_proto(pose)),
        Placement::Hand(h, pose) => rel(f.hands[*h as usize], pose),
        Placement::Head(pose) => rel(f.head, pose),
    }
}

/// Resolve a dashboard-attached panel in the same cylinder as its window tiles.
fn panel_surface(placement: &Placement, frames: &Frames, radius: f32) -> Option<(Vec3, Quat, f32)> {
    if let Placement::Anchor(pose) = placement && radius > 0.0 {
        let (anchor, orientation) = frames.anchor?;
        let (local, rotation) = from_proto(pose);
        let offset = local.z - halcyon_layout::spec::MAIN_AREA_OFFSET.z;
        if offset < radius {
            let (bent, tangent, surface_radius) = surface::bend(local, rotation, radius, offset);
            return Some((anchor + orientation * bent, orientation * tangent, surface_radius));
        }
    }
    resolve(placement, frames).map(|(pos, rot)| (pos, rot, 0.0))
}

/// The renderer's own checks, done before an image is acquired so a bad list never costs the
/// last good image.
pub fn validate(dl: &DisplayList, font_hash: u64) -> Result<(), String> {
    if dl.version != DISPLAY_LIST_VERSION {
        return Err(format!("display list version {} (host speaks {DISPLAY_LIST_VERSION})", dl.version));
    }
    if !dl.size.iter().all(|d| d.is_finite() && *d >= 1.0) || !dl.scale.is_finite() || !(0.25..=4.0).contains(&dl.scale) || !dl.text_gamma.is_finite() {
        return Err(format!("bad size {:?} / scale {} / text gamma {}", dl.size, dl.scale, dl.text_gamma));
    }
    let (w, h) = Renderer::target_size(dl);
    if w > MAX_PANEL_EXTENT || h > MAX_PANEL_EXTENT {
        return Err(format!("panel too large: {w}x{h} px"));
    }
    if dl.prims.iter().any(|p| matches!(p, Primitive::Text(_))) && dl.font_table_hash != Some(font_hash) {
        return Err("the display list was shaped with another font table".into());
    }
    Ok(())
}

/// What records have at home also without the dashboard.
const TRACKS: Key = (crate::files::MODULE, crate::files::TRACKS);

impl ModulePanels {
    pub fn new(format: vk::Format) -> Self {
        Self {
            dashboard_curve: None,
            prompt: None,
            window_control_families: Vec::new(),
            only_window_controls: false,
            show_video: false,
            file_opacity: Default::default(),
            file_scale: Default::default(),
            map: BTreeMap::new(),
            small_in_scene: false,
            covered: (0.0, None),
            enlarged: false,
            dimmed: 0.0,
            page_gives_way: false,
            given_way: 0.0,
            films: Default::default(),
            format,
            drawing: Vec::new(),
            font_hash: halcyon_ui::Fonts::embedded().table_info().hash,
            redraws: 0,
            px_per_degree: None,
            #[cfg(test)]
            gpu_ms: Vec::new(),
            #[cfg(test)]
            reallocated: 0,
        }
    }

    /// Feed the projection swapchain's per-eye extent and both current FOVs.
    pub fn set_views(&mut self, extent: vk::Extent2D, fovs: [openxr::Fovf; 2]) {
        let density = fovs.into_iter()
            .map(|fov| view_px_per_degree(extent, fov))
            .filter(|ppd| ppd.iter().all(|p| p.is_finite() && *p > 0.0))
            .reduce(|a, b| [a[0].max(b[0]), a[1].max(b[1])]);
        if let Some(density) = density {
            self.px_per_degree = Some(density);
        }
    }

    /// Whether a panel is drawn into the lasers layer: the file objects, the controls at the windows'
    /// edges, the agents' names and the dashboard's small panels. Nothing on them is read at length.
    fn in_scene(&self, key: Key) -> bool {
        self.small_in_scene
            && (key.0 == crate::files::MODULE
                || key.0 == super::window_controls::MODULE
                || self.dashboard_curve.is_some_and(|(module, _)| key.0 == module) && (SMALL.contains(&key.1) || MEDIA.contains(&key.1))
                || key.1.0 >= AGENT_LABELS && self.prompt.is_some_and(|(agent, _)| key.0 == agent))
    }

    fn fades(&self, key: Key) -> bool {
        key.0 == super::notice::HOST_MODULE || (PAGES.contains(&key.1) || key.1 == PREVIEW || MEDIA.contains(&key.1)) && self.dashboard_curve.is_some_and(|(module, _)| key.0 == module)
    }

    /// Fade the icons while the preview is present, even if the Files page is currently closed.
    fn cover_icons(&mut self, retained: &Retained, now: Instant) {
        let covers = !self.enlarged && self.dashboard_curve.is_some_and(|(module, _)| retained.panels.contains_key(&(module, PREVIEW)));
        let dt = self.covered.1.map_or(0.0, |t| now.saturating_duration_since(t).as_secs_f32());
        let step = if covers { dt / FADE_IN.as_secs_f32() } else { -dt / FADE_OUT.as_secs_f32() };
        self.covered = ((self.covered.0 + step).clamp(0.0, 1.0), Some(now));
        let step = dt / DIM.as_secs_f32();
        self.dimmed = (self.dimmed + if self.enlarged { step } else { -step }).clamp(0.0, 1.0);
        self.given_way = (self.given_way + if self.page_gives_way { step } else { -step }).clamp(0.0, 1.0);
    }

    /// Redraws the panels that were removed a moment ago, fainter each time, and drops them after.
    fn fade_out(&mut self, vkc: &VkContext, retained: &Retained, head: Option<Vec3>, ui: &mut UiGfx, over_game: bool, draw: bool, now: Instant) -> Result<()> {
        let gone: Vec<Key> = self.map.keys().filter(|k| !retained.panels.contains_key(k)).copied().collect();
        for k in gone {
            let fades = draw && self.fades(k);
            let s = self.map.get_mut(&k).unwrap();
            let (since, from) = *s.dying.get_or_insert((now, s.opacity));
            let left = 1.0 - now.duration_since(since).as_secs_f32() / FADE_OUT.as_secs_f32();
            let keep = fades && s.ready && s.size_m.0 > 0.0 && left > 0.0 && from > 0.0;
            let Some(dl) = s.last.as_ref().filter(|_| keep) else {
                self.map.remove(&k).unwrap().chain.destroy(&vkc.device);
                continue;
            };
            s.interactive = false;
            s.opacity = from * left;
            s.chain.acquire()?;
            let view = glass_view(s.pos, s.rot, s.size_m, head.unwrap_or(s.pos + s.rot * Vec3::Z));
            ui.renderer.set_next_raster(s.scale, PANEL_BORDER);
            ui.renderer.set_next_opacity(s.opacity);
            if s.shortcut_opacity < 1.0 {
                ui.renderer.set_next_left_opacity(FILE_SHORTCUTS_RIGHT_PX, s.shortcut_opacity);
            }
            if let Err(e) = ui.render(dl, s.chain.image(), s.chain.view(), s.extent, view, over_game) {
                log::error!("[panels] module {} panel {}: fade failed: {e:#}", k.0.0, k.1.0);
                let mut s = self.map.remove(&k).unwrap();
                s.chain.release()?;
                s.chain.destroy(&vkc.device);
                continue;
            }
            self.redraws += 1;
            self.drawing.push(k);
        }
        Ok(())
    }

    /// Follows the retained panels: creates/drops surfaces, updates poses, and renders the panels
    /// that need it (images stay acquired until [`Self::release`]). `force`: redraw all.
    #[allow(clippy::too_many_arguments)]
    pub fn sync(
        &mut self,
        f: &Factory,
        vkc: &VkContext,
        retained: &Retained,
        frames: &Frames,
        ui: &mut UiGfx,
        over_game: bool,
        force: bool,
        draw: bool,
        now: Instant,
    ) -> Result<()> {
        let head = frames.head.map(|h| h.0);
        let icons_loaded = ui.renderer.icons_loaded();
        self.fade_out(vkc, retained, head, ui, over_game, draw && !self.only_window_controls, now)?;
        self.cover_icons(retained, now);
        let covered_opacity = 1.0 - (1.0 - COVERED) * self.covered.0;
        for (k, p) in &retained.panels {
            let dl = &p.desc.display;
            let dashboard = self.dashboard_curve.filter(|(module, _)| k.0 == *module);
            // The host's notices stand on the dashboard's curve too.
            let curve = self.dashboard_curve.filter(|(module, _)| k.0 == *module || k.0 == super::notice::HOST_MODULE);
            let radius = curve.map_or(0.0, |(_, radius)| radius);
            let Some((pos, rot, curve_radius)) = panel_surface(&p.desc.placement, frames, radius) else {
                if let Some(s) = self.map.get_mut(k) {
                    s.size_m = (0.0, 0.0);
                }
                continue;
            };
            let fades = self.fades(*k);
            let born = self.map.get(k).filter(|s| s.dying.is_none()).map_or(now, |s| s.born);
            // At least a trace on the first frame: it is submitted as soon as it exists.
            let there = if fades { fade_in(now.duration_since(born) + Duration::from_millis(8)) } else { 1.0 };
            let opacity = if fades {
                there
            } else if k.1 == DASHBOARD_RAIL && dashboard.is_some() {
                covered_opacity
            } else if k.0 == crate::files::MODULE {
                self.file_opacity.get(&k.1).copied().unwrap_or(1.0)
            } else {
                1.0
            };
            let dims = dashboard.is_some() && k.1 != PREVIEW;
            let opacity = if dims { opacity * (1.0 - (1.0 - DIMMED) * self.dimmed) } else { opacity };
            let opacity = if dashboard.is_some() && k.1 == FILES_PAGE { opacity * (1.0 - self.given_way) } else { opacity };
            let shortcut_opacity = if k.1 == FILES_PAGE && dashboard.is_some() { covered_opacity } else { 1.0 };
            let grow = if fades && k.1 != PREVIEW { GROW_FROM + (1.0 - GROW_FROM) * there } else { 1.0 };
            let size = (p.desc.width_m, p.height_m());
            let has_size = size.0.is_finite() && size.1.is_finite() && size.0 > 0.0 && size.1 > 0.0;
            if let Some(s) = self.map.get_mut(k) {
                s.pos = pos;
                s.rot = rot;
                s.curve_radius = curve_radius;
                s.born = born;
                s.dying = None;
                // Keep the old size until the raster matches the new layout.
                if !has_size {
                    s.size_m = (0.0, 0.0);
                } else if s.logical == dl.size {
                    s.size_m = (size.0 * grow, size.1 * grow);
                }
                s.interactive = p.desc.interactive;
            }
            if !draw || !has_size || !self.allowed(*k) {
                continue;
            }
            if let Err(e) = validate(dl, self.font_hash) {
                if let Some(s) = self.map.get_mut(k) {
                    if s.bad_revision == Some(p.revision) {
                        continue;
                    }
                    s.bad_revision = Some(p.revision);
                }
                log::error!("[panels] module {} panel {}: {e}; keeping the last good image", k.0.0, k.1.0);
                continue;
            }

            let old = self.map.get(k);
            if old.is_some_and(|s| s.bad_revision == Some(p.revision)) {
                continue;
            }
            let same_size = old.filter(|s| s.logical == dl.size);
            let eye = head.map(|h| rot.inverse() * (h - pos));
            let in_scene = self.in_scene(*k);
            // What goes through the lasers layer is sampled once more on its way to the eye.
            let detail = if dashboard.is_some() && (in_scene || matches!(k.1, APP_DOCK | DASHBOARD_RAIL)) {
                ICON_RASTER_MULTIPLIER
            } else {
                1.0
            };
            let desired = self.px_per_degree.zip(eye).filter(|(_, eye)| eye.is_finite())
                .map(|(ppd, eye)| footprint_scale(dl.size, size, curve_radius, eye, ppd) * detail);
            let since_resize = old.map_or(RESIZE_INTERVAL, |s| now.duration_since(s.allocated_at));
            let mut scale = match (same_size, desired) {
                (Some(s), Some(desired)) => retain_scale(s.scale, clamp_scale(dl.size, desired), since_resize),
                (Some(s), None) => s.scale,
                (None, desired) => clamp_scale(dl.size, desired.unwrap_or(dl.scale * detail)),
            };
            let extent = Renderer::scaled_target_size(dl.size, scale, PANEL_BORDER);
            let need = vk::Extent2D { width: extent.0, height: extent.1 };
            let recreate = old.is_none_or(|s| s.extent != extent);
            // The clock and battery strip can change width on its first samples.
            let status_reflow = dashboard.is_some() && k.1 == STATUS_ROW && same_size.is_none();
            if recreate && !status_reflow && since_resize < RESIZE_INTERVAL {
                continue;
            }
            if let Some(s) = same_size.filter(|_| !recreate) {
                scale = s.scale;
            }
            let has_glass = dl.prims.iter().any(|p| matches!(p, Primitive::Glass { .. }));
            let redraw = force
                || recreate
                || old.is_some_and(|s| {
                    s.drawn_revision != Some(p.revision)
                        || s.opacity != opacity
                        || s.shortcut_opacity != shortcut_opacity
                        || s.scale != scale
                        || s.awaits_icons.is_some_and(|n| n != icons_loaded)
                        || has_glass
                            && (s.drawn_over_game != over_game
                                || match (eye, s.drawn_eye) {
                                    (Some(a), Some(b)) => a.distance(b) > GLASS_REDRAW_M,
                                    (a, b) => a != b,
                                })
                });
            if !redraw {
                continue;
            }

            let mut replacement = if recreate {
                Some(Chain::new(
                    // A picture we read ourselves must not be the runtime's.
                    if in_scene { &Factory::Local } else { f },
                    vkc,
                    self.format,
                    need,
                    1,
                    true,
                )?)
            } else {
                None
            };
            let chain = match &mut replacement {
                Some(chain) => chain,
                None => &mut self.map.get_mut(k).unwrap().chain,
            };
            chain.acquire()?;
            let view = glass_view(pos, rot, size, head.unwrap_or(pos + rot * Vec3::Z));
            ui.renderer.set_next_raster(scale, PANEL_BORDER);
            ui.renderer.set_next_opacity(opacity);
            if shortcut_opacity < 1.0 {
                ui.renderer.set_next_left_opacity(FILE_SHORTCUTS_RIGHT_PX, shortcut_opacity);
            }
            let stats = match ui.render(dl, chain.image(), chain.view(), extent, view, over_game) {
                Ok(stats) => stats,
                Err(e) => {
                    log::error!("[panels] module {} panel {}: render failed: {e:#}", k.0.0, k.1.0);
                    chain.release()?;
                    if let Some(chain) = replacement {
                        chain.destroy(&vkc.device);
                    }
                    if let Some(s) = self.map.get_mut(k) {
                        s.bad_revision = Some(p.revision);
                    }
                    continue;
                }
            };
            log::trace!("[panels] module {} panel {}: {:.3} ms GPU", k.0.0, k.1.0, stats.gpu_ms);
            if stats.build_ms > SLOW_MS {
                // The frame waits for this.
                log::debug!("[panels] module {} panel {}: {:.1} ms to prepare: {} icons, {} pictures, {} letters{}", k.0.0, k.1.0, stats.build_ms, stats.icons_rasterized, stats.pictures_uploaded, stats.glyphs_rasterized, if stats.atlas_cleared { ", all anew as the atlas was full" } else { "" });
            }
            #[cfg(test)]
            self.gpu_ms.push(stats.gpu_ms);
            self.redraws += 1;
            if let Some(chain) = replacement {
                log::info!(
                    "[panels] module {} panel {}: swapchain {}x{} ({scale:.3} px per logical px, {PANEL_BORDER} px border)",
                    k.0.0,
                    k.1.0,
                    extent.0,
                    extent.1
                );
                #[cfg(test)]
                {
                    self.reallocated += 1;
                }
                let s = Surface {
                    chain,
                    in_scene,
                    extent,
                    scale,
                    allocated_at: now,
                    drawn_revision: None,
                    drawn_eye: None,
                    drawn_over_game: over_game,
                    awaits_icons: None,
                    bad_revision: None,
                    pos,
                    rot,
                    curve_radius,
                    input_regions: Vec::new(),
                    painted: halcyon_proto::display::Rect::new(0.0, 0.0, 0.0, 0.0),
                    solid: Vec::new(),
                    size_m: size,
                    logical: dl.size,
                    interactive: p.desc.interactive,
                    ready: false,
                    born,
                    opacity,
                    shortcut_opacity,
                    last: None,
                    dying: None,
                };
                if let Some(old) = self.map.insert(*k, s) {
                    old.chain.destroy(&vkc.device);
                }
            }
            let s = self.map.get_mut(k).unwrap();
            s.extent = extent;
            s.scale = scale;
            s.logical = dl.size;
            s.size_m = (size.0 * grow, size.1 * grow);
            s.opacity = opacity;
            s.shortcut_opacity = shortcut_opacity;
            if s.drawn_revision != Some(p.revision) {
                s.last = fades.then(|| dl.clone());
            }
            s.drawn_revision = Some(p.revision);
            s.input_regions = dl.prims.iter().filter_map(|prim| match prim {
                Primitive::InputRegion(rect) => Some(*rect),
                _ => None,
            }).collect();
            s.painted = painted(dl);
            s.solid = if s.in_scene { Vec::new() } else { solid(dl) };
            s.drawn_eye = eye;
            s.drawn_over_game = over_game;
            s.awaits_icons = (stats.icons_waiting > 0).then_some(icons_loaded);
            s.bad_revision = None;
            self.drawing.push(*k);
        }
        Ok(())
    }

    pub fn release(&mut self) -> Result<()> {
        for k in std::mem::take(&mut self.drawing) {
            if let Some(s) = self.map.get_mut(&k) {
                s.chain.release()?;
                s.ready = true;
            }
        }
        self.films.release()
    }

    fn allowed(&self, key: Key) -> bool {
        !self.only_window_controls || key.0 == super::window_controls::MODULE || key == TRACKS
            || self.show_video && self.dashboard_curve.is_some_and(|(module, _)| key == (module, PREVIEW))
    }

    fn visible(&self) -> impl Iterator<Item = (&Key, &Surface)> {
        self.map.iter().filter(|(_, s)| (s.ready || s.chain.acquired.is_some()) && s.size_m.0 > 0.0)
            .filter(|(k, _)| self.allowed(**k))
    }

    pub fn layers<'a>(&'a self, out: &mut Vec<Layer<'a>>, main_window: Option<&super::placement::WinPanel>) {
        let preview_visible = self.dashboard_curve.is_some_and(|(module, _)| {
            self.visible().any(|(key, _)| *key == (module, PREVIEW))
        });
        for (key, s) in self.visible().filter(|(key, s)| !s.in_scene && Some(**key) != self.prompt) {
            let family = if key.0 == super::window_controls::MODULE {
                self.window_control_families.get(key.1.0 as usize).copied().unwrap_or(0)
            } else if key.1 == WINDOW_SLIDER && self.dashboard_curve.is_some_and(|(module, _)| key.0 == module) {
                main_window.map_or(0, super::windows::family_of)
            } else {
                0
            };
            if key.0 == crate::files::MODULE {
                out.push(s.layer(crate::files::family(key.1), false));
                out.extend(self.films.layer(*key, crate::files::family(key.1), false));
                continue;
            }
            // The preview and its film draw over the rails even when panel centres sort differently.
            if preview_visible && self.dashboard_curve.is_some_and(|(module, _)| key.0 == module) {
                if key.1 == PREVIEW {
                    out.push(s.layer(super::film::FAMILY, true));
                    out.extend(self.films.layer(*key, super::film::FAMILY, true));
                    continue;
                }
                if matches!(key.1, DASHBOARD_RAIL | FILES_PAGE) {
                    out.push(s.layer(super::film::FAMILY, false));
                    continue;
                }
            }
            // Middles do not tell which is in front: the card is to the side of the media bars.
            if self.dashboard_curve.is_some_and(|(module, _)| key.0 == module && self.map.contains_key(&(module, STATUS_CARD))) && (key.1 == STATUS_CARD || MEDIA.contains(&key.1)) {
                out.push(s.layer(CARD_FAMILY, key.1 == STATUS_CARD));
                continue;
            }
            out.push(s.layer(family, family != 0));
        }
    }

    /// To be drawn after everything else, also after the scene with the file objects: one has to see
    /// what is being understood, whatever is in the hand.
    pub fn prompt_layer(&self) -> Option<Layer<'_>> {
        self.visible().find(|(key, _)| Some(**key) == self.prompt).map(|(_, s)| s.layer(0, false))
    }

    /// The sheets of the file objects and the other small things for the lasers layer, far to near.
    /// The dashboard's come first: a file object in front of a wide one can be farther away than its middle.
    pub fn objects(&self, head: Vec3) -> Vec<ObjectDraw> {
        // An object is as near as its nearest sheet; its own sheets go from back to front.
        let mut near = BTreeMap::new();
        for (key, s) in self.visible().filter(|(key, _)| key.0 == crate::files::MODULE) {
            let d = near.entry(crate::files::family(key.1)).or_insert(f32::INFINITY);
            *d = s.pos.distance(head).min(*d);
        }
        let mut sheets: Vec<_> = self
            .visible()
            // Without the dashboard only the tracks of a record.
            .filter(|(key, s)| s.in_scene && (!self.only_window_controls || **key == TRACKS))
            .filter_map(|(key, s)| {
                let i = s.chain.acquired.or(s.chain.last)?;
                let file = key.0 == crate::files::MODULE;
                let dashboard = self.dashboard_curve.is_some_and(|(module, _)| key.0 == module);
                let near = (depth_group(dashboard, key.1), if file { near[&crate::files::family(key.1)] } else { s.pos.distance(head) });
                let Layer::Panel { size, used, .. } = s.layer(0, false) else { return None };
                let scale = self.file_scale.get(&key.1).copied().filter(|_| file).unwrap_or(1.0);
                let draw = ObjectDraw {
                    image: s.chain.images[i],
                    view: s.chain.views[i],
                    model: Mat4::from_scale_rotation_translation(Vec3::new(size.0 / 2.0 * scale, size.1 / 2.0 * scale, size.0 / 2.0 * scale), s.rot, s.pos),
                    half_angle: surface::half_angle(size.0 / 2.0 * scale, s.curve_radius),
                    uv: [used.0 as f32 / s.chain.extent.width as f32, used.1 as f32 / s.chain.extent.height as f32],
                    opacity: 1.0,
                    file: file.then_some(key.1),
                };
                let film = self.films.on(*key).and_then(|(chain, f)| {
                    let i = chain.acquired.or(chain.last)?;
                    let model = Mat4::from_scale_rotation_translation(Vec3::new(f.size_m.x / 2.0, f.size_m.y / 2.0, f.size_m.x / 2.0), f.rot, f.pos);
                    Some((near, ObjectDraw { image: chain.images[i], view: chain.views[i], model, half_angle: surface::half_angle(f.size_m.x / 2.0, f.radius), uv: [1.0, 1.0], opacity: f.opacity, file: Some(key.1) }))
                });
                Some([Some((near, draw)), film])
            })
            .flatten()
            .flatten()
            .collect();
        sheets.sort_by(|(a, _), (b, _)| far_to_near(*a, *b));
        sheets.into_iter().map(|s| s.1).collect()
    }

    /// What hides the lasers layer's things behind it: the painted part of a panel. Its empty margins
    /// hide nothing.
    pub fn occluders(&self, out: &mut Vec<(Mat4, Vec4)>, behind: f32) {
        for (key, s) in self.visible().filter(|(_, s)| s.hides_beams()) {
            out.extend(self.rect_behind(key, s, s.painted, 0.0, behind));
        }
    }

    /// What hides the small panels and file objects behind it but not the beams, which go through it:
    /// the solid parts of the panels with a layer of their own that are not among the
    /// [`Self::occluders`].
    pub fn covers(&self, out: &mut Vec<(Mat4, Vec4)>, behind: f32) {
        // One that is still fading in or out lets them be seen; the last pop-up is over everything anyway.
        for (key, s) in self.visible().filter(|(key, s)| !s.in_scene && !s.hides_beams() && s.opacity > 0.5 && Some(**key) != self.prompt) {
            out.extend(s.solid.iter().filter_map(|&(on, radius)| self.rect_behind(key, s, on, radius, behind)));
        }
        // A film lies on a sheet that has only an empty place for it.
        out.extend(self.films.covers(behind));
    }

    /// A rectangle of a panel, px, moved back by `behind`, as the depth pass draws it.
    fn rect_behind(&self, key: &Key, s: &Surface, on: halcyon_proto::display::Rect, radius: f32, behind: f32) -> Option<(Mat4, Vec4)> {
        let (pos, rot) = self.pose_at_px(key, on.x + on.w / 2.0, on.y + on.h / 2.0)?;
        let m = s.size_m.0 / s.logical[0];
        let half = (m * on.w / 2.0, s.size_m.1 * on.h / s.logical[1] / 2.0);
        (half.0 > 0.0 && half.1 > 0.0).then(|| {
            (
                Mat4::from_scale_rotation_translation(Vec3::new(half.0, half.1, half.0), rot, pos - rot * Vec3::Z * behind),
                Vec4::new(half.0, half.1, m * radius, surface::half_angle(half.0, s.curve_radius)),
            )
        })
    }

    /// Closest interactive panel hit. A captured pointer can cross gaps within its panel.
    pub fn hit(&self, origin: Vec3, dir: Vec3) -> Option<PanelHit> {
        self.visible().filter(|(_, s)| s.interactive)
            .filter_map(|(key, s)| Self::panel_hit(*key, s, origin, dir, false))
            .min_by(|a, b| a.1.total_cmp(&b.1))
    }

    /// Hit a particular visible panel independently of anything in front of it.
    pub fn hit_panel(&self, key: Key, origin: Vec3, dir: Vec3) -> Option<PanelHit> {
        let (_, s) = self.visible().find(|(k, s)| **k == key && s.interactive)?;
        Self::panel_hit(key, s, origin, dir, true)
    }

    pub fn captured_hit(&self, key: Key, origin: Vec3, dir: Vec3) -> Option<PanelHit> {
        let s = self.map.get(&key)?;
        (s.interactive && s.size_m.0 > 0.0).then(|| Self::panel_hit(key, s, origin, dir, true)).flatten()
    }

    fn panel_hit(key: Key, s: &Surface, origin: Vec3, dir: Vec3, captured: bool) -> Option<PanelHit> {
        let inv = s.rot.inverse();
        let (t, x, y) = surface::ray_hit(inv * (origin - s.pos), inv * dir, s.curve_radius)?;
        let u = x / s.size_m.0 + 0.5;
        let v = 0.5 - y / s.size_m.1;
        // Scaling past unity moves the controls down with the window's lower
        // edge. Keep the horizontal slider captured across that vertical move.
        // On the preview the hand may leave it while it scrubs, or moves it.
        let held = captured && key.1 == PREVIEW;
        let v = if captured && key.1 == PanelId(5) || held { v.clamp(0.0, 1.0) } else { v };
        let u = if held { u.clamp(0.0, 1.0) } else { u };
        if !(0.0..=1.0).contains(&u) || !(0.0..=1.0).contains(&v) {
            return None;
        }
        let xy = (u * s.logical[0], v * s.logical[1]);
        if !captured && !s.input_regions.is_empty() && !s.input_regions.iter().any(|r| r.contains(xy.0, xy.1)) {
            return None;
        }
        Some((key, t, xy, origin + dir * t, surface::tangent(s.rot, x, s.curve_radius)))
    }

    /// World position of a logical px point on a panel (the `--fake-aim` / `--aim-at` self-test).
    pub fn px_to_world(&self, k: &Key, x: f32, y: f32) -> Option<Vec3> {
        self.pose_at_px(k, x, y).map(|(position, _)| position)
    }

    /// The position and tangent of a logical px point on a panel.
    pub fn pose_at_px(&self, k: &Key, x: f32, y: f32) -> Option<(Vec3, Quat)> {
        let s = self.map.get(k).filter(|s| s.size_m.0 > 0.0 && s.logical[0] > 0.0)?;
        let x = (x / s.logical[0] - 0.5) * s.size_m.0;
        let l = surface::point(x, (0.5 - y / s.logical[1]) * s.size_m.1, s.curve_radius);
        Some((s.pos + s.rot * l, surface::tangent(s.rot, x, s.curve_radius)))
    }

    /// The border of a rectangle of a panel, px, just in front of it; it bends with the panel.
    pub fn outline(&self, k: &Key, [x, y, w, h]: [f32; 4]) -> Option<crate::agent::laser::Outline> {
        const PIECES: usize = 4;
        let s = self.visible().find(|(on, _)| *on == k)?.1;
        let at = |u: f32, v: f32| {
            let on = self.px_to_world(k, x + w * u, y + h * v)?;
            let across = ((x + w * u) / s.logical[0] - 0.5) * s.size_m.0;
            Some(on + surface::tangent(s.rot, across, s.curve_radius) * Vec3::Z * 0.002)
        };
        let across = |v: f32, back: bool| (0..=PIECES).map(move |i| (if back { PIECES - i } else { i } as f32 / PIECES as f32, v));
        let edge = across(0.0, false).chain(across(1.0, true)).map(|(u, v)| at(u, v)).collect::<Option<Vec<_>>>()?;
        // The sides of a bent panel stand before its middle, and the laser comes from beside it.
        let depth = surface::point(s.size_m.0 * 0.5, 0.0, s.curve_radius).z.abs();
        Some(crate::agent::laser::Outline { middle: at(0.5, 0.5)?, edge, over: s.rot * Vec3::Z * (depth * 1.6) })
    }

    /// A film in place of the image with this id on a panel.
    pub fn film_over(&self, on: Key, display: &DisplayList, id: &str, shown: crate::film::Shown) -> Option<super::film::Screen> {
        let r = display.prims.iter().find_map(|p| if let Primitive::Image(i) = p { (i.id == id).then_some(i.rect) } else { None })?;
        let s = self.map.get(&on).filter(|s| s.logical[0] > 0.0)?;
        let (x, y) = (r.x + r.w * 0.5, r.y + r.h * 0.5);
        let side = (self.px_to_world(&on, x + 1.0, y)? - self.px_to_world(&on, x - 1.0, y)?).normalize_or(s.rot * Vec3::X);
        let up = s.rot * Vec3::Y;
        // Images are fitted into their squares, and so is this.
        let (w, h) = (shown.size.0 as f32, shown.size.1 as f32);
        let size_m = Vec2::new(w, h) * (r.w / w.max(h)) * (s.size_m.0 / s.logical[0]);
        let rot = Quat::from_mat3(&glam::Mat3::from_cols(side, up, side.cross(up)));
        Some(super::film::Screen { on, shown, pos: self.px_to_world(&on, x, y)?, rot, size_m, radius: s.curve_radius, opacity: 1.0 })
    }

    /// Centre of the first visible interactive panel (`--fake-aim` without a stream).
    pub fn first_center(&self) -> Option<Vec3> {
        self.visible().find(|(_, s)| s.interactive).map(|(_, s)| s.pos)
    }

    pub fn mark_all_dirty(&mut self) {
        for s in self.map.values_mut() {
            s.drawn_revision = None;
        }
    }

    pub fn destroy(mut self, d: &ash::Device) {
        self.films.destroy(d);
        for (_, s) in self.map {
            s.chain.destroy(d);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dashboard_anchor_is_curved_by_default_and_movable_panels_can_stay_flat() {
        let pose = crate::xr::math::proto_pose(
            Vec3::new(0.7, 0.12, halcyon_layout::spec::MAIN_AREA_OFFSET.z),
            Quat::IDENTITY,
        );
        let frames = Frames { anchor: Some((Vec3::ZERO, Quat::IDENTITY)), head: None, hands: [None, None] };
        let (curved, tangent, radius) = panel_surface(&Placement::Anchor(pose), &frames, 3.0).unwrap();
        let (flat, flat_rot, flat_radius) = panel_surface(&Placement::AnchorFlat(pose), &frames, 3.0).unwrap();
        assert_eq!(radius, 3.0);
        assert_eq!(flat_radius, 0.0);
        assert_eq!(flat_rot, Quat::IDENTITY);
        assert!(curved.z > flat.z);
        assert!(tangent.abs_diff_eq(Quat::from_rotation_y(-0.7 / 3.0), 1e-6));
        let cylinder_centre = Vec3::new(0.0, curved.y, flat.z + radius);
        assert!((curved.distance(cylinder_centre) - radius).abs() < 1e-6);
        assert_eq!(panel_surface(&Placement::Anchor(pose), &frames, 0.0), Some((flat, flat_rot, 0.0)));
    }

    #[test]
    fn pages_fade_in_once_and_settle() {
        let at = |ms| fade_in(Duration::from_millis(ms));
        assert_eq!(at(0), 0.0);
        assert!(at(40) > 0.5 && at(40) < at(80));
        assert_eq!(at(160), 1.0);
        assert_eq!(at(5000), 1.0);
    }

    fn test_fov() -> openxr::Fovf {
        let half = std::f32::consts::FRAC_PI_4;
        openxr::Fovf { angle_left: -half, angle_right: half, angle_up: half, angle_down: -half }
    }

    #[test]
    fn footprint_tracks_angular_size_and_headset_density() {
        let density = view_px_per_degree(vk::Extent2D { width: 1280, height: 960 }, test_fov());
        assert_eq!(density, [640.0f32.to_radians(), 480.0f32.to_radians()]);
        let logical = [400.0, 400.0];
        let physical = (0.4, 0.4);
        let eye = Vec3::Z * (0.2 / 15.0f32.to_radians().tan());
        let scale = footprint_scale(logical, physical, 0.0, eye, density);
        assert!((scale * logical[0] - density[0] * 30.0 * 1.25).abs() < 1e-4);
        let (w, h) = Renderer::scaled_target_size(logical, scale, PANEL_BORDER);
        assert_eq!((w, h), (423, 423));
        assert!(footprint_scale(logical, physical, 0.0, eye * 2.0, density) < scale);
        let oblique = (Vec3::X + Vec3::Y).normalize() * eye.length();
        assert!(footprint_scale(logical, physical, 0.0, oblique, density) < scale);
        assert!((footprint_scale(logical, physical, 0.0, eye, [density[1], density[0] * 2.0]) - scale * 2.0).abs() < 1e-6);

        // From the cylinder axis, the angle between its horizontal edge rays is arc / radius.
        let radius = eye.length();
        let curved = footprint_scale(logical, physical, radius, eye, density);
        let expected = (physical.0 / radius).to_degrees() * density[0] * PANEL_OVERSAMPLE;
        assert!((curved * logical[0] - expected).abs() < 1e-4);
    }

    #[test]
    fn footprint_clamps_the_longer_axis_and_accounts_for_padding() {
        let logical = [577.3, 100.0];
        let min = Renderer::scaled_target_size(logical, clamp_scale(logical, 0.0), PANEL_BORDER);
        let max = Renderer::scaled_target_size(logical, clamp_scale(logical, f32::INFINITY), PANEL_BORDER);
        assert_eq!(min.0, MIN_PANEL_SPAN + 2 * PANEL_BORDER);
        assert_eq!(max.0, MAX_PANEL_EXTENT);
    }

    #[test]
    fn footprint_retains_the_allocated_scale_until_the_band_and_cooldown_allow_a_resize() {
        for desired in [0.85, 1.15, 1.1, 0.91, 1.0] {
            assert_eq!(retain_scale(1.0, desired, RESIZE_INTERVAL), 1.0);
        }
        let early = RESIZE_INTERVAL - Duration::from_millis(1);
        assert_eq!(retain_scale(1.0, 1.16, early), 1.0);
        assert_eq!(retain_scale(1.0, 0.84, early), 1.0);
        let scale = retain_scale(1.0, 1.16, RESIZE_INTERVAL);
        assert_eq!(scale, 1.16);
        assert_eq!(retain_scale(scale, 1.05, RESIZE_INTERVAL), scale);
        assert_eq!(retain_scale(scale, 0.98, early), scale);
        assert_eq!(retain_scale(scale, 0.98, RESIZE_INTERVAL), 0.98);
    }

    #[test]
    #[ignore = "requires Vulkan and a built dashboard module (HALCYON_DASHBOARD_WASM)"]
    fn dashboard_gpu_cost_under_head_motion() -> Result<()> {
        use crate::bridge::fake::FakeBridge;
        use crate::gfx::icons::Icons;
        use crate::modules::runtime;
        use halcyon_proto::{Event, Init, Update};

        let wasm = std::env::var("HALCYON_DASHBOARD_WASM")?;
        let engine = runtime::make_engine().map_err(|e| anyhow::anyhow!("{e:#}"))?;
        let compiled = runtime::compile(&engine, &std::fs::read(wasm)?).map_err(|e| anyhow::anyhow!("{e:#}"))?;
        let (mut dashboard, _) = runtime::instantiate(&engine, &compiled, &Init::default(), 250).map_err(|e| anyhow::anyhow!("{e:#}"))?;
        let icons = Icons::default();
        let fake = FakeBridge::new((1920, 1080), 1.0, icons.clone())?;
        let input = Update {
            events: vec![Event::BusSignal {
                name: "ItemsChanged".into(),
                body: fake.state.items_text(),
            }],
            ..Default::default()
        };
        let (output, _) = dashboard.update(&input).map_err(|e| anyhow::anyhow!("{e:#}"))?;
        let mut retained = Retained::default();
        assert!(retained.apply(ModuleId(1), true, output.unwrap()).1.is_empty());
        let (key, dock) = retained.panels.first_key_value().unwrap();
        let mut gpu = VkContext::standalone()?;
        let format = vk::Format::R8G8B8A8_SRGB;
        let mut ui = unsafe { UiGfx::new(&gpu, icons) }?;
        let mut panels = ModulePanels::new(format);
        panels.set_views(vk::Extent2D { width: 1280, height: 1280 }, [test_fov(); 2]);
        let factory = Factory::Local;
        let mut frames = Frames {
            anchor: Some((Vec3::new(0.0, 1.6, -1.2), Quat::IDENTITY)),
            head: Some((Vec3::new(0.0, 1.6, 0.0), Quat::IDENTITY)),
            hands: [None, None],
        };
        let (pos, rot) = resolve(&dock.desc.placement, &frames).unwrap();
        let display = &dock.desc.display;
        let baseline_extent = Renderer::target_size(display);
        let mut baseline = Chain::new(
            &factory,
            &gpu,
            format,
            vk::Extent2D {
                width: baseline_extent.0,
                height: baseline_extent.1,
            },
            1,
            true,
        )?;
        let size = (dock.desc.width_m, dock.height_m());
        let mut previous = Vec3::splat(f32::INFINITY);
        let mut baseline_ms = Vec::new();
        let mut extents = Vec::new();
        const FRAMES: usize = 360;
        let start = Instant::now();
        for i in 0..FRAMES {
            let phase = i as f32 * std::f32::consts::TAU / 180.0;
            let head = Vec3::new(0.04 * (2.0 * phase).sin(), 1.6, 0.35 * phase.sin());
            frames.head = Some((head, Quat::IDENTITY));
            if head.distance(previous) > GLASS_REDRAW_M {
                let view = glass_view(pos, rot, size, head);
                baseline.acquire()?;
                let stats = ui.render(display, baseline.image(), baseline.view(), baseline_extent, view, false)?;
                baseline.release()?;
                baseline_ms.push(stats.gpu_ms);
                previous = head;
            }
            let now = start + Duration::from_secs_f64(i as f64 / 90.0);
            panels.sync(&factory, &gpu, &retained, &frames, &mut ui, false, false, true, now)?;
            panels.release()?;
            let extent = panels.map[key].extent;
            if extents.last() != Some(&extent) {
                extents.push(extent);
            }
        }
        let report = |label: &str, samples: &[f32]| {
            let steady = &samples[1..]; // exclude first-use shader and atlas costs
            let mut sorted = steady.to_vec();
            sorted.sort_by(f32::total_cmp);
            eprintln!(
                "{label}: {} draws, {:.3} ms mean, {:.3} ms p95 GPU",
                samples.len(),
                steady.iter().sum::<f32>() / steady.len() as f32,
                sorted[steady.len() * 95 / 100]
            );
        };
        report("Fixed guest scale", &baseline_ms);
        report("Footprint scale", &panels.gpu_ms);
        eprintln!("Fixed extent {baseline_extent:?}; footprint extents {extents:?}");
        eprintln!(
            "{} recreations in {FRAMES} simulated frames at 90 Hz (initial allocation excluded)",
            panels.reallocated - 1
        );
        assert_eq!(panels.reallocated, extents.len());
        assert!((2..=1 + FRAMES / 45).contains(&panels.reallocated));
        baseline.destroy(&gpu.device);
        panels.destroy(&gpu.device);
        drop(ui);
        unsafe { gpu.destroy() };
        Ok(())
    }

    #[test]
    fn the_status_card_is_drawn_over_the_media_bars() {
        // Its middle is farther from the eyes than theirs.
        let mut all = [(depth_group(false, MEDIA[0]), 0.4), (depth_group(true, STATUS_CARD), 1.2), (depth_group(true, STATUS_ROW), 1.3), (depth_group(true, MEDIA[0]), 1.0)];
        all.sort_by(|a, b| far_to_near(*a, *b));
        assert_eq!(all.map(|a| a.1), [1.3, 1.0, 1.2, 0.4], "file objects stay in front");
    }

    #[test]
    fn only_solid_parts_cover() {
        use halcyon_proto::display::{Fill, Image, Radii, Rect, Rgba};
        let at = |x, y, w, h| Rect::new(x, y, w, h);
        let rect = |rect, a| Primitive::Rect { rect, radii: Radii::all(6.0), fill: Fill::Solid(Rgba::new(0, 0, 0, a)), border: None, shadow: None };
        let image = |rect| Primitive::Image(Image { id: "x".into(), rect, tint: None });
        let dl = DisplayList {
            prims: vec![
                rect(at(0.0, 0.0, 300.0, 300.0), 20), // hardly there
                rect(at(10.0, 10.0, 80.0, 40.0), 255),
                rect(at(20.0, 20.0, 20.0, 20.0), 255), // on the one before
                image(at(200.0, 200.0, 50.0, 50.0)), // an icon
                // A wide picture, fitted into a square.
                Primitive::PushClip { rect: at(100.0, 100.0, 100.0, 50.0), radii: Radii::all(4.0) },
                image(at(100.0, 75.0, 100.0, 100.0)),
                Primitive::PopClip,
            ],
            ..DisplayList::new([300.0, 300.0], 1.0)
        };
        assert_eq!(solid(&dl), vec![(at(100.0, 100.0, 100.0, 50.0), 4.0), (at(10.0, 10.0, 80.0, 40.0), 6.0)]);
    }

    #[test]
    fn empty_margins_are_not_painted() {
        use halcyon_proto::display::{Fill, Rect};
        let rect = |x, y, w, h, fill| Primitive::Rect { rect: Rect::new(x, y, w, h), radii: Default::default(), fill, border: None, shadow: None };
        let ink = Fill::Solid(halcyon_proto::Rgba([255; 4]));
        let mut dl = DisplayList::new([400.0, 100.0], 2.0);
        dl.prims.push(rect(0.0, 0.0, 400.0, 100.0, Fill::None));
        dl.prims.push(Primitive::InputRegion(Rect::new(0.0, 0.0, 400.0, 100.0)));
        assert_eq!(painted(&dl).w, 0.0);
        dl.prims.push(rect(50.0, 40.0, 20.0, 10.0, ink.clone()));
        dl.prims.push(rect(300.0, 30.0, 500.0, 10.0, ink));
        assert_eq!(painted(&dl), Rect::new(50.0, 30.0, 350.0, 20.0));
    }

    #[test]
    fn validation() {
        let h = halcyon_ui::Fonts::embedded().table_info().hash;
        let mut dl = DisplayList::new([400.0, 100.0], 2.0);
        assert!(validate(&dl, h).is_ok());
        dl.version = 1;
        assert!(validate(&dl, h).is_err());
        let mut dl = DisplayList::new([400.0, 100.0], 9.0);
        assert!(validate(&dl, h).is_err());
        dl.scale = 2.0;
        dl.prims.push(Primitive::Text(halcyon_proto::display::GlyphRun {
            font: halcyon_proto::display::FontId(0),
            size: 10.0,
            weight: 400,
            origin: [0.0, 0.0],
            color: halcyon_proto::Rgba([255; 4]),
            glyphs: vec![],
        }));
        assert!(validate(&dl, h).is_err(), "text without the font hash");
        dl.font_table_hash = Some(h);
        assert!(validate(&dl, h).is_ok());
    }
}
