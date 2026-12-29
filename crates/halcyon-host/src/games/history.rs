//! When each Steam game was last played in VR, as far as Halcyon started or saw it. Steam's own
//! record doesn't tell VR from the desktop. Kept in `$XDG_STATE_HOME/halcyon/vr-games.json`:
//! `{"<app id>": <unix time>}`.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Default)]
pub struct History {
    /// None: not kept on disk.
    file: Option<PathBuf>,
    played: BTreeMap<u32, u64>,
}

fn file() -> Option<PathBuf> {
    let set = |name| std::env::var_os(name).map(PathBuf::from).filter(|p| p.is_absolute());
    Some(set("XDG_STATE_HOME").or_else(|| Some(set("HOME")?.join(".local/state")))?.join("halcyon/vr-games.json"))
}

pub fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

impl History {
    pub fn load() -> Self {
        file().map(Self::at).unwrap_or_default()
    }

    fn at(file: PathBuf) -> Self {
        let played = match std::fs::read_to_string(&file) {
            Ok(t) => serde_json::from_str(&t).unwrap_or_else(|e| {
                log::warn!("[games] the VR play history can't be read, so it starts anew: {e}");
                BTreeMap::new()
            }),
            Err(_) => BTreeMap::new(),
        };
        History { file: Some(file), played }
    }

    pub fn get(&self, app_id: u32) -> Option<u64> {
        self.played.get(&app_id).copied()
    }

    pub fn ids(&self) -> impl Iterator<Item = u32> + '_ {
        self.played.keys().copied()
    }

    /// The game is played in VR now.
    pub fn note(&mut self, app_id: u32, time: u64) {
        self.played.insert(app_id, time);
        if let Err(e) = self.save() {
            log::warn!("[games] the VR play history can't be saved: {e}");
        }
    }

    fn save(&self) -> std::io::Result<()> {
        let Some(file) = &self.file else { return Ok(()) };
        if let Some(dir) = file.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let new = file.with_extension(format!("json.{}", std::process::id()));
        std::fs::write(&new, serde_json::to_vec(&self.played)?)?;
        std::fs::rename(&new, file)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_is_kept() {
        let dir = std::env::temp_dir().join(format!("halcyon-vr-history-{}", std::process::id()));
        let file = dir.join("state/vr-games.json");
        let mut h = History::at(file.clone());
        assert_eq!(h.get(10), None);
        h.note(10, 5);
        h.note(20, 6);
        h.note(10, 7);
        let h = History::at(file.clone());
        assert_eq!((h.get(10), h.get(20)), (Some(7), Some(6)));
        assert_eq!(std::fs::read_dir(file.parent().unwrap()).unwrap().count(), 1, "nothing left over");
        std::fs::write(&file, "{").unwrap();
        assert_eq!(History::at(file).ids().count(), 0);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
