//! Halcyon UI toolkit. Compiles for wasm32-unknown-unknown (module side: layout, text shaping,
//! hit testing, display list) and native; the Vulkan renderer (feature `render`) is host side.

pub use halcyon_proto::display;
pub mod doc;
pub mod lasers;
mod motion;
pub mod text;
pub mod theme;
pub mod ui;

#[cfg(feature = "render")]
pub mod render;

pub use text::{FontBlob, Fonts};
pub use theme::{TextStyle, Theme};
pub use ui::{AlignItemsReexport, Div, Event, Id, PanelSize, Ui, gap_size, shorten};
