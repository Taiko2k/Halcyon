//! Record sleeves with weight: many thin square boxes that fall on a floor, lie on each other, and
//! are picked up and thrown. [`World`] is the simulation, [`Runner`] keeps one on a thread, so that
//! no frame ever waits for it. No drawing and no music in here.

mod contact;
mod runner;
mod world;

pub use runner::{Runner, Seen};
pub use world::{STEP, World};

/// Half the width and height of a sleeve, m: 31.5 cm, as a real one.
pub const HALF: f32 = 0.1575;
/// Half its thickness as it is drawn, m.
pub const HALF_THICK: f32 = 0.0018;
