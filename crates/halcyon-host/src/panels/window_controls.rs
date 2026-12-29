//! Host-owned controls that follow final window poses, including detached windows in stage space.

use std::collections::{HashMap, HashSet};

use halcyon_layout::border::fade_step;
use halcyon_layout::grab::SIDE_SLOT_GAP;
use halcyon_layout::interact::{ButtonKind, quantize_window_scale};
use halcyon_layout::spec::{WINDOW_SCALE_MAX, WINDOW_SCALE_MIN};
use halcyon_proto::display::{Border, DisplayList, Fill, Image, Primitive, Radii, Rect, Rgba, Shadow};
use halcyon_proto::windows::WindowInstance;
use halcyon_proto::{ModuleId, Output, PanelDesc, PanelId, PanelUpdate, Placement};
use halcyon_ui::Theme;
use glam::{Vec2, Vec3};
use serde_json::Value;

use super::placement::WinPanel;
use super::resize::{self, Frame, GripTarget, Shown};
use crate::modules::retained::Retained;
use crate::xr::math::proto_pose;
use crate::xr::surface;

/// Not the notices' id: both number their panels from 0.
pub const MODULE: ModuleId = ModuleId(u32::MAX - 2);
// Centre a 26 mm rounded corner just outside the corner. Its 48 mm target
// tolerates laser jitter without taking clicks inside the client.
const GRIP_GAP: f32 = 0.006;
const GRIP_HIT: Vec2 = Vec2::splat(0.024);
const SLIDER_HALF: Vec2 = Vec2::new(0.072, 0.014);
const SLIDER_TRAVEL: f32 = 0.064;
/// Centre line of the bar and the slider below a detached window's edge.
const ROW_DROP: f32 = 0.042;
/// The slider's own row, under the bar of a window too narrow for both.
const SECOND_ROW_DROP: f32 = 0.084;
/// Centre line of the bar below a window in a side slot: in the middle of the gap to the next one.
const SIDE_DROP: f32 = SIDE_SLOT_GAP * 0.5;
/// A bar comes up while a laser is this close to its window, and goes once it is farther away than that.
const NEAR: f32 = 0.10;
const FAR: f32 = 0.16;
const BAR_GAP: f32 = 0.012;
/// The least half width of the bar's target.
const BAR_MIN_HALF: f32 = 0.045;
/// The pin button left of a floating window's bar, half size of its target.
const PIN_HALF: f32 = 0.018;
const PIN_GAP: f32 = 0.004;
const IVORY: Rgba = Rgba::new(232, 230, 227, 255);
const AMBER: Rgba = Rgba::new(255, 184, 107, 255);

#[derive(Clone, Copy)]
pub enum Target {
    Resize(GripTarget),
    Scale { index: usize, frame: Frame, x: f32 },
    /// The bar that carries a window: `local` is the point from the window's centre.
    Move { index: usize, local: Vec2, world: Vec3 },
    /// The button that pins a floating window, or lets go of it.
    Pin { index: usize },
}

/// The dashboard's grab bar (`controls.*` in the theme), for the detached windows and those in side
/// slots. Metres.
struct BarStyle {
    size: Vec2,
    hit_half: Vec2,
    idle: Fill,
    lit: Fill,
    shadow: Option<Shadow>,
}

impl BarStyle {
    fn of(theme: &Theme) -> Self {
        let mm = |name| theme.dim(name) / 1000.0;
        BarStyle {
            size: Vec2::new(mm("controls.grab_w"), mm("controls.grab_h")),
            hit_half: Vec2::new(mm("controls.grab_hit_w"), mm("controls.h")) * 0.5,
            idle: theme.fill("sheet.window_bar"),
            lit: theme.fill("accent"),
            shadow: theme.shadow("float"),
        }
    }

    /// The bar's target half width and the slider's drop, for a window `half_w` wide each side:
    /// the bar shrinks beside the slider, and a window too narrow for that gets two rows.
    fn fit(&self, half_w: f32) -> (f32, f32) {
        let beside = half_w - 2.0 * SLIDER_HALF.x - BAR_GAP;
        if beside >= BAR_MIN_HALF {
            (self.hit_half.x.min(beside), ROW_DROP)
        } else {
            (self.alone(half_w), SECOND_ROW_DROP)
        }
    }

    /// Its half width with no slider beside it: clear of the resize grip at the corner.
    fn alone(&self, half_w: f32) -> f32 {
        let room = half_w + GRIP_GAP - GRIP_HIT.x;
        self.hit_half.x.min(room).max(BAR_MIN_HALF)
    }

