//! The scale of X11 apps. KWin has one for all of them, that of the monitor with the highest: with
//! the dashboard's monitor there it is 2.5 or so, and apps that start meanwhile (Steam) stay that
//! large on the desktop, as many only look at it once. So while that monitor is there KWin enlarges
//! them instead (System Settings, Display: legacy apps "scaled by the system"), and then the user's
//! own setting comes back. It is kept in a file, for after a crash.

use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::{fs, io};

use anyhow::{Context, Result, ensure};

use crate::access::xdg;

const FILE: &str = "kdeglobals";
const GROUP: &str = "KScreen";
const KEY: &str = "XwaylandClientsScale";

/// What the setting was, empty if it was not set.
fn kept() -> PathBuf {
    xdg("XDG_STATE_HOME", ".local/state").join("halcyon/kde-x11-scaling")
}

fn value_in(text: &str) -> Option<&str> {
    let mut inside = false;
    text.lines().map(str::trim).filter_map(|l| {
        if l.starts_with('[') {
            inside = l.strip_prefix('[').and_then(|l| l.strip_suffix(']')) == Some(GROUP);
        }
        l.split_once('=').filter(|(key, _)| inside && key.trim() == KEY).map(|(_, value)| value.trim())
    }).last()
}

fn setting() -> Result<Option<String>> {
    match fs::read_to_string(xdg("XDG_CONFIG_HOME", ".config").join(FILE)) {
        Ok(text) => Ok(value_in(&text).map(String::from)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e).context(FILE),
    }
}

/// KDE's own tool, which also tells KWin.
fn set(value: Option<&str>) -> Result<()> {
    let mut c = Command::new("kwriteconfig6");
    c.args(["--notify", "--file", FILE, "--group", GROUP, "--key", KEY]);
    match value {
        Some(v) => c.arg(v),
        None => c.args(["--delete", ""]),
    };
    let done = c.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).status().context("kwriteconfig6")?;
    ensure!(done.success(), "kwriteconfig6: {done}");
    Ok(())
}

/// Before the dashboard's monitor comes. `desk`: the scales of the others. If one of them is
/// scaled, its X11 apps need the setting as it is.
pub fn hold(desk: impl IntoIterator<Item = f64>) {
    if desk.into_iter().any(|s| (s - 1.0).abs() > 0.01) || kept().exists() {
        return;
    }
    let hold = || -> Result<()> {
        let was = setting()?;
        if was.as_deref() == Some("false") {
            return Ok(());
        }
        fs::create_dir_all(kept().parent().expect("a folder"))?;
        fs::write(kept(), was.unwrap_or_default())?;
        set(Some("false")).inspect_err(|_| drop(fs::remove_file(kept())))
    };
    if let Err(e) = hold() {
        log::warn!("X11 apps take the scale of the dashboard's monitor: {e:#}");
    }
}

/// Once that monitor is gone.
pub fn release() {
    let Ok(was) = fs::read_to_string(kept()) else { return };
    let release = || -> Result<()> {
        // Else the user has changed it meanwhile.
        if setting()?.as_deref() == Some("false") {
            set(Some(was.trim()).filter(|w| !w.is_empty()))?;
        }
        Ok(fs::remove_file(kept())?)
    };
    if let Err(e) = release() {
        log::warn!("the scale setting of X11 apps is not back yet: {e:#}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_setting_of_its_group_only() {
        assert_eq!(value_in("[Other]\nXwaylandClientsScale=true\n[KScreen]\nScaleFactor=1\nXwaylandClientsScale=false\n[X]\nXwaylandClientsScale=1\n"), Some("false"));
        assert_eq!(value_in("XwaylandClientsScale=false\n[KScreen][Sub]\nXwaylandClientsScale=false\n[KScreen]\nScaleFactor=1\n"), None);
    }
}
