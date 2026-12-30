use serde::{Deserialize, Serialize};
use halcyon_layout::interact::quantize_window_scale;
use halcyon_layout::spec::{WINDOW_SCALE_DEFAULT, WINDOW_SCALE_MAX, WINDOW_SCALE_MIN, WINDOW_SCALE_STEP};
use halcyon_proto::{Button, Hand, Output, PanelDesc, PanelId, PanelUpdate, Placement, PointerKind, Pose};
use halcyon_ui::{AlignItemsReexport as Align, Div, Fonts, Id, PanelSize, Theme, Ui};

pub const SCALE_KEY: &str = "halcyon_window_scale";
const SAVE_DELAY_NS: u64 = 1_000_000_000;

#[derive(Clone, Serialize, Deserialize)]
pub struct Scale {
    pub value: f32,
    submitted: f32,
    save_at: Option<u64>,
    edited: bool,
}

impl Default for Scale {
    fn default() -> Self {
        Self {
            value: WINDOW_SCALE_DEFAULT,
            submitted: WINDOW_SCALE_DEFAULT,
            save_at: None,
            edited: false,
        }
    }
}

impl Scale {
    pub fn load(&mut self, body: &str) -> bool {
        let Ok(value) = serde_json::from_str::<f32>(body) else { return false };
        if self.edited || !value.is_finite() {
            return false;
        }
        let value = quantize_window_scale(value);
        self.submitted = value;
        self.change(value)
    }

    pub fn change(&mut self, value: f32) -> bool {
        let value = quantize_window_scale(value);
        if value == self.value {
            return false;
        }
        self.value = value;
        true
    }

    pub fn release(&mut self, now: u64) {
        self.save_at = (self.value != self.submitted).then(|| now.saturating_add(SAVE_DELAY_NS));
    }

    pub fn drag(&mut self, value: f32) -> bool {
        let changed = self.change(value);
        self.edited |= changed;
        changed
    }

    pub fn save_due(&mut self, now: u64) -> bool {
        if self.save_at.is_some_and(|deadline| now >= deadline) {
            self.save_at = None;
            self.submitted = self.value;
            return true;
        }
        false
    }
}

/// The window controls under the main window the grab bar (the mover:
/// hold the trigger on it to swing the whole dashboard around the head) and, right of
/// centre, the window size slider. While a window is docked in the main slot, the right end of the
/// grab bar is a short bar of its own, which pulls that window out, and right of it are the signs that
/// minimize and close it. They float with no backing panel.
pub const PANEL: PanelId = PanelId(5);
const MM: f32 = 0.001;
/// Gap between the main window's bottom and the controls, metres.
pub const GAP_M: f32 = 0.012;
/// Room kept free at the window's corner for its resize grip, px.
const GRIP_CLEARANCE: f32 = 34.0;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum CtlEvent {
    /// The slider moved to this value.
    Scale(f32),
    /// The slider was let go.
    ScaleReleased,
    /// Trigger down on the grab bar / up again.
    Grab(Hand),
    Release(Hand),
    /// Trigger down on the docked window's own bar. The host carries the window from there.
    GrabWindow(Hand),
    /// A press and release on one of the docked window's signs.
    Minimize,
    Close,
    /// The pointer moved onto a control (hover feedback).
    Hover(Hand),
}

/// A sign beside the docked window's bar: its target, the disc under the laser, and the icon.
#[derive(Clone, Copy)]
struct Sign {
    hit: Id,
    disc: Id,
    icon: Id,
    close: bool,
}

/// How long the signs take to come up and to go, ms.
const SIGNS_IN_MS: f32 = 100.0;
const SIGNS_OUT_MS: f32 = 220.0;
/// Once they show, a laser may be this much farther away before they go, so they don't flicker.
const SIGNS_STAY: f32 = 20.0;

/// The shortest track of the size slider, in a narrow window.
const TRACK_MIN: f32 = 110.0;

