//! The system monitor on the settings' Monitor tab: four graphs of the last minute and the
//! temperatures. The host answers `system.stats` once a second while the tab is open.

use halcyon_ui::{AlignItemsReexport as Align, Div, Id, Ui};
use serde_json::Value;

/// One sample a second: the graphs show the last minute.
const HISTORY: usize = 60;

fn gib(b: f64) -> String {
    format!("{:.1} GiB", b / (1024.0 * 1024.0 * 1024.0))
}

/// What a temperature sensor's kernel driver measures, in plain words.
fn sensor_name(driver: &str) -> &'static str {
    match driver {
        "k10temp" | "zenpower" | "coretemp" | "cpu_thermal" => "CPU",
        "amdgpu" | "radeon" | "nouveau" | "nvidia" | "i915" | "xe" => "Graphics card",
        "nvme" | "drivetemp" => "Storage",
        "spd5118" | "jc42" | "ee1004" => "Memory",
        d if d.starts_with("iwlwifi") || d.starts_with("mt7") || d.starts_with("ath") || d.starts_with("rtw") => "Wi-Fi",
        d if d.starts_with("r8") || d.starts_with("igc") || d.starts_with("enp") || d.starts_with("atlantic") => "Network",
        d if d.starts_with("acpi") || d.starts_with("nct") || d.starts_with("it8") || d.starts_with("asus") || d.starts_with("gigabyte") => "Mainboard",
        _ => "Other",
    }
}

/// The hottest reading of each part, in the order the parts first appear.
fn temperatures(temps: &Value) -> Vec<(&'static str, f64)> {
    let mut out: Vec<(&'static str, f64)> = Vec::new();
    for t in temps.as_array().into_iter().flatten() {
        let (Some(driver), Some(c)) = (t["name"].as_str(), t["c"].as_f64()) else { continue };
        let name = sensor_name(driver);
        match out.iter_mut().find(|(n, _)| *n == name) {
            Some((_, hottest)) => *hottest = hottest.max(c),
            None => out.push((name, c)),
        }
    }
    out
}

/// One of the monitor's graphs.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Meter {
    Cpu,
    Gpu,
    Memory,
    Vram,
}

impl Meter {
    const ALL: [Meter; 4] = [Meter::Cpu, Meter::Gpu, Meter::Memory, Meter::Vram];
    fn title(self) -> &'static str {
        match self {
            Meter::Cpu => "CPU",
            Meter::Gpu => "Graphics card",
            Meter::Memory => "Memory",
            Meter::Vram => "Graphics memory",
        }
    }
    /// The load, 0..=1.
    fn load(self, s: &Value) -> Option<f64> {
        let part = |used: &Value, total: &Value| used.as_f64().zip(total.as_f64()).filter(|(_, t)| *t > 0.0).map(|(u, t)| u / t);
        match self {
            Meter::Cpu => s["cpu"].as_f64().map(|v| v / 100.0),
            Meter::Gpu => s["gpu"]["busy"].as_f64().map(|v| v / 100.0),
            Meter::Memory => part(&s["mem_used"], &s["mem_total"]),
            Meter::Vram => part(&s["gpu"]["vram_used"], &s["gpu"]["vram_total"]),
        }
    }
    /// The line under the title.
    fn detail(self, s: &Value) -> String {
        let (used, total) = match self {
            Meter::Memory => (&s["mem_used"], &s["mem_total"]),
            Meter::Vram => (&s["gpu"]["vram_used"], &s["gpu"]["vram_total"]),
            Meter::Cpu | Meter::Gpu => return "Last minute".into(),
        };
        used.as_f64().zip(total.as_f64()).map(|(u, t)| format!("{} of {}", gib(u), gib(t))).unwrap_or_else(|| "—".into())
    }
}

#[derive(Default)]
pub struct Monitor {
    stats: Value,
    history: [Vec<f32>; Meter::ALL.len()],
}

