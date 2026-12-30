//! The dashboard's left-hand system rail. App items are on their own panel.

use halcyon_l10n::Language;
use halcyon_proto::display::{Primitive, Rect};
use halcyon_proto::{Button, Hand, Output, PanelDesc, PanelId, PanelUpdate, Placement, PointerKind, Pose, SoundCue};
use halcyon_ui::{AlignItemsReexport as Align, Div, Fonts, Id, PanelSize, Theme, Ui};

use crate::{Dashboard, LIFT, MENU_LEAVE_GRACE_NS, METRES_PER_PX, MainFrame, Rail, TIP_H, TIP_TOP, settings, tooltip};

pub const PANEL: PanelId = PanelId(7);
const WINDOW_GAP_M: f32 = 0.055;
/// Room above the first icon, px: its round highlight rises by `LIFT` and has a soft edge.
const TOP: f32 = LIFT + 5.0;
/// The marker beside the current page's icon, px.
const MARKER: [f32; 2] = [4.0, 22.0];

/// A row of the exit menu, and the menu's own edge, px.
const ROW_H: f32 = 40.0;
const MENU_PAD: f32 = 5.0;

/// What the menu of the Power entry offers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Exit {
    /// Only Halcyon ends; VR goes on.
    Halcyon,
    /// The launcher ends it and starts it again, in the VR that runs.
    Restart,
    /// The launcher ends all of VR.
    Vr,
}

impl Exit {
    /// The launcher does the last two, if it runs, and ends only the VR that it has started.
    pub fn offered(exits_vr: bool, restarts: bool) -> Vec<Exit> {
        [(Exit::Halcyon, true), (Exit::Restart, restarts), (Exit::Vr, exits_vr)].into_iter().filter_map(|(e, on)| on.then_some(e)).collect()
    }

    /// For the host.
    pub fn id(self) -> &'static str {
        match self {
            Exit::Halcyon => "halcyon",
            Exit::Restart => "restart",
            Exit::Vr => "vr",
        }
    }

    fn message(self) -> &'static str {
        match self {
            Exit::Halcyon => "exit-halcyon",
            Exit::Restart => "exit-restart",
            Exit::Vr => "exit-vr",
        }
    }
}

pub enum Click {
    Rail(Rail),
    Exit(Exit),
}

/// Left edge of the buttons at the middle of the rail, which is the window's.
pub fn drawer_anchor(frame: &MainFrame, theme: &Theme) -> Pose {
    let cell = theme.dim("rail.cell");
    frame.attach(frame.left() - WINDOW_GAP_M - cell * METRES_PER_PX, 0.0, glam::Vec2::ZERO, 0.0, 0.0)
}

pub struct SystemRail {
    pub ui: Ui,
    pub targets: Vec<(Id, Rail)>,
    hand: Option<Hand>,
    pub tip: Option<(Rail, Id)>,
    sent: Option<(Pose, [f32; 2])>,
    /// The exit menu is open.
    open: bool,
    /// Its popover and buttons, once added to the tree.
    pub menu: Option<(Id, Vec<(Id, Exit)>)>,
    /// When the pointer left the rail and the menu.
    left_at: Option<u64>,
}

impl SystemRail {
    pub fn new() -> Self {
        Self {
            ui: Ui::new(Theme::default(), Fonts::embedded(), PanelSize::Fit),
            targets: Vec::new(),
            hand: None,
            tip: None,
            sent: None,
            open: false,
            menu: None,
            left_at: None,
        }
    }

    pub fn menu_open(&self) -> bool {
        self.open
    }

    /// Returns whether it is open now. It is drawn with the next [`Self::build`].
    pub fn toggle_menu(&mut self) -> bool {
        (self.open, self.left_at) = (!self.open, None);
        self.open
    }

    pub fn close_menu(&mut self) {
        (self.open, self.left_at) = (false, None);
    }

    /// Closes it if the pointer has been away for a while.
    pub fn close_left_menu(&mut self, now_ns: u64) {
        if self.left_at.is_some_and(|t| now_ns.saturating_sub(t) >= MENU_LEAVE_GRACE_NS) {
            self.close_menu();
        }
    }