pub struct WindowControls {
    pub ui: Ui,
    slider: Option<Id>,
    bar: Option<(Id, Id)>,
    /// The docked window's own bar.
    window_bar: Option<(Id, Id)>,
    signs: Option<[Sign; 2]>,
    /// How far the signs have come up, 0 to 1. They only show while a laser is near them.
    signs_level: f32,
    /// Where each hand's laser is on the panel.
    lasers: [Option<(f32, f32)>; 2],
    /// A window is in the main slot (and no page covers it).
    docked: bool,
    /// The window's width in panel px (0 until known): the strip spans it.
    width_px: f32,
    hand: Option<Hand>,
    grabbing: Option<Hand>,
    /// The hand that pressed the window's bar, until it lets go.
    pulling: Option<Hand>,
    rebuild: bool,
    sent: Option<(Pose, [f32; 2])>,
}

fn sign_icon(close: bool) -> &'static str {
    if close { "icon:close" } else { "icon:minimize" }
}

impl WindowControls {
    pub fn new() -> Self {
        WindowControls {
            ui: Ui::new(Theme::default(), Fonts::embedded(), PanelSize::Fit),
            slider: None,
            bar: None,
            window_bar: None,
            signs: None,
            signs_level: 0.0,
            lasers: [None; 2],
            docked: false,
            width_px: 0.0,
            hand: None,
            grabbing: None,
            pulling: None,
            rebuild: true,
            sent: None,
        }
    }

    pub fn set_theme(&mut self, toml: &str) {
        let r = if toml.trim().is_empty() { Ok(self.ui.set_theme(Theme::default())) } else { self.ui.reload_theme(toml) };
        if r.unwrap_or(false) {
            self.slider = None;
            self.bar = None;
            self.window_bar = None;
            self.signs = None;
            self.rebuild = true;
        }
    }

    pub fn set_docked(&mut self, docked: bool) {
        self.rebuild |= docked != self.docked;
        self.docked = docked;
    }

    /// Each frame: the signs come up while a laser is near them, and go again.
    pub fn advance(&mut self, dt_ms: f32) {
        let near = self.near_signs();
        let level = if near { self.signs_level + dt_ms / SIGNS_IN_MS } else { self.signs_level - dt_ms / SIGNS_OUT_MS }.clamp(0.0, 1.0);
        if level != self.signs_level {
            self.signs_level = level;
            self.paint_bar();
        }
    }

    fn near_signs(&mut self) -> bool {
        let Some([first, last]) = self.signs.filter(|_| self.lasers.iter().any(|l| l.is_some())) else { return false };
        self.ui.layout();
        let reach = self.ui.dim("controls.sign_near") + if self.signs_level > 0.0 { SIGNS_STAY } else { 0.0 };
        let (from, to) = (self.ui.rect(first.hit), self.ui.rect(last.hit));
        self.lasers.iter().flatten().any(|(x, _)| (from.x - reach..=to.x + to.w + reach).contains(x))
    }

    pub fn grabbing(&self) -> Option<Hand> {
        self.grabbing
    }

    pub fn dragging(&self) -> bool {
        self.ui.dragging_slider()
    }

    pub fn set_scale(&mut self, scale: &Scale) {
        if let Some(slider) = self.slider {
            self.ui.set_slider(slider, scale.value);
        }
    }

