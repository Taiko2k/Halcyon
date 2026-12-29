//! The VR dock: a second row under the app dock, in its style and in line with it. First the
//! running VR games, from the host's `Games` signal (games/mod.rs in halcyon-host: Monado's
//! active non-overlay sessions matched to Steam games), each on a glass disc with a dot, then the
//! installed VR games played last, without one. Not shown without either.
//!
//! Hover: a tooltip with the game's name. A click on a game that doesn't run (on the release)
//! sends the host call `games.launch {"app_id": n}`, which starts it in VR; it has its disc, but
//! no dot, until it runs. A click or a long press on one that runs: when the host could identify
//! the game's process reliably (`quit`), a small menu opens (on the press) under it with "Quit",
//! which sends the host call `games.quit {"id": n}` (the host sends SIGTERM to the game, never to
//! Steam). The menu closes on a click elsewhere on the row, when the pointer stays off the row,
//! when the overlay hides or when the game is gone.
//!
//! The tooltip and the menu lie in room that the panel always has, so it never changes its size
//! under the laser.

use serde::Deserialize;
use halcyon_proto::{Button, Command, CommandId, CommandKind, Hand, Output, PanelDesc, PanelId, PanelUpdate, Placement, PointerKind, Pose, SoundCue};
use halcyon_ui::display::{Primitive, Radii, Shadow};
use halcyon_ui::lasers::Lasers;
use halcyon_ui::{AlignItemsReexport as Align, Div, Fonts, Id, PanelSize, Theme, Ui};

use crate::keyboard::Launcher;

pub const PANEL: PanelId = PanelId(31);
pub const SIGNAL: &str = "Games";
pub const QUIT_CALL: &str = "games.quit";
pub const LAUNCH_CALL: &str = "games.launch";

const MM: f32 = 0.001;
/// Around the discs, as in the app dock. Below, there is room for the tooltip or the menu, and at
/// the sides for one that is wider than its disc.
const PAD: f32 = 6.0;
const BELOW: f32 = 44.0;
const SIDE: f32 = 90.0;
/// The tooltip's longest text, in characters.
const TIP_CHARS: usize = 24;

/// The menu closes when the pointer stays off the row this long.
const LEAVE_GRACE_NS: u64 = 800_000_000;

/// One entry of the host's `Games` signal.
#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct Game {
    pub id: u32,
    pub name: String,
    #[serde(default)]
    pub state: String,
    #[serde(default)]
    pub app_id: Option<u32>,
    #[serde(default)]
    pub icon: String,
    #[serde(default)]
    pub icon_ok: bool,
    #[serde(default)]
    pub quit: bool,
}

impl Game {
    /// Image id for the host's resolver (`steam:<app id>`), when it resolves.
    pub fn image(&self) -> Option<&str> {
        (self.icon_ok && !self.icon.is_empty()).then_some(self.icon.as_str())
    }

    pub fn initial(&self) -> String {
        self.name.chars().find(|c| c.is_alphanumeric()).map(|c| c.to_uppercase().collect()).unwrap_or_else(|| "?".into())
    }

    /// Launched, but not in VR yet.
    pub fn starting(&self) -> bool {
        self.state == "starting"
    }

    /// Offered to be launched, or launched just now.
    pub fn idle(&self) -> bool {
        self.state == "recent" || self.starting()
    }

    pub fn tooltip(&self) -> String {
        if self.starting() {
            return format!("Starting {}", self.name);
        }
        if self.name.trim().is_empty() { "VR app".into() } else { self.name.clone() }
    }
}

pub fn parse_games(json: &str) -> Result<Vec<Game>, String> {
    serde_json::from_str(json).map_err(|e| format!("Games: {e}"))
}

#[derive(Clone, Debug, PartialEq)]
pub struct Menu {
    pub game: u32,
    /// When the pointer left the row (the menu closes after a grace period).
    pub left_at: Option<u64>,
}

/// The menu's logic, without UI (tested natively).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct MenuState {
    pub menu: Option<Menu>,
}

impl MenuState {
    /// A click on a game's icon: opens its menu when Quit is offered, closes an open one.
    pub fn click_icon(&mut self, game: &Game) {
        let same = self.menu.as_ref().is_some_and(|m| m.game == game.id);
        self.menu = (!same && game.quit).then_some(Menu { game: game.id, left_at: None });
    }