    fn display(&self, half: Vec2, highlight: bool, level: f32) -> ([f32; 2], Vec<Primitive>) {
        let panel = half * 2000.0;
        let margin = self.hit_half.x * 2.0 - self.size.x;
        let size = Vec2::new(half.x * 2.0 - margin, self.size.y) * 1000.0;
        let at = (panel - size) * 0.5;
        let bar = Primitive::Rect {
            rect: Rect::new(at.x, at.y, size.x, size.y),
            radii: Radii::all(size.y / 2.0),
            fill: faded(if highlight { &self.lit } else { &self.idle }, level),
            border: None,
            shadow: self.shadow.map(|s| Shadow { color: s.color.with_alpha(level), ..s }),
        };
        (panel.to_array(), vec![bar])
    }
}

fn faded(fill: &Fill, level: f32) -> Fill {
    let mut fill = fill.clone();
    match &mut fill {
        Fill::None => {}
        Fill::Solid(c) => *c = c.with_alpha(level),
        Fill::Linear { stops, .. } | Fill::Radial { stops, .. } => stops.iter_mut().for_each(|s| s.color = s.color.with_alpha(level)),
    }
    fill
}

impl Default for BarStyle {
    fn default() -> Self {
        Self::of(&Theme::default())
    }
}

#[derive(Clone, Copy)]
struct Control {
    index: usize,
    frame: Frame,
    kind: Kind,
}

#[derive(Clone, Copy)]
enum Kind {
    Grip { preview: bool },
    Slider { value: f32 },
    /// Centre in the window's plane, half size of the target.
    Bar { centre: Vec2, half: Vec2 },
    Pin { on: bool },
}

impl Control {
    fn half(self) -> Vec2 {
        match self.kind {
            Kind::Grip { .. } => GRIP_HIT,
            Kind::Slider { .. } => SLIDER_HALF,
            Kind::Bar { half, .. } => half,
            Kind::Pin { .. } => Vec2::splat(PIN_HALF),
        }
    }

    /// The bar and the pin come and go with the laser.
    fn fades(self) -> bool {
        matches!(self.kind, Kind::Bar { .. } | Kind::Pin { .. })
    }

    /// `level`: how far a bar or pin has come up.
    fn display(self, highlight: bool, bar: &BarStyle, level: f32) -> PanelDesc {
        let (size, rotation, prims) = match self.kind {
            Kind::Grip { .. } => {
                let color = if highlight { Rgba::new(168, 216, 255, 255) } else { IVORY };
                ([32.0, 32.0], self.frame.rot, corner_mark(color))
            }
            Kind::Bar { half, .. } => {
                let (size, prims) = bar.display(half, highlight, level);
                (size, self.frame.rot, prims)
            }
            Kind::Pin { on } => {
                let side = PIN_HALF * 2000.0;
                ([side, side], self.frame.rot, pin_mark(on, highlight, level))
            }
            Kind::Slider { value } => {
                let fraction = (value - WINDOW_SCALE_MIN) / (WINDOW_SCALE_MAX - WINDOW_SCALE_MIN);
                let middle = SLIDER_HALF.x * 1000.0;
                let travel = SLIDER_TRAVEL * 1000.0;
                let x = middle - travel + 2.0 * travel * fraction;
                (
                    [middle * 2.0, SLIDER_HALF.y * 2000.0],
                    self.frame.rot,
                    vec![
                        shape(middle - travel, 12.0, 2.0 * travel, 4.0, Rgba::new(170, 174, 180, 200)),
                        shape(middle - travel, 12.0, x - (middle - travel), 4.0, AMBER),
                        shape(x - 6.0, 8.0, 12.0, 12.0, if highlight { AMBER } else { IVORY }),
                    ],
                )
            }
        };
        let mut display = DisplayList::new(size, 2.0);
        display.prims = prims;
        PanelDesc {
            width_m: size[0] / 1000.0,
            placement: Placement::Stage(proto_pose(self.frame.pos, rotation)),
            display,
            // Pick in this frame against the current windows, instead of using the retained hit map.
            interactive: false,
            accepts: Vec::new(),
        }
    }
}

/// The resize grip: a rounded corner that follows the window's, as one stroke.
fn corner_mark(color: Rgba) -> Vec<Primitive> {
    const CENTRE: f32 = 13.0;
    const RADIUS: f32 = 14.0;
    const STEPS: usize = 10;
    let mut points = vec![[CENTRE + RADIUS, 5.0]];
    points.extend((0..=STEPS).map(|i| {
        let (sin, cos) = (i as f32 / STEPS as f32 * std::f32::consts::FRAC_PI_2).sin_cos();
        [CENTRE + RADIUS * cos, CENTRE + RADIUS * sin]
    }));
    points.push([5.0, CENTRE + RADIUS]);
    points.windows(2).map(|p| Primitive::Line { from: p[0], to: p[1], width: 4.0, color }).collect()
}