    fn build(&mut self, scale: &Scale) {
        self.rebuild = false;
        let ui = &mut self.ui;
        ui.clear();
        let halo = ui.theme().shadow("float");
        ui.set_halo(halo.as_ref().map(|s| (s.color, s.blur)));
        let root = ui.root();
        let h = ui.dim("controls.h");
        let hit_w = ui.dim("controls.grab_hit_w");
        let (short, split) = (ui.dim("controls.window_grab_w"), ui.dim("controls.grab_split"));
        let gap = ui.dim("controls.gap");
        let small_square = 10.0;
        let large_square = 16.0;
        let icon_gap = ui.dim("window_scale.pad");
        let icon_color = ui.color("secondary");
        // Clear space after the larger square: the window's resize grip sits at this corner.
        let trailing = large_square + 2.0 * icon_gap + GRIP_CLEARANCE;
        let [full, minimize_x, close_x, sign_hit, sign, sign_lit, bar_margin] =
            ["grab_w", "minimize_x", "close_x", "sign_hit", "sign", "sign_lit", "bar_margin"].map(|d| ui.dim(&format!("controls.{d}")));
        // The track gives way to what is right of the middle.
        let taken = if self.docked { full * 0.5 + close_x + sign_hit * 0.5 } else { hit_w * 0.5 };
        let mut track = ui.dim("window_scale.track_w");
        if self.width_px > 0.0 {
            track = track.min((self.width_px * 0.5 - taken - gap - trailing).max(TRACK_MIN));
        }
        // The strip is as wide as the window: the grab bar sits on its centre line and the size
        // slider at its right edge (two equal halves on either side of the bar).
        let column = ui.add(root, Div::new().col());
        let mut strip = Div::new().row().items(Align::CENTER).h(h);
        if self.width_px > 0.0 {
            strip = strip.w(self.width_px);
        }
        let row = ui.add(column, strip);
        ui.add(row, Div::new().w(0.0).grow(1.0).h(h));
        let thick = ui.dim("controls.grab_h");
        let margin = (hit_w - full) * 0.5;
        // A bar in a hit area that is `hit_w` wide, `left` from its left edge.
        let mut add_bar = |hit_w: f32, left: f32, w: f32| {
            let hit = ui.add(row, Div::new().size(hit_w, h).interactive());
            let mut bar = Div::new().size(w, thick).radius(thick * 0.5).fill(ui.fill("sheet.window_bar"))
                .abs(Some(left), Some((h - thick) * 0.5), None, None);
            if let Some(halo) = halo.clone() {
                bar = bar.shadow(halo);
            }
            (hit, ui.add(hit, bar))
        };
        if self.docked {
            // Both together are as long as the single bar, and take the same room.
            let long = full - short - split;
            self.bar = Some(add_bar(margin + long + split * 0.5, margin, long));
            self.window_bar = Some(add_bar(split * 0.5 + short + bar_margin, split * 0.5, short));
            // The signs begin where the target ends; the middle stays in the middle.
            ui.add(row, Div::new().size(margin - bar_margin, h));
        } else {
            self.bar = Some(add_bar(hit_w, margin, full));
            self.window_bar = None;
        }
        let cluster = ui.add(row, Div::new().row().items(Align::CENTER).w(0.0).grow(1.0).h(h));
        ui.add(cluster, Div::new().grow(1.0).h(h));
        let left_icon = ui.add(cluster, Div::new().size(gap, h));
        ui.add(left_icon, Div::new().size(small_square, small_square).radius(2.5).border(1.7, icon_color)
            .abs(None, Some((h - small_square) * 0.5), Some(icon_gap), None));
        let right = ui.add(cluster, Div::new().row().items(Align::CENTER).w(track));
        let slider = ui.slider(right, WINDOW_SCALE_MIN, WINDOW_SCALE_MAX, WINDOW_SCALE_STEP, scale.value);
        ui.set_slider_pivot(slider, 1.0, ui.dim("window_scale.unity_position"));
        let right_icon = ui.add(cluster, Div::new().size(trailing, h));
        ui.add(right_icon, Div::new().size(large_square, large_square).radius(4.0).border(1.7, icon_color)
            .abs(Some(icon_gap), Some((h - large_square) * 0.5), None, None));
        self.slider = Some(slider);
        self.signs = self.docked.then(|| {
            [(minimize_x, false), (close_x, true)].map(|(x, close)| {
                let left = (self.width_px + full - sign_hit) * 0.5 + x;
                let hit = ui.add(row, Div::new().size(sign_hit, h).abs(Some(left), Some(0.0), None, None).interactive());
                let disc = Div::new().size(sign_lit, sign_lit).radius(sign_lit * 0.5).center()
                    .abs(Some((sign_hit - sign_lit) * 0.5), Some((h - sign_lit) * 0.5), None, None);
                let disc = ui.add(hit, disc);
                let icon = ui.icon(disc, sign_icon(close), sign, None);
                Sign { hit, disc, icon, close }
            })
        });
        self.paint_bar();
    }

