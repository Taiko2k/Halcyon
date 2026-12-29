//! An archive while it is unpacked: a low strip like that of a link. How far it is runs along its
//! upper edge, and a cross on the right one ends it. When all is there, it folds down into the
//! shape of the folder that takes its place.

use super::*;

/// It becomes a folder in so many steps.
pub const FOLDED: u8 = 14;
/// The bar and its distance from the sides, px.
const BAR: f32 = 4.0;
const BAR_SIDE: f32 = 14.0;
/// Why it didn't work.
const PALE_RED: Rgba = Rgba::new(255, 140, 133, 255);

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Strip {
    pub percent: Option<u8>,
    /// It has failed; true: for want of a password.
    pub trouble: Option<bool>,
    /// How far it has folded, up to [`FOLDED`].
    pub fold: u8,
}

impl Strip {
    pub fn sheet(&self) -> Vec2 {
        LINK.lerp(PLAIN, f32::from(self.fold) / f32::from(FOLDED))
    }

    /// Where its cross is, for [`Body::dots`]: in the middle of the side.
    pub fn cross(&self) -> Vec2 {
        Vec2::new(0.0, self.sheet().y * 0.5)
    }
}

fn mix(a: Rgba, b: Rgba, t: f32) -> Rgba {
    let part = |k: usize| (f32::from(a.0[k]) + (f32::from(b.0[k]) - f32::from(a.0[k])) * t).round() as u8;
    Rgba::new(part(0), part(1), part(2), 255)
}

impl Look {
    pub(super) fn strip_sheets(&mut self, v: &View, s: &Strip) -> [DisplayList; 3] {
        let size = s.sheet() * PX;
        let sheet = Rect::new(0.0, 0.0, size.x, size.y);
        let folded = f32::from(s.fold) / f32::from(FOLDED);
        // Its words are gone before it is much narrower, and then the folder comes.
        let words = (1.0 - folded * 2.5).max(0.0);
        let becomes = (folded * 2.0 - 1.0).max(0.0);
        let tone = mix(Kind::Archive.color(), Kind::Folder.color(), folded);

        let mut back = DisplayList::new([size.x, size.y], 2.0);
        let fill = Fill::Linear { from: [0.8, 0.0], to: [0.2, 1.0], stops: vec![Stop { at: 0.0, color: tone.with_alpha(0.85) }, Stop { at: 1.0, color: tone.with_alpha(0.3) }] };
        back.prims.push(plate(sheet, fill, 1.2, tone.with_alpha(0.9)));

        let mut middle = DisplayList::new([size.x, size.y], 2.0);
        middle.prims.push(plate(sheet, vertical(&[(0.0, Rgba::new(16, 20, 28, 90)), (1.0, Rgba::new(16, 20, 28, 190))]), 0.8, tone.with_alpha(0.45)));
        let color = if s.trouble.is_some() { RED } else { Kind::Archive.color() };
        if words > 0.0 {
            let (x, y, r) = (40.0, 42.0, LINK_ICON * PX);
            middle.prims.push(disc(x, y, r, color.with_alpha(0.2 * words), Some(Border { width: 1.4, color: color.with_alpha(words) }), None));
            let icon = match s.trouble {
                Some(true) => "file:lock",
                Some(false) => "file:alert",
                None => "file:archive",
            };
            middle.prims.push(Primitive::Image(Image { id: icon.into(), rect: Rect::new(x - r * 0.62, y - r * 0.62, r * 1.24, r * 1.24), tint: Some(WHITE.with_alpha(words)) }));
        }
        if becomes > 0.0 {
            // Where that of the folder will be.
            middle.prims.push(Primitive::Image(Image { id: Kind::Folder.icon().into(), rect: Rect::new(size.x * 0.5 - 34.0, size.y * 0.5 - 50.0, 68.0, 68.0), tint: Some(tone.with_alpha(becomes)) }));
        }

        let side = FRONT_MARGIN * PX;
        let mut front = DisplayList::new([size.x + 2.0 * side, size.y], 2.0);
        let clear = Rect::new(side, 0.0, size.x, size.y);
        let edge = if v.lit { AMBER } else if s.trouble.is_some() { RED } else { YELLOW.with_alpha(0.45 + 0.55 * folded) };
        front.prims.push(plate(clear, vertical(&[(0.0, WHITE.with_alpha(0.1)), (0.3, WHITE.with_alpha(0.01)), (1.0, DARK.with_alpha(0.2))]), if v.lit || s.fold > 0 { 1.8 } else { 1.2 }, edge));
        if words > 0.0 {
            self.bar(s, clear, words, &mut front.prims);
            let x = side + 80.0;
            let right = clear.right() - 22.0;
            let share = s.percent.filter(|_| s.trouble.is_none()).map(|p| format!("{p}%"));
            let used = share.as_ref().map_or(0.0, |t| self.width(t, 14.0, 700));
            if let Some(t) = share {
                self.text(&t, 14.0, 700, WHITE.with_alpha(words), right - used, 24.0, used + 1.0, &mut front.prims);
            }
            // As wide as it gets, so that the name stays as it is.
            let room = if s.trouble.is_some() { right - x } else { right - x - self.width("100%", 14.0, 700) - 8.0 };
            self.text(&v.name, 14.0, 600, WHITE.with_alpha(words), x, 24.0, room, &mut front.prims);
            let below = if s.trouble.is_some() { PALE_RED } else { PALE };
            self.text(&v.size, 10.5, 400, below.with_alpha(words), x, 46.0, right - x, &mut front.prims);
        }
        if let Some(state) = v.dots.filter(|_| s.fold == 0) {
            let (fill, edge, ink) = state.colors();
            let (x, y) = (clear.right(), size.y * 0.5);
            front.prims.push(disc(x, y, DOTS_RADIUS_EM * PX, fill, Some(Border { width: 1.3, color: edge }), None));
            front.prims.push(Primitive::Image(Image { id: "file:away".into(), rect: Rect::new(x - 7.5, y - 7.5, 15.0, 15.0), tint: Some(ink) }));
        }
        for list in [&mut back, &mut middle, &mut front] {
            list.font_table_hash = Some(self.fonts.table_info().hash);
        }
        [back, middle, front]
    }