/// A drawing pin in a disc: upright and amber once it holds the window, else leaning.
fn pin_mark(on: bool, highlight: bool, level: f32) -> Vec<Primitive> {
    let centre = Vec2::splat(PIN_HALF * 1000.0);
    let color = if on || highlight { AMBER } else { IVORY }.with_alpha(level);
    let turn = Vec2::from_angle(if on { 0.0 } else { std::f32::consts::FRAC_PI_4 });
    let line = |from: [f32; 2], to: [f32; 2], width| {
        let at = |p: [f32; 2]| (centre + turn.rotate(Vec2::from_array(p))).to_array();
        Primitive::Line { from: at(from), to: at(to), width, color }
    };
    let edge = if highlight { AMBER } else { Rgba::new(180, 184, 190, 100) };
    vec![
        Primitive::Rect {
            rect: Rect::new(centre.x - 14.0, centre.y - 14.0, 28.0, 28.0),
            radii: Radii::all(14.0),
            fill: Fill::Solid(Rgba::new(29, 31, 38, 210).with_alpha(level)),
            border: Some(Border { width: 1.2, color: edge.with_alpha(level) }),
            shadow: None,
        },
        line([-4.0, -7.5], [4.0, -7.5], 2.4),
        line([0.0, -7.0], [0.0, 0.0], 5.0),
        line([-5.5, 1.0], [5.5, 1.0], 2.4),
        line([0.0, 1.0], [0.0, 8.5], 1.8),
    ]
}

fn shape(x: f32, y: f32, w: f32, h: f32, color: Rgba) -> Primitive {
    Primitive::Rect {
        rect: Rect::new(x, y, w, h),
        radii: Radii::all(h / 2.0),
        fill: Fill::Solid(color),
        border: None,
        shadow: None,
    }
}

#[derive(Clone, Copy)]
struct Scale {
    initial_mpp: f32,
    value: f32,
}

struct Drag {
    hand: usize,
    window: String,
    frame: Frame,
}

#[derive(Default)]
pub struct WindowControls {
    scales: HashMap<String, Scale>,
    monitor_scale: Option<f32>,
    drag: Option<Drag>,
    panel_count: usize,
    bar: BarStyle,
    /// How far the bar of each window has come up, 0 to 1; those of the others can't be seen.
    levels: HashMap<String, f32>,
    /// The window in the main slot: the module draws its bar.
    main: Option<String>,
    /// The floating windows that stay when the dashboard is hidden.
    pinned: HashSet<String>,
}

impl WindowControls {
    /// The theme the modules got (empty = the built-in one). A broken one changes nothing.
    pub fn set_theme(&mut self, toml: &str) {
        match Theme::default().parse_over(toml) {
            Ok(theme) => self.bar = BarStyle::of(&theme),
            Err(e) => log::warn!("[ui] theme rejected for the window bars: {e}"),
        }
    }

    pub fn set_main(&mut self, window: Option<&str>) {
        if self.main.as_deref() != window {
            self.main = window.map(Into::into);
        }
    }

    /// Where the bar of a floating window is, or the pin beside it.
    pub fn grab_at(&self, panel: &WinPanel, pin: bool) -> Vec3 {
        let bar = Vec2::new(0.0, -panel.size.1 * 0.5 - ROW_DROP);
        let aside = if pin { self.bar.fit(panel.size.0 * 0.5).0 + PIN_GAP + PIN_HALF } else { 0.0 };
        frame_at(panel, bar - Vec2::X * aside).pos
    }

    /// Pins a window, or lets go of it; whether it is pinned now.
    pub fn toggle_pin(&mut self, window: &str) -> bool {
        let on = !self.pinned.remove(window);
        if on {
            self.pinned.insert(window.into());
        }
        on
    }

    pub fn any_pinned(&self) -> bool {
        !self.pinned.is_empty()
    }

    /// Whether `panel` stays when the dashboard is hidden: a pinned window that floats, or one of its menus.
    pub fn stays(&self, panel: &WinPanel) -> bool {
        panel.instance == WindowInstance::Detached && self.pinned.contains(panel.popup_of.as_ref().unwrap_or(&panel.window))
    }

    /// A window that no longer floats, or is gone, is not pinned any more.
    pub fn forget_pins(&mut self, layout: &Value) {
        let Some(floating) = layout["pinned"].as_array().filter(|_| layout["ready"].as_bool() == Some(true)) else { return };
        self.pinned.retain(|window| floating.iter().any(|w| w["id"].as_str() == Some(window) && w["mode"].as_str() == Some("detached")));
    }