    fn hovers(&self, bar: Option<(Id, Id)>) -> bool {
        bar.is_some_and(|(hit, _)| self.ui.hovered() == Some(hit))
    }

    fn paint_bar(&mut self) {
        for (bar, held) in [(self.bar, self.grabbing.is_some()), (self.window_bar, self.pulling.is_some())] {
            // While one bar is held the other does not light up.
            let hovered = self.grabbing.is_none() && self.pulling.is_none() && self.hovers(bar);
            if let Some((_, id)) = bar {
                let f = if held || hovered { self.ui.fill("accent") } else { self.ui.fill("sheet.window_bar") };
                self.ui.set_fill(id, Some(f));
            }
        }
        // They are gone while something is carried.
        let carries = self.grabbing.is_some() || self.pulling.is_some();
        for s in self.signs.into_iter().flatten() {
            let level = if carries { 0.0 } else { self.signs_level };
            let lit = level > 0.0 && self.ui.hovered() == Some(s.hit);
            let disc = lit.then(|| self.ui.fill(if s.close { "danger" } else { "accent" }));
            self.ui.set_fill(s.disc, disc);
            let shadow = self.ui.theme().shadow("float").filter(|_| lit);
            self.ui.set_shadow(s.disc, shadow);
            let tint = format!("{}@{level:.2}", if lit { "on_primary" } else { "secondary" });
            self.ui.set_icon(s.icon, sign_icon(s.close), Some(&tint));
        }
    }

    pub fn pointer(&mut self, hand: Hand, x: f32, y: f32, kind: PointerKind) -> Vec<CtlEvent> {
        self.lasers[usize::from(hand == Hand::Right)] = (kind != PointerKind::Leave && x >= 0.0).then_some((x, y));
        if (self.ui.dragging_slider() || self.grabbing.is_some() || self.pulling.is_some()) && self.hand != Some(hand) {
            return Vec::new();
        }
        if !self.ui.admits(hand, x, y, kind) {
            return Vec::new();
        }
        let mut out = Vec::new();
        let mut events = Vec::new();
        match kind {
            PointerKind::Enter | PointerKind::Move => {
                self.hand = Some(hand);
                events = self.ui.pointer_move(x, y);
            }
            PointerKind::Leave => {
                if !self.ui.dragging_slider() && self.grabbing.is_none() && self.pulling.is_none() {
                    self.hand = None;
                    events = self.ui.pointer_leave();
                }
            }
            PointerKind::Down(Button::Primary) => {
                self.hand = Some(hand);
                events = self.ui.pointer_move(x, y);
                if self.hovers(self.bar) {
                    self.grabbing = Some(hand);
                    out.push(CtlEvent::Grab(hand));
                } else if self.hovers(self.window_bar) {
                    self.pulling = Some(hand);
                    out.push(CtlEvent::GrabWindow(hand));
                } else if self.signs_level >= 0.5 || !self.signs.is_some_and(|s| s.iter().any(|s| self.ui.hovered() == Some(s.hit))) {
                    // A sign that can't be seen yet does nothing.
                    events.extend(self.ui.pointer_down());
                }
            }
            PointerKind::Up(Button::Primary) => {
                if let Some(h) = self.grabbing.take() {
                    out.push(CtlEvent::Release(h));
                }
                self.pulling = None;
                let released = self.ui.dragging_slider();
                events = if x >= 0.0 { self.ui.pointer_move(x, y) } else { self.ui.pointer_leave() };
                events.extend(self.ui.pointer_up());
                if released {
                    out.push(CtlEvent::ScaleReleased);
                }
            }
            _ => {}
        }
        for e in events {
            match e {
                halcyon_ui::Event::SliderChanged(id, v) if self.slider == Some(id) => out.push(CtlEvent::Scale(v)),
                halcyon_ui::Event::Click(id) => {
                    if let Some(s) = self.signs.into_iter().flatten().find(|s| s.hit == id) {
                        out.push(if s.close { CtlEvent::Close } else { CtlEvent::Minimize });
                    }
                }
                halcyon_ui::Event::HoverChanged(Some(_)) => out.push(CtlEvent::Hover(hand)),
                _ => {}
            }
        }
        self.paint_bar();
        out
    }

