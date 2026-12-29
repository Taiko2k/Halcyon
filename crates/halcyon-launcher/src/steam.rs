//! Steam runs many games in a container, where they find Monado only if a variable is set. Steam
//! gets it from the user's session, which reads such variables from files when the user logs in.

use std::fs;
use std::path::{Path, PathBuf};

const VARIABLE: &str = "PRESSURE_VESSEL_IMPORT_OPENXR_1_RUNTIMES";

/// Whether games in the container find Monado.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Games {
    /// Or there is no Steam.
    #[default]
    Ready,
    /// Nothing sets the variable.
    Missing,
    /// A file sets it from the next login on.
    Wait,
}

fn folder(config: &Path) -> PathBuf {
    config.join("environment.d")
}

fn file(config: &Path) -> PathBuf {
    folder(config).join("halcyon-steam.conf")
}

pub fn games(config: &Path) -> Games {
    state(std::env::var_os(VARIABLE).is_some(), config)
}

/// `set`: in this session.
fn state(set: bool, config: &Path) -> Games {
    let sets = |p: PathBuf| {
        p.extension().is_some_and(|e| e == "conf") && fs::read_to_string(p).is_ok_and(|t| t.lines().any(|l| l.trim().strip_prefix(VARIABLE).is_some_and(|l| l.starts_with('='))))
    };
    if set {
        Games::Ready
    } else if fs::read_dir(folder(config)).into_iter().flatten().flatten().any(|e| sets(e.path())) {
        Games::Wait
    } else {
        Games::Missing
    }
}

pub fn add(config: &Path) -> Result<(), String> {
    let text = format!("# Lets games that Steam runs in a container find Monado. Added by Halcyon's launcher.\n{VARIABLE}=1\n");
    fs::create_dir_all(folder(config)).and_then(|()| fs::write(file(config), text)).map_err(|e| format!("The setting can't be added: {e}"))
}

/// What [`add`] does, in full.
pub fn about(config: &Path) -> String {
    format!("Adds {}, which sets {VARIABLE}=1 for your session", file(config).display())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_is_added_once() {
        let dir = std::env::temp_dir().join(format!("halcyon-steam-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        assert_eq!(state(false, &dir), Games::Missing);
        // Other files there, and lines that don't count.
        fs::create_dir_all(folder(&dir)).unwrap();
        fs::write(folder(&dir).join("a.conf"), format!("A=1\n#{VARIABLE}=1\n{VARIABLE}_X=1\n")).unwrap();
        fs::write(folder(&dir).join("a.conf.bak"), format!("{VARIABLE}=1\n")).unwrap();
        assert_eq!(state(false, &dir), Games::Missing);
        add(&dir).unwrap();
        assert_eq!([state(false, &dir), state(true, &dir)], [Games::Wait, Games::Ready]);
        // Another program's does as well.
        fs::rename(file(&dir), folder(&dir).join("other.conf")).unwrap();
        assert_eq!(state(false, &dir), Games::Wait);
        fs::remove_dir_all(dir).unwrap();
    }
}