impl Monitor {
    /// The host's answer to `system.stats`.
    pub fn set_stats(&mut self, json: &str) {
        self.stats = serde_json::from_str(json).unwrap_or(Value::Null);
        for (history, meter) in self.history.iter_mut().zip(Meter::ALL) {
            if let Some(load) = meter.load(&self.stats) {
                if history.len() == HISTORY {
                    history.remove(0);
                }
                history.push(load as f32);
            }
        }
    }

    /// Two graphs beside each other, twice, and a line with the temperatures.
    pub fn build(&self, ui: &mut Ui, parent: Id, column_w: f32, column_gap: f32) {
        let s = &self.stats;
        let graph_h = ui.dim("settings_page.graph_h");
        for (meters, histories) in Meter::ALL.chunks(2).zip(self.history.chunks(2)) {
            let row = ui.add(parent, Div::new().row().gap(column_gap));
            for (meter, history) in meters.iter().zip(histories) {
                let load = meter.load(s);
                let warn = load.is_some_and(|l| l > 0.9) && *meter != Meter::Gpu;
                let part = ui.add(row, Div::new().col().w(column_w).gap(ui.dim("space.sm")));
                let head = ui.add(part, Div::new().row().items(Align::CENTER));
                let text = ui.add(head, Div::new().col().w(0.0).grow(1.0).gap(2.0));
                ui.label(text, meter.title(), "card_title");
                ui.label(text, &meter.detail(s), "card_help");
                let mut stat = ui.text_style("stat");
                if warn {
                    stat.color = ui.color("primary");
                }
                ui.label_styled(head, &load.map(|l| format!("{:.0}%", l * 100.0)).unwrap_or("…".into()), stat, 1.0, false);
                let line = ui.color(if warn { "primary" } else { "running" });
                let graph = ui.add(part, Div::new().w_pct(1.0).h(graph_h).no_shrink());
                let rule = ui.fill("card_rule");
                for y in [0.0, graph_h * 0.5, graph_h - 1.0] {
                    ui.add(graph, Div::new().abs(Some(0.0), Some(y), Some(0.0), None).h(1.0).fill(rule.clone()));
                }
                ui.graph(graph, Div::new().abs(Some(0.0), Some(0.0), Some(0.0), Some(0.0)), history, HISTORY, line);
            }
        }
        let temps = temperatures(&s["temps"]);
        let row = ui.add(parent, Div::new().row().items(Align::CENTER).gap(ui.dim("space.xl")));
        ui.label(row, "Temperatures", "card_title");
        if temps.is_empty() {
            ui.label(row, if s.is_null() { "Waiting for readings" } else { "No readings available" }, "card_help");
        }
        for (name, c) in temps {
            let part = ui.add(row, Div::new().row().items(Align::CENTER).gap(ui.dim("space.sm")));
            ui.label(part, name, "card_help");
            let mut value = ui.text_style("card_row");
            if c >= 85.0 {
                value.color = ui.color("primary");
            }
            ui.label_styled(part, &format!("{c:.0} °C"), value, 0.0, false);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn sensors_get_plain_names_and_the_hottest_wins() {
        let temps = json!([{"name": "nvme", "c": 40.0}, {"name": "k10temp", "c": 61.0}, {"name": "nvme", "c": 52.0}, {"name": "amdgpu", "c": 55.0}]);
        assert_eq!(temperatures(&temps), [("Storage", 52.0), ("CPU", 61.0), ("Graphics card", 55.0)]);
    }

    #[test]
    fn the_graphs_keep_the_last_minute() {
        let mut m = Monitor::default();
        for i in 0..70 {
            m.set_stats(&json!({ "cpu": i, "mem_used": 1, "mem_total": 4 }).to_string());
        }
        assert_eq!((m.history[0].len(), m.history[0][HISTORY - 1]), (HISTORY, 0.69));
        assert!(m.history[1].is_empty(), "no reading, no line");
    }
}