    /// Lets go of a grab (the overlay hid or the hand went away).
    pub fn cancel(&mut self) -> Option<Hand> {
        let h = self.grabbing.take();
        self.pulling = None;
        self.paint_bar();
        h
    }

    /// The panel centred under the main window.
    pub fn output(&mut self, frame: &crate::model::MainFrame, scale: &Scale, out: &mut Output) -> Option<(f32, f32)> {
        let width = (frame.size.x / MM).round();
        if width != self.width_px && !self.ui.dragging_slider() {
            self.width_px = width;
            self.rebuild = true;
        }
        if self.rebuild && !self.ui.dragging_slider() {
            self.build(scale);
        }
        let dl = self.ui.update().cloned().or_else(|| self.sent.is_none().then(|| self.ui.current().cloned()).flatten());
        let size = dl.as_ref().map(|d| d.size).or(self.sent.map(|s| s.1))?;
        let m = glam::Vec2::new(size[0], size[1]) * MM;
        let pose = frame.attach(0.0, -frame.top() - GAP_M, m, 0.0, 1.0);
        match dl {
            Some(dl) if self.sent.is_none_or(|(_, s)| s != dl.size) => out.panels.push(PanelUpdate::Set {
                id: PANEL,
                desc: PanelDesc { width_m: m.x, placement: Placement::Anchor(pose), display: dl, interactive: true, accepts: Vec::new() },
            }),
            Some(dl) => out.panels.push(PanelUpdate::Display { id: PANEL, display: dl }),
            None => {}
        }
        if self.sent.is_some_and(|(p, s)| s == size && p != pose) {
            out.panels.push(PanelUpdate::Place { id: PANEL, placement: Placement::Anchor(pose) });
        }
        self.sent = Some((pose, size));
        // The controls' bottom edge in the anchor's frame (y, z): the keyboard hangs below it.
        let p = frame.point(0.0, -frame.top() - GAP_M - m.y);
        Some((p.y, p.z))
    }

    pub fn release_slider(&mut self) -> bool {
        if !self.ui.dragging_slider() {
            return false;
        }
        self.ui.pointer_leave();
        self.ui.pointer_up();
        self.hand = None;
        true
    }

    pub fn resend(&mut self) {
        self.sent = None;
        self.rebuild = true;
    }

    #[cfg(test)]
    pub fn bar_centre(&mut self) -> Option<(f32, f32)> {
        let (hit, _) = self.bar?;
        self.ui.layout();
        let r = self.ui.rect(hit);
        Some((r.x + r.w * 0.5, r.y + r.h * 0.5))
    }

    #[cfg(test)]
    pub fn window_bar_centre(&mut self) -> Option<(f32, f32)> {
        let (_, bar) = self.window_bar?;
        self.ui.layout();
        let r = self.ui.rect(bar);
        Some((r.x + r.w * 0.5, r.y + r.h * 0.5))
    }

    #[cfg(test)]
    pub fn slider_rect(&mut self) -> Option<[f32; 4]> {
        let s = self.slider?;
        self.ui.layout();
        let r = self.ui.rect(s);
        Some([r.x, r.y, r.w, r.h])
    }
}