    /// Each frame: the bars of the windows a laser is on or close to come up, the others go.
    /// `carried`: the window each hand holds by its bar.
    pub fn fade(&mut self, panels: &[WinPanel], rays: [Option<(Vec3, Vec3)>; 2], carried: [Option<&str>; 2], dt: f32) {
        let mut levels = HashMap::new();
        for p in panels.iter().filter(|p| super::buttons::eligible(p)) {
            let was = self.levels.get(&p.window).copied().unwrap_or(0.0);
            let reach = Vec2::new(p.size.0, p.size.1) * 0.5 + if was > 0.0 { FAR } else { NEAR };
            let near = |(origin, dir): (Vec3, Vec3)| {
                let inverse = p.rot.inverse();
                surface::ray_hit(inverse * (origin - p.pos), inverse * dir, p.curve_radius).is_some_and(|(_, x, y)| x.abs() <= reach.x && y.abs() <= reach.y)
            };
            let on = carried.contains(&Some(p.window.as_str())) || rays.into_iter().flatten().any(near);
            let level = fade_step(was, on, dt);
            if level > 0.0 {
                levels.insert(p.window.clone(), level);
            }
        }
        self.levels = levels;
    }

    /// Detached copies keep their physical size when the number of logical
    /// pixels in their source changes with the Wayland scale.
    pub fn set_monitor_scale(&mut self, scale: f32) {
        if let Some(previous) = self.monitor_scale.replace(scale) {
            for detached in self.scales.values_mut() {
                detached.initial_mpp *= scale / previous;
            }
        }
    }


    /// A detached window starts at the size it came out of the dashboard at. Track its
    /// metres per pixel independently from subsequent changes to the dashboard scale.
    pub fn apply_scales(&mut self, panels: &mut [WinPanel]) {
        let mut transforms = HashMap::new();
        for p in panels
            .iter_mut()
            .filter(|p| p.instance == WindowInstance::Detached && p.popup_of.is_none())
        {
            let mpp = p.mpp();
            let scale = self.scales.entry(p.window.clone()).or_insert(Scale {
                initial_mpp: mpp,
                value: 1.0,
            });
            let factor = scale.initial_mpp * scale.value / mpp;
            transforms.insert(p.window.clone(), (p.pos, p.normal(), factor));
            scale_panel(p, factor);
        }
        for p in panels.iter_mut().filter(|p| p.instance == WindowInstance::Detached) {
            let Some((origin, normal, factor)) = p.popup_of.as_ref().and_then(|parent| transforms.get(parent)) else {
                continue;
            };
            let depth = (p.pos - origin).dot(*normal) * *normal;
            p.pos = *origin + depth + (p.pos - origin - depth) * *factor;
            scale_panel(p, *factor);
        }
    }

    pub fn dragging_hand(&self) -> Option<usize> {
        self.drag.as_ref().map(|drag| drag.hand)
    }

    pub fn start(&mut self, hand: usize, panel: &WinPanel, frame: Frame, x: f32) -> bool {
        if self.drag.is_some() {
            return false;
        }
        self.drag = Some(Drag {
            hand,
            window: panel.window.clone(),
            frame,
        });
        self.set_scale(x);
        true
    }

    fn set_scale(&mut self, x: f32) {
        if let Some(scale) = self.drag.as_ref().and_then(|drag| self.scales.get_mut(&drag.window)) {
            let t = ((x + SLIDER_TRAVEL) / (2.0 * SLIDER_TRAVEL)).clamp(0.0, 1.0);
            scale.value = quantize_window_scale(WINDOW_SCALE_MIN + t * (WINDOW_SCALE_MAX - WINDOW_SCALE_MIN));
        }
    }

    pub fn update_drag(&mut self, ray: Option<(Vec3, Vec3)>) {
        if let Some(xy) = self.drag.as_ref().and_then(|drag| {
            let (origin, dir) = ray?;
            drag.frame.laser(origin, dir)
        }) {
            self.set_scale(xy.x);
        }
    }

    pub fn release(&mut self) {
        self.drag = None;
    }

