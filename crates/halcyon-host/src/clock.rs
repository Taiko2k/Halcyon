//! Whether the desktop shows the time with AM and PM.
//!
//! * GNOME has a setting for it, which the desktop portal hands out.
//! * On KDE the panel's clock can have a choice of its own; else the region settings decide.
//! * Without an answer the system's locale decides.

use std::path::PathBuf;
use std::sync::OnceLock;
use std::sync::mpsc::Receiver;
use std::time::Duration;

use crate::bridge::connect::Desktop;
use crate::keymap::Watch;

/// The signal for the dashboard module; its body is "12h" or "24h".
pub const SIGNAL: &str = "ClockFormat";
/// How often to look while the dashboard is shown.
const LOOK: Duration = Duration::from_secs(5);

/// Yields the format at start and whenever it changes, while it is awake.
pub fn watch() -> (Receiver<String>, Watch) {
    let mut last = None;
    Watch::start("clock-format", LOOK, move |tx| {
        let twelve = twelve_hours();
        if last.replace(twelve) == Some(twelve) {
            return true;
        }
        let format = if twelve { "12h" } else { "24h" };
        log::info!("[clock] {format}");
        tx.send(format.into()).is_ok()
    })
}

fn twelve_hours() -> bool {
    let (own, region) = match Desktop::current() {
        Desktop::Gnome => (gnome(), None),
        Desktop::Kde => {
            let read = |name: &str| std::fs::read_to_string(config()?.join(name)).ok();
            (read("plasma-org.kde.plasma.desktop-appletsrc").and_then(|t| plasma_clock(&t)), read("plasma-localerc").and_then(|t| plasma_region(&t)))
        }
    };
    own.or_else(|| locale_twelve(&region.or_else(|| env_locale(|k| std::env::var(k).ok()))?)).unwrap_or(false)
}

fn config() -> Option<PathBuf> {
    std::env::var_os("XDG_CONFIG_HOME").filter(|s| !s.is_empty()).map(PathBuf::from).or_else(|| Some(PathBuf::from(std::env::var_os("HOME")?).join(".config")))
}

fn gnome() -> Option<bool> {
    static BUS: OnceLock<Option<zbus::blocking::Connection>> = OnceLock::new();
    let bus = BUS.get_or_init(|| zbus::blocking::connection::Builder::session().ok()?.method_timeout(Duration::from_secs(3)).build().ok()).as_ref()?;
    // `Read` is there in every version of the portal; it wraps the value twice.
    let reply = bus.call_method(Some("org.freedesktop.portal.Desktop"), "/org/freedesktop/portal/desktop", Some("org.freedesktop.portal.Settings"), "Read", &("org.gnome.desktop.interface", "clock-format")).ok()?;
    let body = reply.body();
    let mut value: zbus::zvariant::Value = body.deserialize().ok()?;
    while let zbus::zvariant::Value::Value(inner) = value {
        value = *inner;
    }
    match value {
        zbus::zvariant::Value::Str(s) => match s.as_str() {
            "12h" => Some(true),
            "24h" => Some(false),
            _ => None,
        },
        _ => None,
    }
}

/// The lines of a KDE settings file, each with its section's header.
fn entries(text: &str) -> impl Iterator<Item = (&str, &str, &str)> {
    let mut section = "";
    text.lines().filter_map(move |l| {
        let l = l.trim();
        if l.starts_with('[') {
            section = l;
            return None;
        }
        let (k, v) = l.split_once('=')?;
        Some((section, k.trim(), v.trim()))
    })
}

/// What the digital clock in a panel is set to; `None` if it follows the region.
fn plasma_clock(text: &str) -> Option<bool> {
    let applet = entries(text).find(|(_, k, v)| *k == "plugin" && *v == "org.kde.plasma.digitalclock")?.0;
    let own = format!("{applet}[Configuration][Appearance]");
    match entries(text).find(|(s, k, _)| *s == own && *k == "use24hFormat")?.2 {
        "0" => Some(true),
        "2" => Some(false),
        _ => None,
    }
}