impl Default for WindowControls {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn grab_bar_grabs_and_slider_drags() {
        let mut c = WindowControls::new();
        let scale = Scale::default();
        let mut out = Output::default();
        let frame = crate::model::MainFrame::default();
        assert!(c.output(&frame, &scale, &mut out).is_some());
        let (x, y) = c.bar_centre().unwrap();
        c.pointer(Hand::Right, x, y, PointerKind::Enter);
        let e = c.pointer(Hand::Right, x, y, PointerKind::Down(Button::Primary));
        assert_eq!(e, vec![CtlEvent::Grab(Hand::Right)]);
        assert!(c.pointer(Hand::Left, x, y, PointerKind::Down(Button::Primary)).is_empty(), "other hand ignored");
        let e = c.pointer(Hand::Right, x, y, PointerKind::Up(Button::Primary));
        assert_eq!(e[0], CtlEvent::Release(Hand::Right));
        let [sx, sy, sw, sh] = c.slider_rect().unwrap();
        let (cy, x0) = (sy + sh * 0.5, sx + 2.0);
        c.pointer(Hand::Right, x0, cy, PointerKind::Move);
        c.pointer(Hand::Right, x0, cy, PointerKind::Down(Button::Primary));
        let e = c.pointer(Hand::Right, sx + sw - 2.0, cy, PointerKind::Move);
        assert!(e.iter().any(|e| matches!(e, CtlEvent::Scale(v) if *v > 1.0)), "{e:?}");
        let e = c.pointer(Hand::Right, sx + sw - 2.0, cy, PointerKind::Up(Button::Primary));
        assert!(e.contains(&CtlEvent::ScaleReleased));
    }

    #[test]
    fn a_docked_window_has_signs_that_act_on_the_release() {
        let mut c = WindowControls::new();
        let (scale, frame) = (Scale::default(), crate::model::MainFrame::default());
        c.output(&frame, &scale, &mut Output::default());
        assert!(c.signs.is_none(), "nothing to close");
        c.set_docked(true);
        c.output(&frame, &scale, &mut Output::default());
        c.ui.layout();
        let middle = |c: &WindowControls, id| {
            let r = c.ui.rect(id);
            (r.x + r.w * 0.5, r.y + r.h * 0.5)
        };
        let [minimize, close] = c.signs.unwrap();
        let (bar, target) = (c.ui.rect(c.window_bar.unwrap().1), c.ui.rect(c.window_bar.unwrap().0));
        for (s, x) in [(minimize, 48.0), (close, 94.0)] {
            // The layout rounds to whole px.
            assert!((middle(&c, s.icon).0 - bar.x - bar.w - x).abs() <= 1.0);
        }
        assert!(target.x + target.w < c.ui.rect(minimize.hit).x, "the bar's target ends before");
        let (m, x) = (middle(&c, minimize.hit), middle(&c, close.hit));
        c.pointer(Hand::Right, m.0, m.1, PointerKind::Enter);
        // They can't be seen yet: a quick press does nothing.
        c.pointer(Hand::Right, m.0, m.1, PointerKind::Down(Button::Primary));
        assert!(!c.pointer(Hand::Right, m.0, m.1, PointerKind::Up(Button::Primary)).contains(&CtlEvent::Minimize));
        c.advance(100.0);
        assert!(c.pointer(Hand::Right, m.0, m.1, PointerKind::Down(Button::Primary)).is_empty(), "not yet");
        assert_eq!(c.pointer(Hand::Right, m.0, m.1, PointerKind::Up(Button::Primary)), [CtlEvent::Minimize]);
        c.pointer(Hand::Right, x.0, x.1, PointerKind::Move);
        c.pointer(Hand::Right, x.0, x.1, PointerKind::Down(Button::Primary));
        c.pointer(Hand::Right, m.0, m.1, PointerKind::Move);
        let away = c.pointer(Hand::Right, m.0, m.1, PointerKind::Up(Button::Primary));
        assert!(!away.contains(&CtlEvent::Close) && !away.contains(&CtlEvent::Minimize), "moved off it");
        c.pointer(Hand::Right, x.0, x.1, PointerKind::Move);
        c.pointer(Hand::Right, x.0, x.1, PointerKind::Down(Button::Primary));
        assert!(c.pointer(Hand::Right, x.0, x.1, PointerKind::Up(Button::Primary)).contains(&CtlEvent::Close));
    }

