//! The status row above the main window's top-left corner: a light clock, the date, a bar per
//! device that fills with its charge (the headset's is wide, then the controllers, then the
//! trackers) and one for the graphics memory in use. No backing panel: it floats on a soft shadow.
//! Pointing at it opens a card above with the names and numbers.
//!
//! Batteries come from the host (`system.batteries`, read through libmonado or SteamVR); a device
//! that reports none is left out. A charge of 20% or less turns amber and shows its number. The
//! memory (`system.gpu`) turns amber when it gets tight and red when nearly full, and is left out
//! when the host has no figures. The system memory is only in the card.

use halcyon_l10n::{FluentArgs, Language};
use halcyon_proto::display::{Primitive, Rect};
use halcyon_proto::{Command, CommandId, CommandKind, Output, PanelDesc, PanelId, PanelUpdate, Placement, PointerKind, Pose};
use halcyon_ui::{AlignItemsReexport as Align, Div, Fonts, Id, PanelSize, Theme, Ui};
use serde::Deserialize;

pub const PANEL: PanelId = PanelId(4);
/// The card with the numbers; the host draws it with the other small panels (panels/module_panels.rs).
pub const CARD: PanelId = PanelId(11);
/// Metres per panel px.
const MM: f32 = 0.001;
/// The card is so far above the row, and in front of the media bars, metres.
const CARD_GAP_M: f32 = 0.014;
const CARD_RISE_M: f32 = 0.03;
/// Gap between the row's bottom and the main window's top, metres.
pub const GAP_M: f32 = 0.020;
/// How often the batteries are asked for.
const POLL_NS: u64 = 20_000_000_000;
pub const LOW_PERCENT: u8 = 20;
/// How often the graphics memory is asked for.
const MEMORY_POLL_NS: u64 = 2_000_000_000;
/// How far the baseline of a line of text (Inter) lies below its middle, in text sizes.
const BASELINE: f32 = 0.364;
/// Percent of the graphics memory in use from which the bar is amber, then red.
const TIGHT_PERCENT: u64 = 80;
const FULL_PERCENT: u64 = 92;
const GIB: u64 = 1 << 30;

/// Graphics or system memory as it is shown, so that it is only drawn anew when that changes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Memory {
    percent: u64,
    used_gb: u64,
    total_gb: u64,
}

impl Memory {
    /// The graphics memory and the system memory in the host's answer.
    fn parse(json: &str) -> (Option<Self>, Option<Self>) {
        let v: serde_json::Value = serde_json::from_str(json).unwrap_or_default();
        (Self::of(&v["vram_used"], &v["vram_total"]), Self::of(&v["mem_used"], &v["mem_total"]))
    }

    fn of(used: &serde_json::Value, total: &serde_json::Value) -> Option<Self> {
        let (used, total) = (used.as_u64()?, total.as_u64().filter(|t| *t > 0)?);
        let gb = |b: u64| (b + GIB / 2) / GIB;
        Some(Memory { percent: (used.min(total) as u128 * 100 / total as u128) as u64, used_gb: gb(used), total_gb: gb(total) })
    }