    /// A click on the menu's button: the game to quit. The menu closes.
    pub fn click_button(&mut self) -> Option<u32> {
        self.menu.take().map(|m| m.game)
    }

    /// New game list: the menu closes when its game is gone or no longer quittable.
    pub fn games_changed(&mut self, games: &[Game]) {
        if self.menu.as_ref().is_some_and(|m| !games.iter().any(|g| g.id == m.game && g.quit)) {
            self.menu = None;
        }
    }

    pub fn pointer_left(&mut self, now: u64) {
        if let Some(m) = &mut self.menu {
            m.left_at.get_or_insert(now);
        }
    }

    pub fn pointer_back(&mut self) {
        if let Some(m) = &mut self.menu {
            m.left_at = None;
        }
    }

    /// Closes the menu once the pointer stayed away long enough. True if it closed.
    pub fn tick(&mut self, now: u64) -> bool {
        if self.menu.as_ref().and_then(|m| m.left_at).is_some_and(|t| now.saturating_sub(t) >= LEAVE_GRACE_NS) {
            self.menu = None;
            return true;
        }
        false
    }

    pub fn close(&mut self) {
        self.menu = None;
    }
}

pub fn quit_command(game: u32) -> Command {
    Command {
        id: CommandId(0),
        kind: CommandKind::Host { name: QUIT_CALL.into(), args_json: serde_json::json!({ "id": game }).to_string() },
    }
}

