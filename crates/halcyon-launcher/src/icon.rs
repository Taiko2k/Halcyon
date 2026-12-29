//! Icons, drawn as lines in the colour of the text, and the other things that are drawn here.

use gtk::glib;
use gtk::prelude::*;
use gtk::subclass::prelude::*;
use gtk::{graphene, gsk};

use crate::size::px;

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
    Shape { size, units: 24.0, width: 1.8, lines, filled: "" }
}

pub const MARK: Shape = Shape {
    size: 34,
    units: 64.0,
    width: 5.6,
    lines: "M49 43A20 20 0 1 1 32 12",
    filled: "M55 19A6 6 0 1 1 43 19A6 6 0 1 1 55 19ZM38.8 32A6.8 6.8 0 1 1 25.2 32A6.8 6.8 0 1 1 38.8 32Z",
};
pub const MARK_SMALL: Shape = Shape { size: 26, ..MARK };
/// Two entries of a list, ticked.
pub const JOBS: Shape = lines(20, "M4 7.5l1.5 1.5L8.5 6M12 7.5h8M4 16.5l1.5 1.5 3-3M12 16.5h8");
pub const MENU: Shape = lines(20, "M5 7h14M5 12h14M5 17h14");
pub const CROSS: Shape = lines(20, "M6 6l12 12M18 6L6 18");
pub const RETRY: Shape = lines(20, "M19 12a7 7 0 1 1-2.2-5.1M19 4v4h-4");
pub const BIN: Shape = lines(20, "M5 7h14M10 7V4.5h4V7M7 7l.8 12.5h8.4L17 7");
pub const RECALL: Shape = lines(20, "M4 9V4h5M20 9V4h-5M4 15v5h5M20 15v5h-5M13.5 12a1.5 1.5 0 1 1-3 0a1.5 1.5 0 1 1 3 0");
pub const BACK: Shape = lines(20, "M14 7l-5 5 5 5");
pub const ON: Shape = lines(18, "M10 7l5 5-5 5");
pub const TICK: Shape = lines(18, "M5 12.5l4.5 4.5L19 7.5");
pub const PLUS: Shape = lines(20, "M12 5v14M5 12h14");
pub const RESET: Shape = lines(17, "M5 5v5h5M5.5 10a7.5 7.5 0 1 1-1 4");
pub const RESET_ALL: Shape = Shape { size: 20, ..RESET };
pub const CONTROLLER: Shape = lines(22, "M16.5 6.5a4.5 4.5 0 1 1-9 0a4.5 4.5 0 1 1 9 0M9.5 10.5L10 20a2 2 0 0 0 4 0l.5-9.5M12 6.5h.01");
pub const TRACKER: Shape = lines(22, "M12 4v5M5 18l4.5-3M19 18l-4.5-3M15.5 12.5a3.5 3.5 0 1 1-7 0a3.5 3.5 0 1 1 7 0");
pub const SPEAKER: Shape = lines(22, "M4 9.5h3.5L12 5.500v13l-4.500-4H4ZM15.500 9a4.200 4.200 0 0 1 0 6M18 6.500a7.800 7.800 0 0 1 0 11");
pub const HOUSE: Shape = lines(22, "M4 11l8-7 8 7M6.5 9.5V20h11V9.5");
/// For a plugin without its own.
pub const PLUGIN: Shape = lines(22, "M5 3.5h9A1.5 1.5 0 0 1 15.5 5v7.5A1.5 1.5 0 0 1 14 14H5A1.5 1.5 0 0 1 3.5 12.5V5A1.5 1.5 0 0 1 5 3.5ZM19 9.5h.5A1.5 1.5 0 0 1 21 11v7a1.5 1.5 0 0 1-1.5 1.5H10A1.5 1.5 0 0 1 8.5 18v-.5");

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
        let _ = me.imp().0.set(Drawn { size: px(s.size), units: s.units, stroke, lines: path(s.lines), filled: path(s.filled) });
        me
    }
}

/// How full a battery is, around what has it; and the floor where devices are not.
mod drawn {
    use std::cell::Cell;