    fn bar(&mut self, s: &Strip, sheet: Rect, words: f32, out: &mut Vec<Primitive>) {
        let radii = Radii::all(BAR * 0.5);
        let all = Rect::new(sheet.x + BAR_SIDE, sheet.y + 7.0, sheet.w - 2.0 * BAR_SIDE, BAR);
        out.push(Primitive::Rect { rect: all, radii, fill: Fill::Solid(WHITE.with_alpha(0.18 * words)), border: None, shadow: None });
        let color = if s.trouble.is_some() { RED } else { CYAN };
        let Some(percent) = s.percent.filter(|p| *p > 0) else { return };
        let done = Rect { w: (all.w * f32::from(percent.min(100)) / 100.0).max(BAR), ..all };
        let shadow = Shadow { offset: [0.0, 0.0], blur: 6.0, spread: 0.5, color: color.with_alpha(0.55 * words) };
        out.push(Primitive::Rect { rect: done, radii, fill: Fill::Solid(color.with_alpha(words)), border: None, shadow: Some(shadow) });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_strip_is_three_valid_panels_from_its_first_step_to_the_folder() {
        let strip = |percent, trouble, fold| Strip { percent, trouble, fold };
        let mut all = vec![strip(None, None, 0), strip(Some(0), None, 0), strip(Some(100), None, 0), strip(Some(40), Some(true), 0), strip(None, Some(false), 0)];
        all.extend((1..=FOLDED).map(|n| strip(Some(100), None, n)));
        for s in all {
            let v = View {
                kind: Kind::Archive, label: "Archive".into(), name: "a very long name of holiday pictures and more.tar.gz".into(), size: "999999 of 1000000 files".into(),
                picture: None, page: None, expanded: false, card: None, lit: false, node_lit: [Glow::Idle; 2], contents: None, node: false, dots: Some(Dots::Idle), settings: None,
                mark: None, joins: false, drop_glow: None, text: None, save: false, save_lit: false, link: false, strip: Some(s), face: None,
            };
            let sheets = Look::new().sheets(&v);
            for list in &sheets {
                crate::panels::module_panels::validate(list, Fonts::embedded().table_info().hash).unwrap();
            }
            for p in &sheets[2].prims {
                if let Primitive::Text(run) = p {
                    let end = run.origin[0] + run.glyphs.last().map_or(0.0, |g| g.x);
                    assert!(end < FRONT_MARGIN * PX + s.sheet().x * PX, "{s:?}: {end}");
                }
            }
            let icon = |id: &str| sheets.iter().flat_map(|l| &l.prims).any(|p| matches!(p, Primitive::Image(i) if i.id == id));
            assert_eq!((icon("file:lock"), icon("file:alert")), (s.trouble == Some(true), s.trouble == Some(false)), "not in red alone");
            assert_eq!(icon("file:away"), s.fold == 0);
        }
        assert_eq!(strip(None, None, FOLDED).sheet(), PLAIN);
    }
}
