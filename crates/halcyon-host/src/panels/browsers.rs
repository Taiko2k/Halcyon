//! Which windows are web browsers: what the desktop file of their app says, which names its
//! categories. Only the apps of open windows are looked up, once each.

use std::collections::HashMap;

/// Browsers whose desktop file may be missing or say nothing.
const KNOWN: [&str; 16] = [
    "firefox", "org.mozilla.firefox", "firefox-esr", "librewolf", "zen", "google-chrome", "com.google.chrome", "chromium", "chromium-browser", "org.chromium.chromium",
    "brave-browser", "com.brave.browser", "microsoft-edge", "vivaldi-stable", "org.gnome.epiphany", "org.kde.falkon",
];

#[derive(Default)]
pub struct Browsers {
    /// By app id.
    known: HashMap<String, bool>,
}

impl Browsers {
    pub fn is(&mut self, app: &str) -> bool {
        if let Some(b) = self.known.get(app) {
            return *b;
        }
        let name = app.strip_suffix(".desktop").unwrap_or(app);
        let file = format!("{name}.desktop");
        // No path of any kind.
        let entry = || crate::pages::data_dirs().into_iter().filter(|_| !file.contains('/')).find_map(|d| std::fs::read_to_string(d.join("applications").join(&file)).ok());
        let is = KNOWN.contains(&name.to_lowercase().as_str()) || entry().is_some_and(|t| browses(&t));
        self.known.insert(app.to_owned(), is);
        is
    }

    /// The panels among these that show a browser: their keys. `items`: as the bridge lists them.
    pub fn among<'a>(&mut self, panels: &'a [super::placement::WinPanel], items: &[serde_json::Value]) -> Vec<&'a str> {
        let app = |window: &str| items.iter().find(|i| i["id"] == window).and_then(|i| i["app_id"].as_str());
        panels.iter().filter(|p| p.popup_of.is_none() && app(&p.window).is_some_and(|a| self.is(a))).map(|p| p.key.as_str()).collect()
    }
}

fn browses(desktop_file: &str) -> bool {
    let entry = desktop_file.lines().map(str::trim).skip_while(|l| *l != "[Desktop Entry]").skip(1).take_while(|l| !l.starts_with('['));
    let mut categories = entry.filter_map(|l| l.split_once('=')).filter(|(k, _)| k.trim() == "Categories");
    categories.any(|(_, v)| v.split(';').any(|c| c.trim() == "WebBrowser"))
}

/// What a page is called, from the title of the window that shows it: without the browser's name.
pub fn page_title(window: &str) -> Option<String> {
    let at = [" \u{2014} ", " \u{2013} ", " - "].iter().filter_map(|s| window.rfind(s)).max()?;
    Some(window[..at].trim()).filter(|t| !t.is_empty()).map(Into::into)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_browser_says_so_in_its_desktop_file() {
        assert!(browses("[Desktop Entry]\nName=Web\nCategories=GNOME;Network;WebBrowser;\n"));
        assert!(!browses("[Desktop Entry]\nCategories=Network;Email;\n[Desktop Action x]\nCategories=WebBrowser;\n"));
        let mut b = Browsers::default();
        assert!(b.is("firefox.desktop") && b.is("org.mozilla.firefox") && !b.is("halcyon-no-such-app.desktop") && !b.is("../x"));
    }

    #[test]
    fn a_title_loses_the_name_of_the_browser() {
        assert_eq!(page_title("Herbs - and tea \u{2014} Mozilla Firefox").as_deref(), Some("Herbs - and tea"));
        assert_eq!(page_title("Herbs - Chromium").as_deref(), Some("Herbs"));
        assert_eq!(page_title("Mozilla Firefox"), None);
    }
}