    use super::*;

    const SIZE: f32 = 56.0;
    const LINE: f32 = 4.0;

    #[derive(Default)]
    pub struct Ring(pub(super) Cell<Option<f32>>);

    #[glib::object_subclass]
    impl ObjectSubclass for Ring {
        const NAME: &'static str = "HalcyonRing";
        type Type = super::Ring;
        type ParentType = gtk::Widget;
    }

    impl ObjectImpl for Ring {}

    impl WidgetImpl for Ring {
        fn measure(&self, _: gtk::Orientation, _: i32) -> (i32, i32, i32, i32) {
            (px(SIZE as i32), px(SIZE as i32), -1, -1)
        }

        fn snapshot(&self, to: &gtk::Snapshot) {
            let w = self.obj();
            to.translate(&graphene::Point::new(w.width() as f32 / 2.0, w.height() as f32 / 2.0));
            let scale = w.width().min(w.height()) as f32 / SIZE;
            to.scale(scale, scale);
            // It begins at the top.
            to.rotate(-90.0);
            let r = (SIZE - LINE) / 2.0;
            let around = gsk::PathBuilder::new();
            around.add_circle(&graphene::Point::zero(), r);
            let around = around.to_path();
            to.append_stroke(&around, &gsk::Stroke::new(LINE), &gtk::gdk::RGBA::new(0.22, 0.216, 0.231, 1.0));
            if let Some(part) = self.0.get().filter(|p| *p > 0.0) {
                let stroke = gsk::Stroke::new(LINE);
                let length = std::f32::consts::TAU * r;
                if part < 1.0 {
                    stroke.set_dash(&[length * part, length]);
                    stroke.set_line_cap(gsk::LineCap::Round);
                }
                to.append_stroke(&around, &stroke, &w.color());
            }
        }
    }

    #[derive(Default)]
    pub struct Floor;

    #[glib::object_subclass]
    impl ObjectSubclass for Floor {
        const NAME: &'static str = "HalcyonFloor";
        type Type = super::Floor;
        type ParentType = gtk::Widget;
    }

    impl ObjectImpl for Floor {}

    impl WidgetImpl for Floor {
        fn snapshot(&self, to: &gtk::Snapshot) {
            let (w, h) = (self.obj().width() as f32, self.obj().height() as f32);
            let top = h * 0.19;
            let all = gsk::PathBuilder::new();
            for i in -12..=12 {
                let x = i as f32;
                all.move_to(w / 2.0 + x * 14.0, top);
                all.line_to(w / 2.0 + x * 95.0, h);
            }
            for i in 0..7 {
                let y = top + (h - top) * (i as f32 / 6.0).powf(1.9);
                all.move_to(0.0, y);
                all.line_to(w, y);
            }
            let bounds = graphene::Rect::new(0.0, 0.0, w, h);
            let line = |a| gtk::gdk::RGBA::new(0.29, 0.282, 0.302, a);
            to.push_clip(&bounds);
            to.push_stroke(&all.to_path(), &gsk::Stroke::new(1.0));
            to.append_linear_gradient(&bounds, &graphene::Point::new(0.0, top), &graphene::Point::new(0.0, h), &[gsk::ColorStop::new(0.0, line(0.0)), gsk::ColorStop::new(1.0, line(0.75))]);
            to.pop();
            to.pop();
        }
    }
}

glib::wrapper! {
    pub struct Ring(ObjectSubclass<drawn::Ring>) @extends gtk::Widget, @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl Ring {
    pub fn new() -> Self {
        glib::Object::builder().property("accessible-role", gtk::AccessibleRole::Presentation).build()
    }

    /// 0 to 1. None: it doesn't say.
    pub fn set(&self, part: Option<f32>) {
        if self.imp().0.replace(part) != part {
            self.queue_draw();
        }
    }
}

glib::wrapper! {
    pub struct Floor(ObjectSubclass<drawn::Floor>) @extends gtk::Widget, @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl Floor {
    pub fn new() -> Self {
        glib::Object::builder().property("accessible-role", gtk::AccessibleRole::Presentation).build()
    }
}
