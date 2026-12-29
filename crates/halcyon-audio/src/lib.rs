//! The desktop's audio while Halcyon runs, and how the desktop's own setup comes back.
//!
//! * [`devices`]: the preferred output and input of the settings page.
//! * [`patchbay`]: routing and the audio profiles.
//! * [`recovery`]: who may put things back after a crash: the next Halcyon, or the launcher while
//!   none runs.

pub mod devices;
pub mod patchbay;
pub mod recovery;
