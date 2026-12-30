//! The little of a book's style sheets that carries meaning: slanted, bold, centred, hidden, and a new
//! page. How else a book wants to look is left out, as it is shown in letters of our own.

use std::collections::HashMap;

use halcyon_ui::render::paper::Align;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Rule {
    pub italic: Option<bool>,
    pub bold: Option<bool>,
    pub align: Option<Align>,
    pub hidden: Option<bool>,
    pub new_page: Option<bool>,
}

impl Rule {
    /// What the other one says counts.
    pub fn over(self, other: Rule) -> Self {
        Self {
            italic: other.italic.or(self.italic),
            bold: other.bold.or(self.bold),
            align: other.align.or(self.align),
            hidden: other.hidden.or(self.hidden),
            new_page: other.new_page.or(self.new_page),
        }
    }

    /// The part between the braces, or in a `style` attribute.
    pub fn read(text: &str) -> Self {
        let mut r = Rule::default();
        for (name, value) in text.split(';').filter_map(|d| d.split_once(':')) {
            let value = value.trim().trim_end_matches("!important").trim().to_ascii_lowercase();
            match name.trim().to_ascii_lowercase().as_str() {
                "font-style" => r.italic = Some(value.starts_with("italic") || value.starts_with("oblique")),
                "font-weight" => r.bold = Some(value.starts_with("bold") || value.parse::<u32>().is_ok_and(|w| w >= 600)),
                "text-align" => {
                    r.align = Some(match &value[..] {
                        "center" => Align::Center,
                        "right" | "end" => Align::Right,
                        _ => Align::Start,
                    })
                }
                "display" => r.hidden = Some(value == "none"),
                "page-break-before" | "break-before" => r.new_page = Some(matches!(&value[..], "always" | "page" | "left" | "right")),
                _ => {}
            }
        }
        r
    }
}

/// By `tag`, `.class` and `tag.class`. Selectors that depend on what is around are left out.
#[derive(Clone, Debug, Default)]
pub struct Sheet(HashMap<String, Rule>);

impl Sheet {
    pub fn add(&mut self, css: &str) {
        let mut rest = css;
        let mut plain = String::with_capacity(css.len());
        while let Some((before, after)) = rest.split_once("/*") {
            plain.push_str(before);
            rest = after.split_once("*/").map_or("", |a| a.1);
        }
        plain.push_str(rest);
        // What is in the braces of an @media is read as if it were outside.
        for part in plain.split('}') {
            let Some((selectors, body)) = part.rsplit_once('{') else { continue };
            let selectors = selectors.rsplit(['{', ';']).next().unwrap_or_default();
            let rule = Rule::read(body);
            if rule == Rule::default() || selectors.contains('@') {
                continue;
            }
            for s in selectors.split(',').map(str::trim) {
                if !s.is_empty() && s.chars().all(|c| c.is_alphanumeric() || matches!(c, '.' | '-' | '_')) {
                    let was = self.0.entry(s.into()).or_default();
                    *was = was.over(rule);
                }
            }
        }
    }

    pub fn of(&self, tag: &str, classes: &str) -> Rule {
        let get = |s: &str| self.0.get(s).copied().unwrap_or_default();
        let mut r = get(tag);
        for c in classes.split_whitespace() {
            r = r.over(get(&format!(".{c}"))).over(get(&format!("{tag}.{c}")));
        }
        r
    }
}
