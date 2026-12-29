//! SteamVR's own list of overlays, and which of them start with it. SteamVR keeps both in its
//! folder for settings: the manifests in `appconfig.json`, the choices in `vrappconfig/`.

use std::path::{Path, PathBuf};

use serde_json::{Value, json};

use crate::parts::{read, write};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Overlay {
    /// SteamVR's name for it.
    pub key: String,
    pub name: String,
    pub about: String,
    /// A file, or nothing.
    pub icon: String,
    /// It starts with SteamVR.
    pub on: bool,
}

fn choice(folder: &Path, key: &str) -> PathBuf {
    folder.join(format!("vrappconfig/{key}.vrappconfig"))
}

pub fn starts(folder: &Path, key: &str) -> bool {
    read(&choice(folder, key)).is_some_and(|v| v["autolaunch"] == true)
}

/// Only while SteamVR doesn't run: it has its own idea of it until it ends.
pub fn set(folder: &Path, key: &str, on: bool) -> Result<(), String> {
    let file = choice(folder, key);
    let mut conf = read(&file).filter(Value::is_object).unwrap_or_else(|| json!({"last_launch_time": "0"}));
    conf["autolaunch"] = on.into();
    write(&file, &conf)
}

fn overlay(folder: &Path, manifest: &Path, app: &Value) -> Option<Overlay> {
    let key = app["app_key"].as_str().filter(|k| !k.is_empty() && !k.contains('/'))?;
    let on = starts(folder, key);
    // Steam writes 1 for true. Some overlays don't say that they are one.
    let is = app["is_dashboard_overlay"] == true || app["is_dashboard_overlay"].as_i64().is_some_and(|n| n != 0);
    if !is && !on {
        return None;
    }
    let near = |p: &str| manifest.parent().map(|d| d.join(p)).filter(|p| p.is_file());
    // One that is gone stays in SteamVR's list.
    if app["launch_type"] == "binary" {
        app["binary_path_linux"].as_str().and_then(near)?;
    }
    let strings = app["strings"].as_object();
    let words = strings.and_then(|s| s.get("en_us").or_else(|| s.values().next()));
    let word = |w: &str| words.and_then(|s| s[w].as_str()).unwrap_or_default().to_owned();
    Some(Overlay {
        key: key.into(),
        name: Some(word("name")).filter(|n| !n.is_empty()).unwrap_or_else(|| key.into()),
        about: word("description"),
        icon: app["image_path"].as_str().and_then(near).map(|p| p.display().to_string()).unwrap_or_default(),
        on,
    })
}

/// All but the one with the key `own`.
pub fn find(folder: &Path, own: &str) -> Vec<Overlay> {
    let list = read(&folder.join("appconfig.json")).unwrap_or_default();
    let mut found: Vec<Overlay> = Vec::new();
    for file in list["manifest_paths"].as_array().into_iter().flatten().filter_map(Value::as_str).map(Path::new) {
        let about = read(file).unwrap_or_default();
        for o in about["applications"].as_array().into_iter().flatten().filter_map(|a| overlay(folder, file, a)) {
            if o.key != own && !found.iter().any(|f| f.key == o.key) {
                found.push(o);
            }
        }
    }
    found.sort_by_key(|o| (o.name.to_lowercase(), o.key.clone()));
    found
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;

    #[test]
    fn lists_what_steamvr_can_start() {
        let dir = std::env::temp_dir().join(format!("halcyon-overlays-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        assert_eq!(find(&dir, "own"), [], "SteamVR has never run");
        fs::write(dir.join("run"), "").unwrap();
        fs::write(dir.join("i.png"), "").unwrap();
        let (a, b, gone) = (dir.join("a.vrmanifest"), dir.join("b.vrmanifest"), dir.join("gone.vrmanifest"));
        let app = |key: &str, exe: &str, is: Value| json!({"app_key": key, "launch_type": "binary", "binary_path_linux": exe, "is_dashboard_overlay": is});
        let mut full = app("full", "run", true.into());
        full["image_path"] = "i.png".into();
        full["strings"] = json!({"de_de": {"name": "Voll"}, "en_us": {"name": "Full", "description": "All of it"}});
        write(&a, &json!({"applications": [full, app("own", "run", true.into()), app("moved", "/not/there", true.into()), app("../bad", "run", true.into())]})).unwrap();
        write(&b, &json!({"applications": [
            {"app_key": "steam.overlay.1", "launch_type": "url", "is_dashboard_overlay": 1, "image_path": "https://example.com/i.png", "strings": {"en_us": {"name": "Advanced"}}},
            {"app_key": "steam.app.2", "launch_type": "url"},
            app("silent", "run", Value::Null),
            app("full", "run", true.into()),
        ]})).unwrap();
        write(&dir.join("appconfig.json"), &json!({"manifest_paths": [a, gone, b]})).unwrap();
        let names = || find(&dir, "own").into_iter().map(|o| (o.name, o.on)).collect::<Vec<_>>();
        assert_eq!(names(), [("Advanced".into(), false), ("Full".into(), false)]);
        let all = find(&dir, "own");
        assert_eq!((all[0].icon.as_str(), all[1].about.as_str(), Path::new(&all[1].icon)), ("", "All of it", dir.join("i.png").as_path()));

        // What it doesn't know in the file stays.
        write(&choice(&dir, "full"), &json!({"autolaunch": false, "last_launch_time": "7", "other": 1})).unwrap();
        set(&dir, "full", true).unwrap();
        assert_eq!(read(&choice(&dir, "full")).unwrap(), json!({"autolaunch": true, "last_launch_time": "7", "other": 1}));
        set(&dir, "silent", true).unwrap();
        assert_eq!(names(), [("Advanced".into(), false), ("Full".into(), true), ("silent".into(), true)]);
        set(&dir, "full", false).unwrap();
        assert!(!starts(&dir, "full"));
        fs::remove_dir_all(&dir).unwrap();
    }
}
