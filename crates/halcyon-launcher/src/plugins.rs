//! Programs that start with VR. They say so in their desktop files, as Envision knows it too:
//! `X-XR-Plugin=true`, `X-XR-Plugin-Exec` and `X-XR-Plugin-Execution-Time`.

use std::collections::HashMap;
use std::ffi::{OsStr, OsString};
use std::fs;
use std::path::{Path, PathBuf};

use gtk::glib;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Plugin {
    /// The name of its file.
    pub id: String,
    pub name: String,
    pub about: String,
    /// A name or a file.
    pub icon: String,
    pub run: Vec<OsString>,
    /// It starts when VR has stopped, not when it has started.
    pub after: bool,
    /// It is installed, not only suggested.
    pub there: bool,
}

/// It is always listed, so that new users hear of it.
pub const OPENHOUSE: &str = "openhouse.desktop";

/// Halcyon's own, for Envision. Here it is always listed.
const OWN: &str = "halcyon.desktop";

/// The lines of the entry itself, without translations.
fn lines(text: &str) -> HashMap<&str, &str> {
    let own = text.lines().map(str::trim).skip_while(|l| *l != "[Desktop Entry]").skip(1).take_while(|l| !l.starts_with('['));
    own.filter_map(|l| l.split_once('=')).map(|(k, v)| (k.trim(), v.trim())).collect()
}

/// Without the places for files and such, which it is not given.
fn command(line: &str) -> Option<Vec<OsString>> {
    let field = |a: &OsString| a.to_str().is_some_and(|a| a.len() == 2 && a.starts_with('%') && a != "%%");
    let all: Vec<_> = glib::shell_parse_argv(line).ok()?.into_iter().filter(|a| !field(a)).collect();
    all.first().is_some_and(|p| !p.is_empty()).then_some(all)
}

fn plugin(file: &Path) -> Option<Plugin> {
    let text = fs::read_to_string(file).ok()?;
    let all = lines(&text);
    let is = |k: &str| all.get(k).is_some_and(|v| v.eq_ignore_ascii_case("true"));
    if !is("X-XR-Plugin") || is("Hidden") {
        return None;
    }
    let get = |k: &str| all.get(k).map(|v| (*v).to_owned()).unwrap_or_default();
    Some(Plugin {
        there: true,
        id: file.file_name()?.to_str()?.to_owned(),
        name: all.get("Name")?.to_string(),
        about: get("Comment"),
        icon: get("Icon"),
        run: command(all.get("X-XR-Plugin-Exec").or_else(|| all.get("Exec"))?)?,
        after: all.get("X-XR-Plugin-Execution-Time") == Some(&"after-stop"),
    })
}

/// `folders`: with an `applications` folder each. What comes first counts.
pub fn find(folders: &[PathBuf]) -> Vec<Plugin> {
    let mut seen = vec![OsString::from(OWN)];
    let mut found = Vec::new();
    for e in folders.iter().filter_map(|f| fs::read_dir(f.join("applications")).ok()).flatten().flatten() {
        let name = e.file_name();
        if Path::new(&name).extension() != Some(OsStr::new("desktop")) || seen.contains(&name) {
            continue;
        }
        found.extend(plugin(&e.path()));
        seen.push(name);
    }
    if !found.iter().any(|p| p.id == OPENHOUSE) {
        found.push(Plugin { id: OPENHOUSE.into(), name: "openhouse".into(), about: String::new(), icon: String::new(), run: Vec::new(), after: false, there: false });
    }
    found.sort_by_key(|p| (p.name.to_lowercase(), p.id.clone()));
    found
}

pub fn folders(data: &Path) -> Vec<PathBuf> {
    let all = std::env::var_os("XDG_DATA_DIRS").filter(|v| !v.is_empty()).unwrap_or_else(|| "/usr/local/share:/usr/share".into());
    std::iter::once(data.to_path_buf()).chain(std::env::split_paths(&all).filter(|p| p.is_absolute())).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_what_says_it_is_one() {
        let dir = std::env::temp_dir().join(format!("halcyon-plugins-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let [own, system] = ["own", "system"].map(|n| dir.join(n));
        for d in [&own, &system] {
            fs::create_dir_all(d.join("applications")).unwrap();
        }
        let put = |d: &Path, n: &str, t: &str| fs::write(d.join("applications").join(n), t).unwrap();
        put(&own, "b.desktop", "[Desktop Entry]\nName=b\nName[de]=x\nExec=no\nX-XR-Plugin=true\nX-XR-Plugin-Exec=\"/a b/run\" --at %U\nNoDisplay=true\n[Desktop Action x]\nName=other\n");
        put(&system, "b.desktop", "[Desktop Entry]\nName=older\nExec=x\nX-XR-Plugin=true\n");
        put(&system, "a.desktop", "[Desktop Entry]\nName=A\nExec=a --openxr\nX-XR-Plugin=true\nX-XR-Plugin-Execution-Time=after-stop\n");
        put(&system, "c.desktop", "[Desktop Entry]\nName=C\nExec=c\n");
        put(&own, OWN, "[Desktop Entry]\nName=Halcyon\nExec=h\nX-XR-Plugin=true\n");
        let all = find(&[own, system, dir.join("missing")]);
        let short: Vec<_> = all.iter().map(|p| (p.name.as_str(), p.after, p.there, p.run.iter().map(|a| a.to_str().unwrap()).collect::<Vec<_>>())).collect();
        assert_eq!(short, [("A", true, true, vec!["a", "--openxr"]), ("b", false, true, vec!["/a b/run", "--at"]), ("openhouse", false, false, vec![])]);
        // Installed, it is there once.
        put(&dir.join("own"), OPENHOUSE, "[Desktop Entry]\nName=openhouse\nExec=/bin/sh\nX-XR-Plugin=true\n");
        let all = find(&[dir.join("own")]);
        assert_eq!(all.iter().filter(|p| p.id == OPENHOUSE).map(|p| p.there).collect::<Vec<_>>(), [true]);
        fs::remove_dir_all(dir).unwrap();
    }
}
