//! Icons, drawn as lines in the colour of the text.

use gtk::glib;
use gtk::prelude::*;
use gtk::subclass::prelude::*;
use gtk::{graphene, gsk};

pub struct Shape {
    /// Across, as it is shown.
    size: i32,
    /// Across, in its own units.
    units: f32,
    width: f32,
    lines: &'static str,
    filled: &'static str,
}

const fn lines(size: i32, lines: &'static str) -> Shape {
    Shape { size, units: 24.0, width: 1.5, lines, filled: "" }
}

pub const MARK: Shape = Shape {
    size: 34,
    units: 64.0,
    width: 5.6,
    lines: "M49 43A20 20 0 1 1 32 12",
    filled: "M55 19A6 6 0 1 1 43 19A6 6 0 1 1 55 19ZM38.8 32A6.8 6.8 0 1 1 25.2 32A6.8 6.8 0 1 1 38.8 32Z",
};
pub const JOBS: Shape = lines(22, "M4 6.5h16M4 12h11M4 17.5h6");
pub const FOLDER: Shape = lines(22, "M3.5 6.5a1.5 1.5 0 0 1 1.5-1.5h4.6l2.4 2.5h7a1.5 1.5 0 0 1 1.5 1.5v8.5a1.5 1.5 0 0 1-1.5 1.5h-14a1.5 1.5 0 0 1-1.5-1.5Z");
pub const CROSS: Shape = lines(20, "M6.5 6.5l11 11M17.5 6.5l-11 11");
pub const RETRY: Shape = lines(20, "M19 12a7 7 0 1 1-2.2-5.1M19 4v4h-4");
pub const BIN: Shape = lines(20, "M5 7h14M10 7V4.5h4V7M7 7l.8 12.5h8.4L17 7");
pub const RECALL: Shape = lines(22, "M5 4h14a2 2 0 0 1 2 2v8a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2V6a2 2 0 0 1 2-2ZM8 20h8M12 7v5.5M9.5 10.2L12 12.7l2.5-2.5");

struct Drawn {
    size: i32,
    units: f32,
    stroke: gsk::Stroke,
    lines: Option<gsk::Path>,
    filled: Option<gsk::Path>,
}

mod imp {
    use super::*;

    #[derive(Default)]
    pub struct Icon(pub(super) std::cell::OnceCell<Drawn>);

    #[glib::object_subclass]
    impl ObjectSubclass for Icon {
        const NAME: &'static str = "HalcyonIcon";
        type Type = super::Icon;
        type ParentType = gtk::Widget;
    }

    impl ObjectImpl for Icon {}

    impl WidgetImpl for Icon {
        fn measure(&self, _: gtk::Orientation, _: i32) -> (i32, i32, i32, i32) {
            let s = self.0.get().map_or(0, |d| d.size);
            (s, s, -1, -1)
        }

        fn snapshot(&self, to: &gtk::Snapshot) {
            let Some(d) = self.0.get() else { return };
            let w = self.obj();
            let (color, size) = (w.color(), d.size as f32);
            to.translate(&graphene::Point::new((w.width() as f32 - size) / 2.0, (w.height() as f32 - size) / 2.0));
            to.scale(size / d.units, size / d.units);
            if let Some(p) = &d.lines {
                to.append_stroke(p, &d.stroke, &color);
            }
            if let Some(p) = &d.filled {
                to.append_fill(p, gsk::FillRule::Winding, &color);
            }
        }
    }
}

glib::wrapper! {
    pub struct Icon(ObjectSubclass<imp::Icon>) @extends gtk::Widget, @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl Icon {
    pub fn new(s: &Shape) -> Self {
        let me: Self = glib::Object::builder().property("accessible-role", gtk::AccessibleRole::Presentation).build();
        let stroke = gsk::Stroke::new(s.width);
        stroke.set_line_cap(gsk::LineCap::Round);
        stroke.set_line_join(gsk::LineJoin::Round);
        let path = |p: &str| (!p.is_empty()).then(|| gsk::Path::parse(p).ok()).flatten();
        let _ = me.imp().0.set(Drawn { size: s.size, units: s.units, stroke, lines: path(s.lines), filled: path(s.filled) });
        me
    }
}