    fn controls(&self, panels: &[WinPanel], layout: &Value, preview: Option<&Shown>) -> Vec<Control> {
        let mut controls = Vec::new();
        for (index, panel) in panels
            .iter()
            .enumerate()
            .filter(|(_, p)| super::buttons::eligible(p) && p.interactive)
        {
            let half = Vec2::new(panel.size.0, panel.size.1) * 0.5;
            if resize::limits_in_layout(layout, &panel.window).is_some() {
                let (corner, previewing) = match preview.filter(|shown| shown.key == panel.key) {
                    Some(shown) => (shown.preview.size_m * Vec2::new(0.5, -0.5), true),
                    None => (Vec2::new(half.x, -half.y), false),
                };
                let grip = corner + Vec2::new(GRIP_GAP, -GRIP_GAP);
                controls.push(Control {
                    index,
                    frame: frame_at(panel, grip),
                    kind: Kind::Grip { preview: previewing },
                });
            }
            let (bar_half, slider_drop) = self.bar.fit(half.x);
            let bar = match panel.instance {
                WindowInstance::Detached => Some((ROW_DROP, bar_half)),
                WindowInstance::Tile if self.main.as_ref() != Some(&panel.window) => Some((SIDE_DROP, self.bar.alone(half.x))),
                _ => None,
            };
            if let Some((drop, bar_half)) = bar {
                let centre = Vec2::new(0.0, -half.y - drop);
                controls.push(Control {
                    index,
                    frame: frame_at(panel, centre),
                    kind: Kind::Bar { centre, half: Vec2::new(bar_half, self.bar.hit_half.y) },
                });
                if panel.instance == WindowInstance::Detached {
                    controls.push(Control {
                        index,
                        // Left of the bar: the slider and the resize grip are on the right.
                        frame: frame_at(panel, centre - Vec2::X * (bar_half + PIN_GAP + PIN_HALF)),
                        kind: Kind::Pin { on: self.pinned.contains(&panel.window) },
                    });
                }
            }
            if panel.instance == WindowInstance::Detached
                && let Some(scale) = self.scales.get(&panel.window)
            {
                let frame = self
                    .drag
                    .as_ref()
                    .filter(|d| d.window == panel.window)
                    .map(|d| d.frame)
                    .unwrap_or_else(|| frame_at(panel, Vec2::new(half.x - SLIDER_HALF.x, -half.y - slider_drop)));
                controls.push(Control {
                    index,
                    frame,
                    kind: Kind::Slider { value: scale.value },
                });
            }
        }
        controls
    }

    pub fn pick(
        &self,
        panels: &[WinPanel],
        layout: &Value,
        preview: Option<&Shown>,
        origin: Vec3,
        dir: Vec3,
    ) -> Option<(f32, Target)> {
        self.controls(panels, layout, preview)
            .into_iter()
            .filter_map(|control| {
                let inverse = control.frame.rot.inverse();
                let (t, x, y) = surface::ray_hit(inverse * (origin - control.frame.pos), inverse * dir, 0.0)?;
                if !(control.half().cmpge(Vec2::new(x.abs(), y.abs())).all()) {
                    return None;
                }
                let panel = &panels[control.index];
                let target = match control.kind {
                    Kind::Grip { preview: true } => return None,
                    Kind::Grip { preview: false } => {
                        let local = Frame::of(panel).laser(origin, dir)?;
                        if local.x < panel.size.0 * 0.5 && local.y > -panel.size.1 * 0.5 {
                            return None;
                        }
                        Target::Resize(GripTarget {
                            index: control.index,
                            local,
                            limits: resize::limits_in_layout(layout, &panel.window)?,
                        })
                    }
                    Kind::Slider { .. } => Target::Scale {
                        index: control.index,
                        frame: control.frame,
                        x,
                    },
                    Kind::Bar { centre, .. } => Target::Move {
                        index: control.index,
                        local: centre + Vec2::new(x, y),
                        world: origin + dir * t,
                    },
                    Kind::Pin { .. } => Target::Pin { index: control.index },
                };
                Some((t, target))
            })
            .min_by(|a, b| a.0.total_cmp(&b.0))
    }

    /// `carried`: the window each hand holds by its bar.
    pub fn sync(
        &mut self,
        retained: &mut Retained,
        panels: &[WinPanel],
        layout: &Value,
        preview: Option<&Shown>,
        hover: [Option<Target>; 2],
        carried: [Option<&str>; 2],
        overlay_buttons: Option<&super::buttons::Buttons>,
    ) -> Vec<u64> {
        // The predicted row can temporarily replace a detached panel during a drop preview.
        // Keep its slider state until the extension no longer reports the window.
        if layout.is_object() {
            self.scales.retain(|window, _| {
                ["tiles", "pinned"]
                    .iter()
                    .filter_map(|key| layout[*key].as_array())
                    .flatten()
                    .any(|item| item["id"].as_str() == Some(window))
            });
        }
        let mut descs = Vec::new();
        // The bars and pins come and go, so they are last: the others keep their panels.
        let mut controls = self.controls(panels, layout, preview);
        controls.sort_by_key(|c| c.fades());
        for control in controls {
            let panel = &panels[control.index];
            let level = if control.fades() { self.levels.get(&panel.window).copied().unwrap_or(0.0) } else { 1.0 };
            if level <= 0.0 {
                continue;
            }
            let highlight = match control.kind {
                Kind::Grip { preview } => {
                    preview
                        || hover
                            .iter()
                            .any(|hit| matches!(hit, Some(Target::Resize(t)) if t.index == control.index))
                }
                Kind::Bar { .. } => {
                    carried.contains(&Some(panel.window.as_str()))
                        || hover
                            .iter()
                            .any(|hit| matches!(hit, Some(Target::Move { index, .. }) if *index == control.index))
                }
                Kind::Pin { .. } => hover
                    .iter()
                    .any(|hit| matches!(hit, Some(Target::Pin { index }) if *index == control.index)),
                Kind::Slider { .. } => {
                    self.drag.as_ref().is_some_and(|d| d.window == panel.window)
                        || hover
                            .iter()
                            .any(|hit| matches!(hit, Some(Target::Scale { index, .. }) if *index == control.index))
                }
            };
            descs.push((super::windows::family_of(panel), control.display(highlight, &self.bar, level)));
        }
        if let Some(buttons) = overlay_buttons {
            for (panel, button, alpha, hover) in buttons.visible(panels) {
                let frame = frame_at(panel, button.center);
                descs.push((
                    super::windows::family_of(panel),
                    button_panel(frame, button.kind, alpha, hover),
                ));
            }
        }

        let mut out = Output::default();
        let mut families = Vec::with_capacity(descs.len());
        for (id, (family, desc)) in descs.into_iter().enumerate() {
            families.push(family);
            out.panels.push(PanelUpdate::Set {
                id: PanelId(id as u32),
                desc,
            });
        }
        for id in families.len()..self.panel_count {
            out.panels.push(PanelUpdate::Remove { id: PanelId(id as u32) });
        }
        retained.apply(MODULE, false, out);
        self.panel_count = families.len();
        families
    }
}