pub fn launch_command(app_id: u32) -> Command {
    Command {
        id: CommandId(0),
        kind: CommandKind::Host { name: LAUNCH_CALL.into(), args_json: serde_json::json!({ "app_id": app_id }).to_string() },
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Hit {
    Game(usize),
    Button,
}

pub struct SubDock {
    pub games: Vec<Game>,
    pub state: MenuState,
    ui: Ui,
    cells: Vec<Id>,
    button: Option<Id>,
    hovered: Option<Hit>,
    /// The app id of the game that the trigger is held on, to launch it on the release.
    pressed: Option<u32>,
    lasers: Lasers<Hit>,
    over_game: bool,
    rebuild: bool,
    /// Where the laser is on the panel.
    at: Option<(f32, f32)>,
    /// Panel set at the host: its pose and size.
    sent: Option<(Pose, [f32; 2])>,
    last_launcher: Option<Launcher>,
}

impl Default for SubDock {
    fn default() -> Self {
        Self::new()
    }
}

impl SubDock {
    pub fn new() -> Self {
        SubDock {
            games: Vec::new(),
            state: MenuState::default(),
            ui: Ui::new(Theme::default(), Fonts::embedded(), PanelSize::Fit),
            cells: Vec::new(),
            button: None,
            hovered: None,
            pressed: None,
            lasers: Lasers::default(),
            over_game: false,
            rebuild: true,
            at: None,
            sent: None,
            last_launcher: None,
        }
    }

    /// The host's `Games` signal.
    pub fn set_games(&mut self, json: &str) -> Result<(), String> {
        let games = parse_games(json)?;
        if games != self.games {
            self.games = games;
            self.state.games_changed(&self.games);
            self.hovered = None;
            self.rebuild = true;
        }
        Ok(())
    }

    pub fn set_theme(&mut self, toml: &str) {
        let changed = if toml.trim().is_empty() { self.ui.set_theme(Theme::default()) } else { self.ui.reload_theme(toml).unwrap_or(false) };
        if changed {
            self.cells.clear();
            self.button = None;
            self.forget_host();
        }
    }

    pub fn set_over_game(&mut self, g: bool) {
        if g != self.over_game {
            self.over_game = g;
            self.rebuild = true;
        }
    }

    /// After a reload or theme change: everything is sent again.
    pub fn forget_host(&mut self) {
        self.sent = None;
        self.rebuild = true;
    }

    /// The overlay hid: no menu, no hover.
    pub fn hidden(&mut self) {
        if self.state.menu.is_some() || self.hovered.is_some() {
            self.state.close();
            self.hovered = None;
            self.rebuild = true;
        }
        self.pressed = None;
        self.at = None;
        self.ui.pointer_leave();
    }

    fn hit(&mut self, x: f32, y: f32) -> Option<Hit> {
        self.ui.layout();
        let inside = |r: halcyon_proto::display::Rect| x >= r.x && x < r.x + r.w && y >= r.y && y < r.y + r.h;
        if self.button.is_some_and(|b| inside(self.ui.rect(b))) {
            return Some(Hit::Button);
        }
        self.cells.iter().position(|c| inside(self.ui.rect(*c))).map(Hit::Game)
    }

    fn feedback(out: &mut Output, hand: Hand, strength: f32, ms: u32, cue: SoundCue) {
        if cue != SoundCue::Hover || crate::settings::hover_haptics() {
            out.commands.push(Command { id: CommandId(0), kind: CommandKind::Haptic { hand, strength, duration_ms: ms } });
        }
        out.commands.push(Command { id: CommandId(0), kind: CommandKind::Sound { hand, cue } });
    }

    /// Pointer events on [`PANEL`]. Clicks act on the press (like the keyboard button).
    pub fn pointer(&mut self, hand: Hand, x: f32, y: f32, kind: PointerKind, now: u64, out: &mut Output) {
        let hit = self.hit(x, y);
        if !self.lasers.admit(hand, kind, hit, self.pressed.is_some()) {
            return;
        }
        match kind {
            PointerKind::Enter | PointerKind::Move => {
                self.state.pointer_back();
                self.at = Some((x, y));
                self.ui.pointer_move(x, y);
                let h = self.hit(x, y);
                if h != self.hovered {
                    self.hovered = h;
                    self.rebuild = true;
                    if h.is_some() {
                        Self::feedback(out, hand, 0.15, 15, SoundCue::Hover);
                    }
                }
            }
            PointerKind::Leave => {
                self.pressed = None;
                self.at = None;
                self.state.pointer_left(now);
                self.ui.pointer_leave();
                if self.hovered.take().is_some() {
                    self.rebuild = true;
                }
            }
            PointerKind::Down(Button::Primary) => {
                self.state.pointer_back();
                self.pressed = None;
                match self.hit(x, y) {
                    Some(Hit::Game(i)) => {
                        if let Some(g) = self.games.get(i).cloned() {
                            if g.idle() {
                                self.state.close();
                                self.pressed = g.app_id.filter(|_| !g.starting());
                                self.rebuild = true;
                                return;
                            }
                            self.state.click_icon(&g);
                            if g.quit {
                                Self::feedback(out, hand, 0.35, 20, SoundCue::Click);
                            }
                        }
                    }
                    Some(Hit::Button) => {
                        Self::feedback(out, hand, 0.35, 20, SoundCue::Click);
                        if let Some(id) = self.state.click_button() {
                            out.commands.push(quit_command(id));
                        }
                    }
                    None => self.state.close(),
                }
                self.rebuild = true;
            }
            PointerKind::Up(Button::Primary) => {
                let Some(app) = self.pressed.take() else { return };
                // The list may have changed meanwhile.
                let on = |g: &Game| g.idle() && !g.starting() && g.app_id == Some(app);
                if let Some(Hit::Game(i)) = self.hit(x, y)
                    && self.games.get(i).is_some_and(on)
                {
                    Self::feedback(out, hand, 0.35, 20, SoundCue::Click);
                    out.commands.push(launch_command(app));
                }
            }
            _ => {}
        }
    }

    pub fn advance_motion(&mut self, dt_ms: f32) {
        self.ui.advance_motion(dt_ms);
    }

    fn build(&mut self) {
        self.rebuild = false;
        let ui = &mut self.ui;
        ui.clear();
        self.cells.clear();
        self.button = None;
        let [disc, icon, gap, dot] = ["disc", "icon", "gap", "dot"].map(|d| ui.dim(&format!("app_dock.{d}")));
        let row = ui.add(ui.root(), Div::new().row().items(Align::CENTER).gap(gap).pad_ltrb(SIDE, PAD, SIDE, BELOW));
        let mut glass = ui.theme().glass("dock_disc", if self.over_game { 1.0 } else { 0.0 });
        glass.radii = Radii::all(disc * 0.5);
        glass.bevel_px = disc * 0.5;
        for g in &self.games {
            let active = !g.idle() || g.starting();
            let mut cell = Div::new().size(disc, disc).no_shrink().interactive();
            if active {
                cell = cell.glass(glass.clone()).hover(ui.fill("dock_hover")).press(ui.fill("dock_press"));
            }
            let c = ui.add(row, cell);
            let y = (disc - icon) * 0.5 - if active { 3.0 } else { 0.0 };
            // Steam's icons are square photos: round their corners.
            let plate = Div::new().size(icon, icon).abs(Some((disc - icon) * 0.5), Some(y), None, None).center().radius(ui.dim("radius.sm")).clip();
            let plate = ui.add(c, plate);
            match g.image() {
                Some(img) => ui.icon(plate, img, icon, None),
                None => ui.label(plate, &g.initial(), "dock_initial"),
            };
            if !g.idle() {
                let colour = if g.state == "focused" { "accent" } else { "running" };
                let shadow = Shadow { offset: [0.0, 0.0], blur: 3.0, spread: 0.0, color: ui.color(colour).with_alpha(0.55) };
                let place = Div::new().abs(Some((disc - dot) * 0.5), Some(disc - dot - 5.0), None, None);
                ui.add(c, place.size(dot, dot).radius(dot * 0.5).fill(ui.fill(colour)).shadow(shadow));
            }
            self.cells.push(c);
        }
        self.popup();
        if let Some((x, y)) = self.at {
            self.ui.pointer_move(x, y);
        }
    }

    /// The open menu, else the hovered game's tooltip, centred under its game.
    fn popup(&mut self) {
        let menu = self.state.menu.as_ref().and_then(|m| self.games.iter().position(|g| g.id == m.game && !g.idle()));
        let hovered = match self.hovered {
            Some(Hit::Game(i)) if i < self.games.len() => Some(i),
            _ => None,
        };
        let Some(i) = menu.or(hovered) else { return };
        let text = halcyon_ui::shorten(&self.games[i].tooltip(), TIP_CHARS);
        self.ui.layout();
        let r = self.ui.rect(self.cells[i]);
        let add = |ui: &mut Ui, left: f32| {
            let place = |top: f32| Div::new().abs(Some(left), Some(r.bottom() + top), None, None);
            if menu.is_none() {
                return (crate::tooltip(ui, ui.root(), place(crate::TIP_TOP), &text), None);
            }
            let look = place(crate::MENU_TOP).h(crate::MENU_H).pad(crate::MENU_PAD).row().items(Align::CENTER);
            let pop = ui.add(ui.root(), look.card(ui.theme(), 1.0).radius(ui.dim("radius.md")));
            let look = Div::new().h(crate::MENU_H - 2.0 * crate::MENU_PAD).pad_xy(ui.dim("space.md"), 0.0).center().radius(ui.dim("radius.sm"));
            let b = ui.button(pop, look.hover(ui.fill("hover_fill_strong")).press(ui.fill("press_fill")));
            ui.label(b, "Quit", "label_selected");
            (pop, Some(b))
        };
        // Measure, then centre it.
        let (probe, _) = add(&mut self.ui, 0.0);
        self.ui.layout();
        let w = self.ui.rect(probe).w;
        self.ui.remove(probe);
        let room = self.ui.rect(self.ui.root()).w - w;
        (_, self.button) = add(&mut self.ui, (r.x + (r.w - w) * 0.5).clamp(0.0, room.max(0.0)));
        self.ui.layout();
    }

    /// What the laser can hit: the row and the open menu. The rest is only room.
    fn regions(&self) -> impl Iterator<Item = Primitive> {
        let row = crate::model::hull(self.cells.iter().map(|c| self.ui.rect(*c)));
        row.into_iter().chain(self.button.map(|b| self.ui.rect(b))).map(Primitive::InputRegion)
    }

    /// The panel's pose: the first disc under the app dock's first, right below the room for that
    /// dock's tooltips, a hair in front of it.
    pub fn pose(l: &Launcher, size: [f32; 2]) -> Pose {
        let x = l.left - SIDE * MM + size[0] * MM * 0.5;
        let y = l.bottom + PAD * MM - size[1] * MM * 0.5;
        Pose { pos: [x, y, l.z + 0.002], rot: [0.0, 0.0, 0.0, 1.0] }
    }

    /// Per update: the menu's leave timer and the panel (removed without games).
    pub fn output(&mut self, launcher: Option<Launcher>, now: u64, out: &mut Output) {
        if self.state.tick(now) {
            self.rebuild = true;
        }
        if self.games.is_empty() {
            if self.sent.take().is_some() {
                out.panels.push(PanelUpdate::Remove { id: PANEL });
            }
            self.state.close();
            self.hovered = None;
            return;
        }
        let Some(l) = launcher else { return };
        let moved = self.last_launcher != Some(l);
        self.last_launcher = Some(l);
        if self.rebuild || self.sent.is_none() {
            self.build();
        }
        let dl = self.ui.update().cloned().or_else(|| self.sent.is_none().then(|| self.ui.current().cloned()).flatten());
        if let Some(mut dl) = dl {
            dl.prims.extend(self.regions());
            let pose = Self::pose(&l, dl.size);
            let size = dl.size;
            if self.sent.is_none_or(|(_, s)| s != size) {
                out.panels.push(PanelUpdate::Set {
                    id: PANEL,
                    desc: PanelDesc { width_m: size[0] * MM, placement: Placement::Anchor(pose), display: dl, interactive: true, accepts: Vec::new() },
                });
                self.sent = Some((pose, size));
                return;
            }
            out.panels.push(PanelUpdate::Display { id: PANEL, display: dl });
        }
        if let Some((pose, size)) = self.sent {
            let want = Self::pose(&l, size);
            if moved && want != pose {
                out.panels.push(PanelUpdate::Place { id: PANEL, placement: Placement::Anchor(want) });
                self.sent = Some((want, size));
            }
        }
    }

    /// Centre of a game's icon or of the menu button, in panel px (tests).
    pub fn center_of(&mut self, game: Option<usize>) -> Option<(f32, f32)> {
        self.ui.layout();
        let id = match game {
            Some(i) => *self.cells.get(i)?,
            None => self.button?,
        };
        let r = self.ui.rect(id);
        Some((r.x + r.w * 0.5, r.y + r.h * 0.5))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn games_json() -> String {
        serde_json::json!([
            {"id": 7, "name": "Example Game", "state": "focused", "app_id": 424242, "icon": "steam:424242", "icon_ok": true, "quit": true},
            {"id": 9, "name": "some tool", "state": "active", "app_id": null, "icon": "", "icon_ok": false, "quit": false}
        ])
        .to_string()
    }

    fn launcher() -> Launcher {
        Launcher { left: -0.3, center_x: 0.0, bottom: -0.52, z: -0.35 }
    }

    #[test]
    fn parse_and_model() {
        let g = parse_games(&games_json()).unwrap();
        assert_eq!(g[0].image(), Some("steam:424242"));
        assert_eq!(g[1].image(), None);
        assert_eq!(g[1].initial(), "S");
        assert_eq!(g[0].tooltip(), "Example Game");
        assert_eq!(parse_games(r#"[{"id":1,"name":""}]"#).unwrap()[0].tooltip(), "VR app");
        assert!(parse_games("{").is_err());
        assert!(parse_games("[]").unwrap().is_empty());
    }

    #[test]
    fn menu_needs_a_quittable_game_and_quits_at_once() {
        let g = parse_games(&games_json()).unwrap();
        let mut m = MenuState::default();
        m.click_icon(&g[1]);
        assert_eq!(m.menu, None, "no reliable match: no menu");
        m.click_icon(&g[0]);
        assert_eq!(m.menu.as_ref().map(|m| m.game), Some(7));
        assert_eq!(m.click_button(), Some(7));
        assert_eq!(m.menu, None);
        assert_eq!(m.click_button(), None, "nothing open");
        // Clicking the icon again closes the menu.
        m.click_icon(&g[0]);
        m.click_icon(&g[0]);
        assert_eq!(m.menu, None);
    }

    #[test]
    fn menu_closes_when_the_game_goes_or_the_pointer_stays_away() {
        let mut g = parse_games(&games_json()).unwrap();
        let mut m = MenuState::default();
        m.click_icon(&g[0]);
        g[0].quit = false;
        m.games_changed(&g);
        assert_eq!(m.menu, None, "no longer identifiable");
        g[0].quit = true;
        m.click_icon(&g[0]);
        m.pointer_left(100);
        assert!(!m.tick(100 + LEAVE_GRACE_NS - 1));
        m.pointer_back();
        assert!(!m.tick(100 + LEAVE_GRACE_NS * 2), "came back in time");
        m.pointer_left(5_000_000_000);
        assert!(m.tick(5_000_000_000 + LEAVE_GRACE_NS));
        assert_eq!(m.menu, None);
        m.click_icon(&g[0]);
        m.games_changed(&[]);
        assert_eq!(m.menu, None);
    }

    #[test]
    fn quit_command_is_a_host_call_by_session_id() {
        let c = quit_command(7);
        assert_eq!(c.kind, CommandKind::Host { name: "games.quit".into(), args_json: r#"{"id":7}"#.into() });
    }

    fn panel_size(out: &Output) -> Option<[f32; 2]> {
        out.panels.iter().find_map(|p| match p {
            PanelUpdate::Set { id: PANEL, desc } => Some(desc.display.size),
            _ => None,
        })
    }

    #[test]
    fn panel_only_with_games_and_click_flow() {
        let mut d = SubDock::new();
        let mut out = Output::default();
        d.output(Some(launcher()), 0, &mut out);
        assert!(out.panels.is_empty(), "no games: no panel");
        d.set_games(&games_json()).unwrap();
        let mut out = Output::default();
        d.output(Some(launcher()), 0, &mut out);
        let size = panel_size(&out).expect("panel set");
        // The first disc is under the app dock's first, which is at the launcher's left edge.
        let Some(PanelUpdate::Set { desc, .. }) = out.panels.first() else { panic!() };
        let Placement::Anchor(p) = desc.placement else { panic!() };
        let r = d.ui.rect(d.cells[0]);
        assert!((p.pos[0] + (r.x - size[0] * 0.5) * MM - -0.3).abs() < 1e-5);
        assert!((p.pos[1] + (size[1] * 0.5 - r.y) * MM - -0.52).abs() < 1e-5);

        // Hover, menu and Quit: the panel stays as it is and where it is, and so do the discs.
        let still = |d: &SubDock, out: &Output| {
            assert!(!out.panels.is_empty(), "drawn anew");
            assert!(out.panels.iter().all(|p| matches!(p, PanelUpdate::Display { display, .. } if display.size == size)), "{:?}", out.panels);
            assert_eq!(d.ui.rect(d.cells[0]), r);
        };
        let (x, y) = d.center_of(Some(0)).unwrap();
        let mut out = Output::default();
        d.pointer(Hand::Right, x, y, PointerKind::Enter, 0, &mut out);
        assert!(out.commands.iter().any(|c| matches!(c.kind, CommandKind::Sound { cue: SoundCue::Hover, .. })));
        d.output(Some(launcher()), 0, &mut out);
        still(&d, &out);
        let mut out = Output::default();
        d.pointer(Hand::Right, x, y, PointerKind::Down(Button::Primary), 0, &mut out);
        d.output(Some(launcher()), 0, &mut out);
        still(&d, &out);
        assert!(d.state.menu.is_some());
        let (bx, by) = d.center_of(None).expect("menu button");
        let mut out = Output::default();
        d.pointer(Hand::Right, bx, by, PointerKind::Down(Button::Primary), 0, &mut out);
        let host: Vec<_> = out.commands.iter().filter(|c| matches!(c.kind, CommandKind::Host { .. })).collect();
        assert_eq!(host.len(), 1, "quits at once");
        assert_eq!(host[0].kind, quit_command(7).kind);

        // The unidentified game: a click opens nothing.
        let (x2, y2) = d.center_of(Some(1)).unwrap();
        let mut out = Output::default();
        d.pointer(Hand::Right, x2, y2, PointerKind::Down(Button::Primary), 0, &mut out);
        assert_eq!(d.state.menu, None);
        assert!(out.commands.is_empty());

        // Games gone: the panel is removed.
        d.set_games("[]").unwrap();
        let mut out = Output::default();
        d.output(Some(launcher()), 0, &mut out);
        assert!(out.panels.iter().any(|p| matches!(p, PanelUpdate::Remove { id: PANEL })));
    }

    fn with_recent(state: &str) -> String {
        let mut v: serde_json::Value = serde_json::from_str(&games_json()).unwrap();
        for (app, name) in [(10, "First"), (11, "Second")] {
            v.as_array_mut().unwrap().push(serde_json::json!({"id": 0, "name": name, "state": if app == 10 { state } else { "recent" }, "app_id": app, "icon": "", "icon_ok": false, "quit": false}));
        }
        v.to_string()
    }

    fn act(d: &mut SubDock, at: (f32, f32), kind: PointerKind) -> Vec<CommandKind> {
        let mut out = Output::default();
        d.pointer(Hand::Right, at.0, at.1, kind, 0, &mut out);
        d.output(Some(launcher()), 0, &mut out);
        out.commands.into_iter().map(|c| c.kind).filter(|k| matches!(k, CommandKind::Host { .. })).collect()
    }

    #[test]
    fn a_game_that_does_not_run_is_launched_on_the_release() {
        use PointerKind::{Down, Leave, Up};
        let mut d = SubDock::new();
        d.set_games(&with_recent("recent")).unwrap();
        d.output(Some(launcher()), 0, &mut Output::default());
        let at = |d: &mut SubDock, i| d.center_of(Some(i)).unwrap();
        let first = at(&mut d, 2);
        assert!(act(&mut d, first, Down(Button::Primary)).is_empty());
        assert!(d.state.menu.is_none());
        assert_eq!(act(&mut d, first, Up(Button::Primary)), [launch_command(10).kind]);
        assert!(act(&mut d, first, Up(Button::Primary)).is_empty(), "once");
        // Let go elsewhere, or off the row: not meant.
        let second = at(&mut d, 3);
        act(&mut d, first, Down(Button::Primary));
        assert!(act(&mut d, second, Up(Button::Primary)).is_empty());
        act(&mut d, first, Down(Button::Primary));
        act(&mut d, first, Leave);
        assert!(act(&mut d, first, Up(Button::Primary)).is_empty());
        // It is starting: not a second time.
        d.set_games(&with_recent("starting")).unwrap();
        d.output(Some(launcher()), 0, &mut Output::default());
        assert_eq!(d.games[2].tooltip(), "Starting First");
        let first = at(&mut d, 2);
        act(&mut d, first, Down(Button::Primary));
        assert!(act(&mut d, first, Up(Button::Primary)).is_empty());
    }

    #[test]
    fn the_exit_menu_stays_after_a_click_and_after_a_long_press() {
        for held in [50_000_000, 2_000_000_000] {
            let mut d = SubDock::new();
            d.set_games(&with_recent("recent")).unwrap();
            d.output(Some(launcher()), 0, &mut Output::default());
            let (x, y) = d.center_of(Some(0)).unwrap();
            d.pointer(Hand::Right, x, y, PointerKind::Down(Button::Primary), 0, &mut Output::default());
            d.output(Some(launcher()), held, &mut Output::default());
            let (x, y) = d.center_of(Some(0)).unwrap();
            let mut out = Output::default();
            d.pointer(Hand::Right, x, y, PointerKind::Up(Button::Primary), held, &mut out);
            d.output(Some(launcher()), held, &mut out);
            assert_eq!(d.state.menu.as_ref().map(|m| m.game), Some(7));
            assert!(!out.commands.iter().any(|c| matches!(c.kind, CommandKind::Host { .. })));
        }
    }

    #[test]
    fn long_names_fit_beside_the_first_and_last_disc() {
        let mut d = SubDock::new();
        let game = |app: u32| serde_json::json!({"id": 0, "name": "Wondrous Worlds of Wonder Remastered", "state": "recent", "app_id": app});
        d.set_games(&serde_json::json!([game(1), game(2)]).to_string()).unwrap();
        d.output(Some(launcher()), 0, &mut Output::default());
        for i in [0, 1] {
            let (x, y) = d.center_of(Some(i)).unwrap();
            let mut out = Output::default();
            d.pointer(Hand::Right, x, y, PointerKind::Move, 0, &mut out);
            d.output(Some(launcher()), 0, &mut out);
            assert!(out.panels.iter().all(|p| matches!(p, PanelUpdate::Display { .. })));
        }
    }

    #[test]
    fn hiding_closes_the_menu() {
        let mut d = SubDock::new();
        d.set_games(&games_json()).unwrap();
        d.output(Some(launcher()), 0, &mut Output::default());
        let (x, y) = d.center_of(Some(0)).unwrap();
        d.pointer(Hand::Left, x, y, PointerKind::Down(Button::Primary), 0, &mut Output::default());
        assert!(d.state.menu.is_some());
        d.hidden();
        assert!(d.state.menu.is_none());
    }
}