    /// Theme names of the bar's colour and of its empty part.
    fn look(&self) -> (&'static str, &'static str) {
        match self.percent {
            FULL_PERCENT.. => ("danger", "memory_track_full"),
            TIGHT_PERCENT.. => ("battery_low", "battery_track_low"),
            _ => ("rail_icon", "battery_track"),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct Battery {
    pub role: String,
    pub percent: u8,
    #[serde(default)]
    pub charging: bool,
}

impl Battery {
    /// Headset, controllers, trackers: the order and the groups of the bars.
    fn group(&self) -> u8 {
        match self.role.as_str() {
            "head" => 0,
            "left" | "right" => 1,
            _ => 2,
        }
    }
    fn look(&self) -> (&'static str, &'static str) {
        if self.low() { ("battery_low", "battery_track_low") } else { ("rail_icon", "battery_track") }
    }
    pub fn low(&self) -> bool {
        self.percent <= LOW_PERCENT && !self.charging
    }
}

pub fn parse_batteries(json: &str) -> Vec<Battery> {
    let mut all: Vec<Battery> = serde_json::from_str(json).unwrap_or_default();
    all.sort_by_key(|b| (b.group(), b.role == "right"));
    all
}

/// The status strip’s date in local time.
fn date_text(language: Language, unix_s: i64, utc_offset_s: i32) -> String {
    let days = (unix_s + utc_offset_s as i64).div_euclid(86_400);
    // 1970-01-01 was a Thursday.
    let weekday = ["status-thu", "status-fri", "status-sat", "status-sun", "status-mon", "status-tue", "status-wed"][days.rem_euclid(7) as usize];
    // Civil date from days since the epoch (proleptic Gregorian).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let mut args = FluentArgs::new();
    args.set("weekday", language.text(weekday));
    args.set("day", day);
    args.set("month", month);
    language.message("status-date", Some(&args)).into_owned()
}

pub struct Status {
    ui: Ui,
    card: Ui,
    /// The laser is on the row.
    pointed: bool,
    card_rebuild: bool,
    card_sent: Option<(Pose, [f32; 2])>,
    clock: Option<Id>,
    date: Option<Id>,
    batteries: Vec<Battery>,
    time: (i64, i32),
    /// With AM and PM.
    twelve: bool,
    language: Language,
    rebuild: bool,
    sent: Option<(Pose, [f32; 2])>,
    next_poll: u64,
    pending: Option<CommandId>,
    memory: Option<Memory>,
    /// The system memory, only in the card.
    ram: Option<Memory>,
    next_memory: u64,
    pending_memory: Option<CommandId>,
}

impl Status {
    pub fn new() -> Self {
        Status {
            ui: Ui::new(Theme::default(), Fonts::embedded(), PanelSize::Fit),
            card: Ui::new(Theme::default(), Fonts::embedded(), PanelSize::Fit),
            pointed: false,
            card_rebuild: true,
            card_sent: None,
            clock: None,
            date: None,
            batteries: Vec::new(),
            time: (0, 0),
            twelve: false,
            language: Language::En,
            rebuild: true,
            sent: None,
            next_poll: 0,
            pending: None,
            memory: None,
            ram: None,
            next_memory: 0,
            pending_memory: None,
        }
    }

    pub fn set_theme(&mut self, toml: &str) {
        let r = if toml.trim().is_empty() { Ok(self.ui.set_theme(Theme::default())) } else { self.ui.reload_theme(toml) };
        if r.unwrap_or(false) {
            self.clock = None;
            self.date = None;
            self.rebuild = true;
        }
        let r = if toml.trim().is_empty() { Ok(self.card.set_theme(Theme::default())) } else { self.card.reload_theme(toml) };
        self.card_rebuild |= r.unwrap_or(false);
    }

    /// The laser on [`PANEL`].
    pub fn pointer(&mut self, kind: PointerKind) {
        self.pointed = kind != PointerKind::Leave;
    }

    pub fn hidden(&mut self) {
        self.pointed = false;
    }

    pub fn set_language(&mut self, language: Language) {
        self.language = language;
        self.set_time(self.time.0, self.time.1);
    }

    /// The desktop's clock format, "12h" or "24h".
    pub fn set_format(&mut self, format: &str) {
        self.twelve = format == "12h";
        self.set_time(self.time.0, self.time.1);
    }

    pub fn set_time(&mut self, unix_s: i64, utc_offset_s: i32) {
        self.time = (unix_s, utc_offset_s);
        self.card_rebuild = true;
        if let Some(c) = self.clock {
            self.ui.set_text(c, &crate::model::clock_text(self.language, self.twelve, unix_s, utc_offset_s));
        }
        if let Some(d) = self.date {
            self.ui.set_text(d, &date_text(self.language, unix_s, utc_offset_s));
        }
    }

    pub fn batteries(&self) -> &[Battery] {
        &self.batteries
    }

    /// Asks the host for what is due, one thing at a time; `id` is the command id to use.
    pub fn poll(&mut self, now_ns: u64, id: CommandId, visible: bool, out: &mut Output) -> bool {
        if self.poll_batteries(now_ns, id, out) {
            return true;
        }
        if !visible || now_ns < self.next_memory || self.pending_memory.is_some() {
            return false;
        }
        self.next_memory = now_ns + MEMORY_POLL_NS;
        self.pending_memory = Some(id);
        out.commands.push(Command { id, kind: CommandKind::Host { name: "system.gpu".into(), args_json: "{}".into() } });
        true
    }

    fn poll_batteries(&mut self, now_ns: u64, id: CommandId, out: &mut Output) -> bool {
        if now_ns < self.next_poll || self.pending.is_some() {
            return false;
        }
        self.next_poll = now_ns + POLL_NS;
        self.pending = Some(id);
        out.commands.push(Command { id, kind: CommandKind::Host { name: "system.batteries".into(), args_json: "{}".into() } });
        true
    }

    /// A command result; true when it was for this row.
    pub fn result(&mut self, id: CommandId, body: Option<&str>) -> bool {
        if self.pending_memory == Some(id) {
            self.pending_memory = None;
            let (vram, ram) = body.map(Memory::parse).unwrap_or_default();
            if vram != self.memory {
                self.memory = vram;
                (self.rebuild, self.card_rebuild) = (true, true);
            }
            if ram != self.ram {
                self.ram = ram;
                self.card_rebuild = true;
            }
            return true;
        }
        if self.pending != Some(id) {
            return false;
        }
        self.pending = None;
        let new = body.map(parse_batteries).unwrap_or_default();
        if new != self.batteries {
            self.batteries = new;
            (self.rebuild, self.card_rebuild) = (true, true);
        }
        true
    }

    fn build(&mut self) {
        self.rebuild = false;
        let ui = &mut self.ui;
        ui.clear();
        let halo = ui.theme().shadow("status");
        let floating = |div: Div| match halo {
            Some(h) => div.shadow(h).radius(8.0),
            None => div,
        };
        let root = ui.root();
        let row = ui.add(root, Div::new().row().items(Align::CENTER).gap(ui.dim("status.gap")).pad(ui.dim("status.pad")));
        let time = ui.add(row, floating(Div::new()));
        self.clock = Some(ui.label(time, &crate::model::clock_text(self.language, self.twelve, self.time.0, self.time.1), "status_clock"));
        // The row centres its parts; the date goes lower, to stand on the clock's baseline.
        // In whole pixels, as the layout rounds.
        let drop = (ui.text_style("status_clock").size - ui.text_style("status_date").size) * BASELINE;
        let lowered = ui.add(row, Div::new().pad_ltrb(0.0, (2.0 * drop).ceil(), 0.0, 0.0));
        let date = ui.add(lowered, floating(Div::new()));
        self.date = Some(ui.label(date, &date_text(self.language, self.time.0, self.time.1), "status_date"));
        let [h, w, head_w, gap, group, radius] = ["bar_h", "bar_w", "bar_head_w", "bar_gap", "bar_group", "bar_radius"].map(|d| ui.dim(&format!("status.{d}")));
        if !self.batteries.is_empty() {
            let bars = ui.add(row, floating(Div::new().row().items(Align::CENTER)));
            let [hand_w, hand_h] = ["hand_w", "hand_h"].map(|d| ui.dim(&format!("status.{d}")));
            for (i, part) in self.batteries.chunk_by(|a, b| a.group() == b.group()).enumerate() {
                let hands = part[0].group() == 1;
                let space = if i == 0 { 0.0 } else { group };
                // The controllers lie on their side, left over right: two upright bars are a pause sign.
                let set = Div::new().no_shrink().gap(gap).margin_ltrb(space, 0.0, 0.0, 0.0);
                let set = ui.add(bars, if hands { set.col() } else { set.row() });
                for b in part {
                    let (ink, track) = b.look();
                    let part = f32::from(b.percent.min(100)) / 100.0;
                    if hands {
                        let line = ui.add(set, Div::new().row().items(Align::CENTER).h(hand_h).gap(5.0));
                        let bar = ui.add(line, Div::new().row().size(hand_w, hand_h).no_shrink().radius(radius).fill(ui.fill(track)));
                        ui.add(bar, Div::new().size((hand_w * part).max(radius), hand_h).radius(radius).fill(ui.fill(ink)));
                        if b.low() {
                            ui.label(line, &format!("{}%", b.percent), "status_low");
                        }
                        continue;
                    }
                    let width = if b.group() == 0 { head_w } else { w };
                    let cell = ui.add(set, Div::new().size(width, h).no_shrink().radius(radius).fill(ui.fill(track)));
                    ui.add(cell, Div::new().abs(Some(0.0), None, None, Some(0.0)).size(width, (h * part).max(radius)).radius(radius).fill(ui.fill(ink)));
                    if b.low() {
                        // Wider than its bar: centred above it, clear of the layout.
                        let tag = ui.add(cell, Div::new().row().center().abs(Some(width * 0.5 - 22.0), None, None, Some(h)).size(44.0, 19.0));
                        ui.label(tag, &format!("{}%", b.percent), "status_low");
                    }
                }
            }
        }
        if let Some(m) = &self.memory {
            let (ink, track) = m.look();
            let part = ui.add(row, floating(Div::new().col().gap(1.0)));
            let mut name = ui.text_style("status_side");
            name.color = ui.color(ink);
            ui.label_styled(part, "VRAM", name, 0.0, false);
            Self::level(ui, part, Div::new().w(ui.dim("status.memory_w")), m.percent, ink, track);
        }
    }

    fn level(ui: &mut Ui, parent: Id, div: Div, percent: u64, ink: &str, track: &str) {
        let (h, radius) = (ui.dim("status.memory_h"), ui.dim("status.bar_radius"));
        let bar = ui.add(parent, div.row().h(h).radius(radius).fill(ui.fill(track)));
        ui.add(bar, Div::new().h(h).w_pct(percent.clamp(3, 100) as f32 / 100.0).radius(radius).fill(ui.fill(ink)));
    }

    /// A line of the card: a name, a bar, and the number at the right edge.
    fn card_line(ui: &mut Ui, card: Id, name: &str, percent: u64, number: &str, (ink, track): (&str, &str)) {
        let mut style = ui.text_style("status_card");
        style.color = ui.color(ink);
        let row = ui.add(card, Div::new().row().items(Align::CENTER).w_pct(1.0));
        let left = ui.add(row, Div::new().row().w(ui.dim("status.card_name_w")).no_shrink());
        ui.label_styled(left, name, style.clone(), 0.0, false);
        Self::level(ui, row, Div::new().w(0.0).grow(1.0), percent, ink, track);
        let right = ui.add(row, Div::new().row().w(ui.dim("status.card_number_w")).no_shrink());
        ui.add(right, Div::new().w(0.0).grow(1.0));
        ui.label_styled(right, number, style, 0.0, false);
    }

    /// The date, every device with its charge, and the graphics and system memory in numbers.
    fn build_card(&mut self) {
        self.card_rebuild = false;
        let ui = &mut self.card;
        ui.clear();
        let width = ui.dim("status.card_w");
        let margin = ui.dim("space.lg");
        let root = ui.root();
        let outer = ui.add(root, Div::new().pad(margin));
        let card = ui.add(outer, Div::new().col().w(width).pad(ui.dim("space.lg")).gap(ui.dim("space.md")).card(ui.theme(), 0.0));
        ui.label(card, &date_text(self.language, self.time.0, self.time.1), "card_title");
        let mut trackers = 0;
        for b in &self.batteries {
            let name = match b.role.as_str() {
                "head" => self.language.text("status-headset").into_owned(),
                "left" => self.language.text("status-left").into_owned(),
                "right" => self.language.text("status-right").into_owned(),
                _ => {
                    trackers += 1;
                    let mut args = FluentArgs::new();
                    args.set("number", trackers);
                    self.language.message("status-tracker", Some(&args)).into_owned()
                }
            };
            Self::card_line(ui, card, &name, b.percent.into(), &format!("{}%", b.percent), b.look());
        }
        let memories = [("VRAM", &self.memory), ("RAM", &self.ram)];
        if !self.batteries.is_empty() && memories.iter().any(|(_, m)| m.is_some()) {
            let rule = ui.fill("card_rule");
            ui.add(card, Div::new().h(ui.dim("border.hair")).w_pct(1.0).fill(rule).no_shrink());
        }
        for (name, m) in memories.into_iter().filter_map(|(name, m)| Some((name, m.as_ref()?))) {
            Self::card_line(ui, card, name, m.percent, &format!("{} / {} GB", m.used_gb, m.total_gb), m.look());
        }
    }

    fn output_card(&mut self, frame: &crate::model::MainFrame, row_top: f32, visible: bool, out: &mut Output) {
        if !visible || !self.pointed || self.batteries.is_empty() && self.memory.is_none() && self.ram.is_none() {
            if self.card_sent.take().is_some() {
                out.panels.push(PanelUpdate::Remove { id: CARD });
            }
            return;
        }
        if self.card_rebuild {
            self.build_card();
        }
        let changed = self.card.update().is_some();
        let Some(display) = self.card.current() else { return };
        let size = display.size;
        let margin = self.card.dim("space.lg") * MM;
        let mut pose = frame.attach(frame.left() - margin, row_top + CARD_GAP_M - margin, glam::Vec2::from_array(size) * MM, -1.0, -1.0);
        pose.pos[2] += CARD_RISE_M;
        if changed || self.card_sent != Some((pose, size)) {
            out.panels.push(PanelUpdate::Set {
                id: CARD,
                desc: PanelDesc { width_m: size[0] * MM, placement: Placement::Anchor(pose), display: display.clone(), interactive: false, accepts: Vec::new() },
            });
        }
        self.card_sent = Some((pose, size));
    }

    /// The row's panel, its bottom-left corner over the main window's top-left corner.
    pub fn output(&mut self, frame: &crate::model::MainFrame, visible: bool, out: &mut Output) {
        if !visible {
            if self.sent.take().is_some() {
                out.panels.push(PanelUpdate::Remove { id: PANEL });
            }
            self.output_card(frame, 0.0, false, out);
            return;
        }
        if self.rebuild {
            self.build();
        }
        let dl = self.ui.update().cloned().or_else(|| self.sent.is_none().then(|| self.ui.current().cloned()).flatten());
        let size = dl.as_ref().map(|d| d.size).or(self.sent.map(|s| s.1));
        let Some(size) = size else { return };
        let m = glam::Vec2::new(size[0], size[1]) * MM;
        let pad = self.ui.dim("status.pad") * MM;
        // The panel's padding sits outside the window's edge so the text lines up with it.
        let pose = frame.attach(frame.left() - pad, frame.top() + GAP_M - pad, m, -1.0, -1.0);
        match dl {
            Some(mut dl) => {
                // An invisible backing over the row, so the laser stops at it rather than passing through.
                let pad = self.ui.dim("status.pad");
                dl.prims.push(Primitive::InputRegion(Rect::new(
                    pad,
                    pad,
                    (dl.size[0] - 2.0 * pad).max(0.0),
                    (dl.size[1] - 2.0 * pad).max(0.0),
                )));
                if self.sent.is_none_or(|(_, s)| s != dl.size) {
                    out.panels.push(PanelUpdate::Set {
                        id: PANEL,
                        desc: PanelDesc { width_m: m.x, placement: Placement::Anchor(pose), display: dl, interactive: true, accepts: Vec::new() },
                    });
                } else {
                    out.panels.push(PanelUpdate::Display { id: PANEL, display: dl });
                    if self.sent.is_some_and(|(p, _)| p != pose) {
                        out.panels.push(PanelUpdate::Place { id: PANEL, placement: Placement::Anchor(pose) });
                    }
                }
            }
            None => {
                if self.sent.is_some_and(|(p, _)| p != pose) {
                    out.panels.push(PanelUpdate::Place { id: PANEL, placement: Placement::Anchor(pose) });
                }
            }
        }
        self.sent = Some((pose, size));
        self.output_card(frame, frame.top() + GAP_M - 2.0 * pad + m.y, visible, out);
    }

    /// Forget what was sent (after a host restart or state restore).
    pub fn resend(&mut self) {
        (self.sent, self.card_sent) = (None, None);
        (self.rebuild, self.card_rebuild) = (true, true);
    }
}

impl Default for Status {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dates() {
        assert_eq!(date_text(Language::En, 0, 0), "Thu 1 Jan");
        assert_eq!(date_text(Language::Ja, 0, 0), "1月1日（木）");
        // 2026-12-19 12:00 UTC
        assert_eq!(date_text(Language::En, 1_797_681_600, 0), "Sat 19 Dec");
        assert_eq!(date_text(Language::En, 1_797_724_799, 3600), "Sun 20 Dec", "local time");
    }

    #[test]
    fn batteries_parse_and_poll() {
        let v = parse_batteries(r#"[{"role":"head","percent":68,"charging":false},{"role":"right","percent":14,"charging":false}]"#);
        assert_eq!(v.len(), 2);
        assert!(v[1].low() && !v[0].low());
        let all = parse_batteries(r#"[{"role":"tracker","percent":50},{"role":"right","percent":50},{"role":"left","percent":50},{"role":"head","percent":50}]"#);
        assert_eq!(all.iter().map(|b| b.role.as_str()).collect::<Vec<_>>(), ["head", "left", "right", "tracker"], "whatever order they connected in");
        let mut s = Status::new();
        let mut out = Output::default();
        assert!(s.poll(0, CommandId(7), true, &mut out));
        assert!(s.poll(1, CommandId(8), true, &mut out), "the graphics memory");
        assert!(!s.poll(2, CommandId(9), true, &mut out), "each only once at a time");
        assert!(s.result(CommandId(7), Some(r#"[{"role":"left","percent":90}]"#)));
        assert_eq!(s.batteries().len(), 1);
        assert!(!s.poll(1_000, CommandId(9), true, &mut out), "next poll in 20 s");
        assert!(s.result(CommandId(8), Some(r#"{"busy":3,"vram_used":21474836480,"vram_total":25753026560,"mem_used":17179869184,"mem_total":68719476736}"#)));
        assert_eq!(s.memory, Some(Memory { percent: 83, used_gb: 20, total_gb: 24 }));
        assert_eq!(s.ram, Some(Memory { percent: 25, used_gb: 16, total_gb: 64 }));
        assert!(!s.poll(MEMORY_POLL_NS, CommandId(9), true, &mut out) && s.poll(MEMORY_POLL_NS + 1, CommandId(9), true, &mut out));
        assert!(s.result(CommandId(9), Some("null")) && s.memory.is_none() && s.ram.is_none(), "no figures, no bar");
        let frame = crate::model::MainFrame::default();
        s.output(&frame, true, &mut out);
        assert!(out.panels.iter().any(|p| matches!(p, PanelUpdate::Set { id: PANEL, .. })));
    }

    #[test]
    fn pointing_at_the_row_opens_a_card_with_the_numbers_above_it() {
        let frame = crate::model::MainFrame::default();
        let mut s = Status::new();
        let mut out = Output::default();
        s.pointer(PointerKind::Enter);
        s.output(&frame, true, &mut out);
        assert!(out.panels.iter().all(|p| !matches!(p, PanelUpdate::Set { id: CARD, .. })), "nothing to tell");
        s.batteries = parse_batteries(r#"[{"role":"head","percent":82},{"role":"left","percent":64},{"role":"right","percent":18},{"role":"waist","percent":90}]"#);
        (s.memory, s.ram) = Memory::parse(r#"{"vram_used":50,"vram_total":100,"mem_used":30,"mem_total":100}"#);
        s.resend();
        let mut out = Output::default();
        s.output(&frame, true, &mut out);
        let bottom_and_top = |id: PanelId| out.panels.iter().find_map(|p| match p {
            PanelUpdate::Set { id: i, desc } if *i == id => {
                let Placement::Anchor(pose) = desc.placement else { panic!() };
                let half = desc.display.size[1] * MM * 0.5;
                Some((pose.pos[1] - half, pose.pos[1] + half, desc.interactive))
            }
            _ => None,
        }).expect("both panels");
        let (row, card) = (bottom_and_top(PANEL), bottom_and_top(CARD));
        // Without the paddings around the texts and the card.
        assert!(card.0 + s.card.dim("space.lg") * MM > row.1 - s.ui.dim("status.pad") * MM, "{card:?} above {row:?}");
        assert!(row.2 && !card.2, "the laser stays on the row");
        s.pointer(PointerKind::Leave);
        let mut out = Output::default();
        s.output(&frame, true, &mut out);
        assert!(matches!(out.panels[..], [PanelUpdate::Remove { id: CARD }]));
    }

    #[test]
    fn the_system_memory_is_only_in_the_card() {
        let frame = crate::model::MainFrame::default();
        let mut s = Status::new();
        s.pointer(PointerKind::Enter);
        let send = |s: &mut Status, at: u64, body: &str| {
            assert!(s.poll_batteries(at, CommandId(1), &mut Output::default()) == (at == 0));
            assert!(s.result(CommandId(1), Some("[]")) == (at == 0));
            assert!(s.poll(at, CommandId(2), true, &mut Output::default()) && s.result(CommandId(2), Some(body)));
            let mut out = Output::default();
            s.output(&frame, true, &mut out);
            out.panels.iter().map(|p| match p {
                PanelUpdate::Set { id, .. } | PanelUpdate::Display { id, .. } | PanelUpdate::Place { id, .. } | PanelUpdate::Remove { id } => *id,
            }).collect::<Vec<_>>()
        };
        assert_eq!(send(&mut s, 0, r#"{"mem_used":20,"mem_total":100}"#), [PANEL, CARD], "also without a graphics card's figures");
        assert_eq!(send(&mut s, MEMORY_POLL_NS, r#"{"mem_used":60,"mem_total":100}"#), [CARD], "the row stays as it is");
    }

    #[test]
    fn a_three_digit_memory_size_fits_in_the_card() {
        let mut s = Status::new();
        s.ram = Some(Memory { percent: 79, used_gb: 102, total_gb: 128 });
        s.build_card();
        s.card.update();
        let prims = &s.card.current().unwrap().prims;
        let (Some(Primitive::Rect { rect: card, .. }), Some(Primitive::Text(number))) = (prims.first(), prims.last()) else { panic!() };
        // Where the B of GB starts, and most of its width.
        let end = number.origin[0] + number.glyphs.last().unwrap().x + number.size * 0.5;
        let edge = card.x + card.w - s.card.dim("space.lg");
        assert!(end <= edge, "{end} within {edge}");
    }

    #[test]
    fn the_memory_bar_turns_amber_then_red() {
        let look = |used: u64| Memory::parse(&format!(r#"{{"vram_used":{used},"vram_total":100}}"#)).0.unwrap().look().0;
        assert_eq!([0, 79, 80, 91, 92, 100, 130].map(look), ["rail_icon", "rail_icon", "battery_low", "battery_low", "danger", "danger", "danger"]);
        assert_eq!(Memory::parse(r#"{"vram_used":null,"vram_total":null}"#), (None, None));
        assert_eq!(Memory::parse(r#"{"vram_used":0,"vram_total":0}"#), (None, None));
    }
}