    pub fn set_theme(&mut self, source: &str) {
        let changed = if source.trim().is_empty() { self.ui.set_theme(Theme::default()) } else { self.ui.reload_theme(source).unwrap_or(false) };
        if changed {
            self.targets.clear();
            (self.tip, self.menu) = (None, None);
        }
    }

    /// `exits`: what the open menu has.
    pub fn build(&mut self, active: [bool; Rail::ALL.len()], exits: Option<&[Exit]>, language: Language) {
        let ui = &mut self.ui;
        ui.clear();
        self.targets.clear();
        (self.tip, self.menu) = (None, None);
        let (cell, icon, gap, gutter, halo_size) = (
            ui.dim("rail.cell"),
            ui.dim("rail.icon"),
            ui.dim("rail.gap"),
            ui.dim("rail.gutter"),
            ui.dim("rail.halo"),
        );
        let halo = ui.theme().shadow("float");
        let column = ui.add(
            ui.root(),
            Div::new()
                .col()
                .items(Align::CENTER)
                .gap(gap)
                .pad_ltrb(gutter, TOP, 0.0, cell * 0.5),
        );
        for (rail, active) in Rail::ALL.into_iter().zip(active) {
            let target = ui.add(
                column,
                Div::new()
                    .size(cell, cell)
                    .center()
                    .radius(cell * 0.5)
                    .hover(ui.fill("hover_fill"))
                    .press(ui.fill("press_fill"))
                    .lift(LIFT),
            );
            if let Some(h) = halo {
                let inset = (cell - halo_size) * 0.5;
                ui.add(
                    target,
                    Div::new()
                        .abs(Some(inset), Some(inset), None, None)
                        .size(halo_size, halo_size)
                        .radius(halo_size * 0.5)
                        .shadow(h),
                );
            }
            let tint = if active { "rail_icon_active" } else { "rail_icon" };
            ui.icon(target, rail.icon(), icon, Some(tint));
            if active {
                let fill = ui.fill("rail_icon_active");
                ui.add(
                    target,
                    Div::new()
                        .abs(None, Some((cell - MARKER[1]) * 0.5), Some(4.0), None)
                        .size(MARKER[0], MARKER[1])
                        .radius(MARKER[0] * 0.5)
                        .fill(fill),
                );
            }
            self.targets.push((target, rail));
        }
        if let Some(exits) = exits {
            self.build_menu(exits, language);
        }
    }

    /// To the left of the Power entry, their bottom edges level.
    fn build_menu(&mut self, exits: &[Exit], language: Language) {
        let Some(power) = self.targets.iter().find(|t| t.1 == Rail::Power).map(|t| t.0) else { return };
        let ui = &mut self.ui;
        ui.layout();
        let r = ui.rect(power);
        let height = ROW_H * exits.len() as f32 + 2.0 * MENU_PAD;
        let place = Div::new().abs(None, Some(r.bottom() - height), Some(r.w + TIP_TOP), None).h(height).pad(MENU_PAD).col();
        let popover = ui.add(ui.root(), place.card(ui.theme(), 1.0).radius(ui.dim("radius.md")));
        let buttons = exits.iter().map(|exit| {
            let row = Div::new().row().items(Align::CENTER).w_pct(1.0).h(ROW_H).no_shrink().pad_xy(ui.dim("space.md"), 0.0).radius(ui.dim("radius.sm"));
            let button = ui.button(popover, row);
            ui.label(button, &language.text(exit.message()), "label_selected");
            (button, *exit)
        });
        let buttons = buttons.collect();
        self.menu = Some((popover, buttons));
        // The pointer may already be on one.
        ui.layout();
    }

    pub fn hidden(&mut self) {
        self.close_menu();
        self.hand = None;
        self.ui.pointer_leave();
        self.ui.pointer_up();
    }