fn frame_at(panel: &WinPanel, local: Vec2) -> Frame {
    let (pos, rot) = super::buttons::pose(panel, local);
    Frame {
        pos: pos + rot * Vec3::Z * 0.001,
        rot,
        curve_radius: 0.0,
    }
}

fn scale_panel(panel: &mut WinPanel, factor: f32) {
    panel.size.0 *= factor;
    panel.size.1 *= factor;
    panel.radius_m *= factor;
}

/// SteamVR submits the buttons as quads because it has no projection layer.
fn button_panel(frame: Frame, kind: ButtonKind, alpha: f32, hover: bool) -> PanelDesc {
    let fade = |color: Rgba| {
        let [r, g, b, a] = color.0;
        Rgba::new(r, g, b, (a as f32 * alpha).round() as u8)
    };
    let icon = match kind {
        ButtonKind::Close => "icon:close",
        ButtonKind::Link => "file:link",
        _ => "icon:minimize",
    };
    let mut display = DisplayList::new([36.0, 36.0], 2.0);
    display.prims = vec![
        Primitive::Rect {
            rect: Rect::new(2.0, 2.0, 32.0, 32.0),
            radii: Radii::all(16.0),
            fill: Fill::Solid(fade(Rgba::new(29, 31, 38, 210))),
            border: Some(Border {
                width: 1.2,
                color: fade(if hover { AMBER } else { Rgba::new(180, 184, 190, 100) }),
            }),
            shadow: None,
        },
        Primitive::Image(Image {
            id: icon.into(),
            rect: Rect::new(8.0, 8.0, 20.0, 20.0),
            tint: Some(fade(if hover { AMBER } else { IVORY })),
        }),
    ];
    PanelDesc {
        width_m: 0.036,
        placement: Placement::Stage(proto_pose(frame.pos, frame.rot)),
        display,
        interactive: false,
        accepts: Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use glam::Quat;

    fn panel(window: &str, instance: WindowInstance) -> WinPanel {
        WinPanel {
            key: window.into(),
            window: window.into(),
            popup_of: None,
            instance,
            pos: Vec3::NEG_Z,
            rot: Quat::IDENTITY,
            size: (1.0, 0.6),
            source: [0.0, 0.0, 1000.0, 600.0],
            radius_m: 0.01,
            curve_radius: 0.0,
            interactive: true,
        }
    }

    #[test]
    fn only_the_bottom_right_grip_can_start_a_resize() {
        let controls = WindowControls::default();
        let windows = [panel("test", WindowInstance::Tile)];
        let layout = serde_json::json!({
            "tiles": [{"id": "test", "limits": {"min": [300, 200], "max": [1500, 1000]}}]
        });
        let pick = |x, y, layout| controls.pick(&windows, layout, None, Vec3::new(x, y, 0.0), Vec3::NEG_Z);
        let x = 0.5 + GRIP_GAP;
        let y = 0.3 + GRIP_GAP;
        assert!(matches!(pick(x, -y, &layout), Some((_, Target::Resize(_)))));
        for (x, y) in [(x, y), (-x, y), (-x, -y), (x, 0.0), (0.0, -y), (0.0, y), (0.0, 0.0)] {
            assert!(pick(x, y, &layout).is_none());
        }
        assert!(pick(x, -y, &Value::Null).is_none());
        assert!(pick(0.49, -0.29, &layout).is_none());
        for (dx, dy) in [(-0.016, -0.012), (0.012, 0.016), (0.021, -0.021)] {
            assert!(matches!(pick(x + dx, -y + dy, &layout), Some((_, Target::Resize(_)))));
        }
    }

    #[test]
    fn angled_grip_uses_the_curved_panel_for_pick_and_drag() {
        let mut window = panel("test", WindowInstance::Tile);
        window.curve_radius = 3.0;
        window.rot = Quat::from_rotation_y(-0.55);
        let layout = serde_json::json!({
            "tiles": [{"id": "test", "limits": {"min": [320, 200], "max": [2000, 1200]}}]
        });
        let origin = Vec3::ZERO;
        let ray = |x, y| (window.pos + window.rot * surface::point(x, y, window.curve_radius) - origin).normalize();
        let controls = WindowControls::default();
        let hit = controls.pick(std::slice::from_ref(&window), &layout, None, origin, ray(0.517, -0.317));
        let Some((_, Target::Resize(target))) = hit else { panic!("missed the angle") };
        let mut resizer = resize::Resizer::default();
        assert!(resizer.start(0.0, 1, resize::Source::Trigger, &window, &target));
        resizer.laser(resizer.laser_in_frame(origin, ray(0.617, -0.367)));
        // The corner is drawn towards (0.6, -0.35), at the same area.
        assert_eq!(resizer.shown().unwrap().preview.size_px, Vec2::new(1014.0, 592.0));
    }

    #[test]
    fn one_detached_slider_changes_only_its_window_and_popup() {
        let mut controls = WindowControls::default();
        let first = panel("first", WindowInstance::Detached);
        let second = panel("second", WindowInstance::Detached);
        let mut popup = panel("menu", WindowInstance::Detached);
        popup.popup_of = Some("first".into());
        popup.pos += Vec3::new(0.2, -0.1, 0.01);
        let mut windows = [first.clone(), second.clone(), popup.clone()];
        controls.apply_scales(&mut windows);
        let slider = *controls.controls(&windows, &Value::Null, None).iter().find(|c| matches!(c.kind, Kind::Slider { .. })).unwrap();
        assert!(controls.start(0, &first, slider.frame, SLIDER_TRAVEL));
        controls.release();
        controls.apply_scales(std::slice::from_mut(&mut windows[1]));

        // The global scale changes too. Both detached windows keep their independent scale.
        for p in &mut windows {
            scale_panel(p, 0.5);
        }
        windows[2].pos = first.pos + Vec3::new(0.1, -0.05, 0.01);
        controls.apply_scales(&mut windows);
        assert!((windows[0].size.0 - 1.6).abs() < 1e-6);
        assert_eq!(windows[1].size, second.size);
        assert!((windows[2].size.0 - 1.6).abs() < 1e-6);
        assert!(windows[2].pos.abs_diff_eq(first.pos + Vec3::new(0.32, -0.16, 0.01), 1e-6));
    }

    #[test]
    fn floating_windows_and_those_in_side_slots_have_a_bar() {
        let mut controls = WindowControls::default();
        controls.set_main(Some("main"));
        let y = -0.3 - ROW_DROP;
        let pick = |p: WinPanel| controls.pick(&[p], &Value::Null, None, Vec3::new(0.1, y, 0.0), Vec3::NEG_Z);
        let Some((_, Target::Move { index: 0, local, world })) = pick(panel("a", WindowInstance::Detached)) else { panic!("no bar") };
        assert!(local.abs_diff_eq(Vec2::new(0.1, y), 1e-5));
        assert!(world.abs_diff_eq(Vec3::new(0.1, y, -1.0), 2e-3));
        let at_side = |p| controls.pick(&[p], &Value::Null, None, Vec3::new(0.1, -0.3 - SIDE_DROP, 0.0), Vec3::NEG_Z);
        assert!(matches!(at_side(panel("a", WindowInstance::Tile)), Some((_, Target::Move { .. }))));
        assert!(at_side(panel("main", WindowInstance::Tile)).is_none(), "the module draws that one");
        for instance in [WindowInstance::DockedLeft, WindowInstance::DockedRight] {
            assert!(pick(panel("a", instance)).is_none());
        }
        // It stays in the gap to the window below.
        assert!(SIDE_DROP + controls.bar.hit_half.y <= SIDE_SLOT_GAP && SIDE_DROP >= controls.bar.hit_half.y);
        let mut popup = panel("menu", WindowInstance::Detached);
        popup.popup_of = Some("a".into());
        assert!(pick(popup).is_none());
    }

    #[test]
    fn a_bar_fades_once_the_laser_is_away_from_its_window() {
        for instance in [WindowInstance::Tile, WindowInstance::Detached] {
            let mut controls = WindowControls::default();
            let windows = [panel("a", instance)];
            controls.apply_scales(&mut windows.clone());
            let at = |x: f32| [None, Some((Vec3::new(x, 0.0, 0.0), Vec3::NEG_Z))];
            let bars = |c: &mut WindowControls| {
                let mut retained = Retained::default();
                c.sync(&mut retained, &windows, &Value::Null, None, [None; 2], [None; 2], None).len()
            };
            let without = bars(&mut controls);
            // Not yet close enough, then close enough.
            controls.fade(&windows, at(0.5 + NEAR + 0.01), [None; 2], 1.0);
            assert_eq!(bars(&mut controls), without);
            controls.fade(&windows, at(0.5 + NEAR - 0.01), [None; 2], 0.05);
            assert!((0.1..0.9).contains(&controls.levels["a"]), "it comes up little by little");
            controls.fade(&windows, at(0.0), [None; 2], 1.0);
            // A floating window has a pin beside it.
            let shown = if instance == WindowInstance::Detached { 2 } else { 1 };
            assert_eq!((controls.levels["a"], bars(&mut controls)), (1.0, without + shown));
            // A little farther away it stays, so it doesn't flicker at the edge.
            controls.fade(&windows, at(0.5 + FAR - 0.01), [None; 2], 1.0);
            assert_eq!(controls.levels["a"], 1.0);
            controls.fade(&windows, at(0.5 + FAR + 0.01), [Some("a"), None], 1.0);
            assert_eq!(controls.levels["a"], 1.0, "held");
            controls.fade(&windows, at(0.5 + FAR + 0.01), [None; 2], 0.05);
            assert!((0.1..0.9).contains(&controls.levels["a"]));
            controls.fade(&windows, [None; 2], [None; 2], 1.0);
            assert_eq!(bars(&mut controls), without);
        }
    }

    #[test]
    fn the_bar_and_slider_never_overlap() {
        let layout = serde_json::json!({"pinned": [{"id": "a", "limits": {"min": [100, 100], "max": [3000, 2000]}}]});
        for cm in 13..200 {
            let mut controls = WindowControls::default();
            let mut window = panel("a", WindowInstance::Detached);
            window.size.0 = cm as f32 / 100.0;
            controls.apply_scales(std::slice::from_mut(&mut window));
            let all = controls.controls(std::slice::from_ref(&window), &layout, None);
            let bar = all.iter().find(|c| matches!(c.kind, Kind::Bar { .. })).unwrap();
            assert!(bar.half().x >= BAR_MIN_HALF);
            let pin = all.iter().find(|c| matches!(c.kind, Kind::Pin { .. })).unwrap();
            for this in [bar, pin] {
                for other in all.iter().filter(|c| std::mem::discriminant(&c.kind) != std::mem::discriminant(&this.kind)) {
                    let apart = (this.frame.pos - other.frame.pos).truncate().abs() - this.half() - other.half();
                    assert!(apart.max_element() > -1e-4, "{cm} cm: {apart}");
                }
            }
        }
    }

    #[test]
    fn only_a_pinned_floating_window_and_its_menus_stay() {
        let mut controls = WindowControls::default();
        let (a, b) = (panel("a", WindowInstance::Detached), panel("b", WindowInstance::Detached));
        let mut menu = panel("menu", WindowInstance::Detached);
        menu.popup_of = Some("a".into());
        let half = controls.bar.fit(0.5).0;
        let at = Vec3::new(-half - PIN_GAP - PIN_HALF, -0.3 - ROW_DROP, 0.0);
        let pick = |c: &WindowControls, p: WinPanel| c.pick(&[p], &Value::Null, None, at, Vec3::NEG_Z);
        assert!(matches!(pick(&controls, a.clone()), Some((_, Target::Pin { index: 0 }))));
        assert!(!matches!(pick(&controls, panel("a", WindowInstance::Tile)), Some((_, Target::Pin { .. }))));
        assert!(controls.toggle_pin("a") && controls.any_pinned());
        assert_eq!([&a, &b, &menu].map(|p| controls.stays(p)), [true, false, true]);
        assert!(!controls.stays(&panel("a", WindowInstance::Tile)), "back in a slot");
        // Nothing is known while the desktop rearranges itself.
        controls.forget_pins(&serde_json::json!({"ready": false, "pinned": []}));
        controls.forget_pins(&serde_json::json!({"ready": true, "pinned": [{"id": "a", "mode": "detached"}]}));
        assert!(controls.any_pinned());
        controls.forget_pins(&serde_json::json!({"ready": true, "pinned": [{"id": "a", "mode": "left"}]}));
        assert!(!controls.any_pinned());
        assert!(controls.toggle_pin("a") && !controls.toggle_pin("a"));
    }

    #[test]
    fn the_bar_follows_the_theme() {
        let mut controls = WindowControls::default();
        let theme = Theme::default();
        assert_eq!(controls.bar.size.x, theme.dim("controls.grab_w") / 1000.0);
        controls.set_theme("[dims]\ncontrols.grab_w = 100\n");
        assert_eq!(controls.bar.size.x, 0.1);
        controls.set_theme("not a theme");
        assert_eq!(controls.bar.size.x, 0.1);
    }
}
