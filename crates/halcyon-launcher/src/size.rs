//! How large the launcher is. All sizes, here and in the style, are written as for a scale of 1.

const SCALE: f64 = 0.85;
/// Text any smaller could not be read.
const TEXT: f64 = 10.0;

pub fn px(n: i32) -> i32 {
    (f64::from(n) * SCALE).round() as i32
}

/// The style with its sizes so scaled. Lines stay as thin as they are.
pub fn style(css: &str) -> String {
    let Some((all, last)) = css.rsplit_once("px") else { return css.into() };
    let mut out = String::with_capacity(css.len());
    for p in all.split("px") {
        let (before, number) = p.split_at(p.rfind(|c: char| !c.is_ascii_digit() && c != '.').map_or(0, |i| i + 1));
        let n: f64 = number.parse().unwrap_or_default();
        let to = match n {
            // Text needn't be whole.
            _ if before.ends_with("font-size: ") => ((n * SCALE).max(TEXT.min(n)) * 10.0).round() / 10.0,
            _ if n <= 2.0 => n,
            _ => (n * SCALE).round(),
        };
        out += &format!("{before}{to}px");
    }
    out + last
}

#[cfg(test)]
mod tests {
    #[test]
    fn scales_sizes_but_not_lines() {
        let css = "a { border: 1px solid; margin: -7px 0 20px; font-size: 15px; } b { font-size: 11px; opacity: 0.4; }";
        assert_eq!(super::style(css), "a { border: 1px solid; margin: -6px 0 17px; font-size: 12.8px; } b { font-size: 10px; opacity: 0.4; }");
    }
}