    pub fn pointer(&mut self, hand: Hand, x: f32, y: f32, kind: PointerKind, now_ns: u64, out: &mut Output) -> Option<Click> {
        let ui = &mut self.ui;
        if !ui.admits(hand, x, y, kind) {
            return None;
        }
        let events = match kind {
            PointerKind::Enter | PointerKind::Move => {
                self.hand = Some(hand);
                ui.pointer_move(x, y)
            }
            PointerKind::Leave if self.hand == Some(hand) => {
                self.hand = None;
                ui.pointer_leave()
            }
            PointerKind::Down(Button::Primary) => {
                self.hand = Some(hand);
                let mut events = ui.pointer_move(x, y);
                events.extend(ui.pointer_down());
                events
            }
            PointerKind::Up(Button::Primary) if self.hand.is_none_or(|h| h == hand) => {
                let mut events = if x >= 0.0 { ui.pointer_move(x, y) } else { ui.pointer_leave() };
                events.extend(ui.pointer_up());
                events
            }
            _ => return None,
        };
        self.left_at = (self.open && kind == PointerKind::Leave).then_some(now_ns);
        let mut clicked = None;
        let exits = self.menu.as_ref().map_or(&[][..], |m| &m.1);
        for event in events {
            match event {
                halcyon_ui::Event::Click(id) => {
                    let rail = self.targets.iter().find(|t| t.0 == id).map(|t| Click::Rail(t.1));
                    clicked = rail.or_else(|| exits.iter().find(|e| e.0 == id).map(|e| Click::Exit(e.1)));
                }
                halcyon_ui::Event::HoverChanged(Some(id)) if self.targets.iter().any(|(target, _)| *target == id) || exits.iter().any(|e| e.0 == id) => {
                    if settings::hover_haptics() {
                        Dashboard::haptic(out, hand, 0.15, 15);
                    }
                    Dashboard::sound(out, hand, SoundCue::Hover);
                }
                _ => {}
            }
        }
        clicked
    }

    fn sync_tooltip(&mut self, language: Language) {
        // The menu is where the names would be.
        let want = self.targets.iter().find(|(id, _)| self.menu.is_none() && Some(*id) == self.ui.hovered()).copied();
        if self.tip.map(|(rail, _)| rail) == want.map(|(_, rail)| rail) {
            return;
        }
        if let Some((_, id)) = self.tip.take() {
            self.ui.remove(id);
        }
        let Some((target, rail)) = want else { return };
        self.ui.layout();
        let r = self.ui.rect(target);
        let top = (r.y + (r.h - TIP_H) * 0.5).max(0.0);
        let root = self.ui.root();
        let place = Div::new().abs(None, Some(top), Some(r.w + TIP_TOP), None);
        let tip = tooltip(&mut self.ui, root, place, &language.text(rail.message()));
        self.tip = Some((rail, tip));
    }

    pub fn output(&mut self, frame: &MainFrame, language: Language, full: bool, out: &mut Output) {
        self.sync_tooltip(language);
        let dl = self
            .ui
            .update()
            .cloned()
            .or_else(|| full.then(|| self.ui.current().cloned()).flatten());
        let Some(size) = dl.as_ref().map(|d| d.size).or(self.sent.map(|(_, size)| size)) else {
            return;
        };
        let size_m = glam::Vec2::from_array(size) * METRES_PER_PX;
        // The middle of the icons, not of the panel, is on the window's.
        self.ui.layout();
        let icons = crate::model::hull(self.targets.iter().map(|(id, _)| self.ui.rect(*id)));
        let middle = icons.map_or(size[1] * 0.5, |r| r.y + r.h * 0.5);
        // As far as the buttons, so that the laser doesn't fall through between them.
        let menu = self.menu.as_ref().map(|m| self.ui.rect(m.0)).map(|r| Rect::new(r.x, r.y, r.w + TIP_TOP, r.h));
        let pose = frame.attach(frame.left() - WINDOW_GAP_M, middle * METRES_PER_PX, size_m, 1.0, 1.0);
        let placement = Placement::Anchor(pose);
        let set = full || self.sent.is_none_or(|(_, old)| old != size);
        if let Some(mut display) = dl {
            display
                .prims
                .extend(icons.into_iter().chain(menu).map(Primitive::InputRegion));
            if set {
                out.panels.push(PanelUpdate::Set {
                    id: PANEL,
                    desc: PanelDesc {
                        width_m: size_m.x,
                        placement,
                        display,
                        interactive: true,
                        accepts: Vec::new(),
                    },
                });
            } else {
                out.panels.push(PanelUpdate::Display { id: PANEL, display });
            }
        }
        if !set && self.sent.is_some_and(|(old, _)| old != pose) {
            out.panels.push(PanelUpdate::Place { id: PANEL, placement });
        }
        self.sent = Some((pose, size));
    }
}