    #[test]
    fn the_signs_only_show_while_a_laser_is_near_them() {
        let mut c = WindowControls::new();
        c.set_docked(true);
        c.output(&crate::model::MainFrame::default(), &Scale::default(), &mut Output::default());
        c.ui.layout();
        let [minimize, close] = c.signs.unwrap().map(|s| c.ui.rect(s.hit));
        let y = minimize.y + minimize.h * 0.5;
        let mut at = |hand, x: Option<f32>, ms| {
            c.pointer(hand, x.unwrap_or(-1.0), y, if x.is_some() { PointerKind::Move } else { PointerKind::Leave });
            c.advance(ms);
            c.signs_level
        };
        assert_eq!(at(Hand::Left, Some(minimize.x - 75.0), 500.0), 0.0, "on the bar, but too far away");
        assert_eq!(at(Hand::Right, Some(close.x + close.w + 65.0), 50.0), 0.5, "little by little, for either hand");
        assert_eq!(at(Hand::Right, Some(close.x + close.w + 65.0), 100.0), 1.0);
        assert_eq!(at(Hand::Right, Some(close.x + close.w + 85.0), 500.0), 1.0, "no flicker at the edge");
        assert_eq!(at(Hand::Right, None, 500.0), 1.0, "the left one is still close enough to keep them");
        assert_eq!(at(Hand::Left, None, 500.0), 0.0);
        // 26 px to the end of the window's own bar, and half its length.
        assert_eq!(at(Hand::Left, Some(minimize.x - 48.0), 500.0), 1.0, "on the window's own bar");
    }

    #[test]
    fn the_slider_makes_room_in_the_narrowest_window() {
        let mut c = WindowControls::new();
        let mut frame = crate::model::MainFrame::default();
        c.set_docked(true);
        for part in [1.0, 0.8] {
            frame.size *= part;
            c.output(&frame, &Scale::default(), &mut Output::default());
            let [x, _, w, _] = c.slider_rect().unwrap();
            let close = c.ui.rect(c.signs.unwrap()[1].hit);
            assert!(close.x + close.w + 20.0 < x && w >= TRACK_MIN, "{part}: {x} {w}");
            let end = x + w;
            assert!(end < c.width_px, "{end}");
        }
    }

    #[test]
    fn a_docked_window_has_its_own_short_bar_right_of_the_dashboards() {
        let mut c = WindowControls::new();
        let (scale, frame) = (Scale::default(), crate::model::MainFrame::default());
        let show = |c: &mut WindowControls, docked| {
            c.set_docked(docked);
            c.output(&frame, &scale, &mut Output::default());
            c.ui.layout();
        };
        show(&mut c, false);
        assert!(c.window_bar.is_none());
        let single = c.ui.rect(c.bar.unwrap().1);
        let slider = c.slider_rect();
        show(&mut c, true);
        let (long, short) = (c.ui.rect(c.bar.unwrap().1), c.ui.rect(c.window_bar.unwrap().1));
        assert!((long.x - single.x).abs() < 0.5 && (short.x + short.w - single.x - single.w).abs() < 0.5, "the same extent");
        assert!(long.x + long.w < short.x && short.w * 3.0 < long.w);
        assert!((long.y - single.y).abs() < 0.5 && (short.y - single.y).abs() < 0.5);
        assert_eq!(c.slider_rect(), slider, "nothing else moves");

        let (x, y) = c.window_bar_centre().unwrap();
        assert_eq!(c.pointer(Hand::Left, x, y, PointerKind::Down(Button::Primary)).first(), Some(&CtlEvent::GrabWindow(Hand::Left)));
        assert!(c.grabbing().is_none(), "the dashboard stays");
        // The window leaves the slot while it is held; the hand still has it.
        c.pointer(Hand::Left, -1.0, -1.0, PointerKind::Leave);
        show(&mut c, false);
        assert!(c.pointer(Hand::Right, x, y, PointerKind::Down(Button::Primary)).is_empty(), "other hand ignored");
        assert!(c.pointer(Hand::Left, -1.0, -1.0, PointerKind::Up(Button::Primary)).is_empty());
        let (x, y) = c.bar_centre().unwrap();
        assert!(c.pointer(Hand::Right, x, y, PointerKind::Down(Button::Primary)).contains(&CtlEvent::Grab(Hand::Right)));
    }
}