/// The locale for times in KDE's region settings.
fn plasma_region(text: &str) -> Option<String> {
    let get = |key| entries(text).find(|(s, k, v)| *s == "[Formats]" && *k == key && !v.is_empty()).map(|e| e.2.to_owned());
    get("LC_ALL").or_else(|| get("LC_TIME")).or_else(|| get("LANG"))
}

fn env_locale(get: impl Fn(&str) -> Option<String>) -> Option<String> {
    ["LC_ALL", "LC_TIME", "LANG"].into_iter().find_map(|k| get(k).filter(|v| !v.is_empty()))
}

/// Whether a locale's times have AM and PM; `None` if it isn't installed.
fn locale_twelve(name: &str) -> Option<bool> {
    let name = std::ffi::CString::new(name).ok()?;
    // SAFETY: the locale is freed once its text has been copied.
    let format = unsafe {
        let locale = libc::newlocale(libc::LC_TIME_MASK, name.as_ptr(), std::ptr::null_mut());
        if locale.is_null() {
            return None;
        }
        let format = std::ffi::CStr::from_ptr(libc::nl_langinfo_l(libc::T_FMT, locale)).to_string_lossy().into_owned();
        libc::freelocale(locale);
        format
    };
    Some(format_twelve(&format))
}

/// `%r`, `%I`, `%l`, `%p` and `%P` are of a 12-hour clock, also with flags such as `%-I`.
fn format_twelve(format: &str) -> bool {
    format.split('%').skip(1).any(|f| f.trim_start_matches(['-', '_', '0', '^', '#', 'E', 'O']).starts_with(['r', 'I', 'l', 'p', 'P']))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plasma_clocks_and_regions() {
        let clock = |v: &str| format!("[Containments][2][Applets][5]\nplugin=org.kde.plasma.kickoff\n\n[Containments][2][Applets][8]\nimmutability=1\nplugin=org.kde.plasma.digitalclock\n\n[Containments][2][Applets][8][Configuration][Appearance]\nshowDate=false\n{v}\n[Containments][2][Applets][9][Configuration][Appearance]\nuse24hFormat=2\n");
        assert_eq!(plasma_clock(&clock("use24hFormat=0")), Some(true));
        assert_eq!(plasma_clock(&clock("use24hFormat=2")), Some(false));
        assert_eq!(plasma_clock(&clock("use24hFormat=1")), None, "it follows the region");
        assert_eq!(plasma_clock(&clock("")), None);
        assert_eq!(plasma_clock(""), None);
        assert_eq!(plasma_region("[Formats]\nLANG=en_NZ.UTF-8\nLC_TIME=de_DE.UTF-8\n").as_deref(), Some("de_DE.UTF-8"));
        assert_eq!(plasma_region("[Formats]\nLANG=en_NZ.UTF-8\n[Other]\nLC_TIME=x\n").as_deref(), Some("en_NZ.UTF-8"));
        assert_eq!(plasma_region("[Translations]\nLANGUAGE=de\n"), None);
    }

    #[test]
    fn locales() {
        for (format, twelve) in [("%r", true), ("%I:%M:%S %p", true), ("%-I:%M %P", true), ("%T", false), ("%H:%M:%S", false), ("%H時%M分%S秒", false), ("", false)] {
            assert_eq!(format_twelve(format), twelve, "{format}");
        }
        assert_eq!(locale_twelve("C"), Some(false));
        assert_eq!(locale_twelve("no_SUCH.locale"), None);
        let env = |vars: &'static [(&str, &str)]| env_locale(|k| vars.iter().find(|v| v.0 == k).map(|v| v.1.into()));
        assert_eq!(env(&[("LANG", "en_US.UTF-8"), ("LC_TIME", "de_DE.UTF-8")]).as_deref(), Some("de_DE.UTF-8"));
        assert_eq!(env(&[("LC_ALL", ""), ("LANG", "en_US.UTF-8")]).as_deref(), Some("en_US.UTF-8"));
    }

    /// Needs a desktop: `cargo test -- --ignored --nocapture this_desktop`.
    #[test]
    #[ignore]
    fn what_this_desktop_says() {
        println!("{:?}: GNOME's setting {:?}, locale {:?}, so 12 hours: {}", Desktop::current(), gnome(), env_locale(|k| std::env::var(k).ok()).map(|l| (locale_twelve(&l), l)), twelve_hours());
    }
}
