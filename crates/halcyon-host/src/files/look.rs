//! The look of a file object ("Strata"): three floating sheets of glass. The back one has the
//! colour of the file's kind, the middle one its picture or icon and, on a short stem below, the
//! nodes to drag from (copy, move), the front one is clear and says what it is. On its right edge
//! is the three-dot button that opens the menu. Something without a place of the user's on the disk
//! glows all round: lilac with a clock is a temporary file, lilac with a question mark is only in
//! memory.

mod board;
mod crop;
pub mod deck;
mod folder;
mod gizmo;
mod hex;
mod gun;
pub(super) mod records;
mod menu;
pub mod player;
pub mod text;
pub mod tracks;
pub mod unpack;

use std::collections::HashMap;
use std::path::Path;

use halcyon_dnd::Action;
use halcyon_proto::display::{Border, DisplayList, Fill, GlyphRun, Image, Primitive, Radii, Rect, Rgba, Shadow, Stop};
use halcyon_ui::text::TextLayout;
use halcyon_ui::{Fonts, TextStyle};
use glam::Vec2;

use super::object::{Body, CONTENTS_EM, DOTS_RADIUS_EM, EM, NODE_DROP_EM, NODE_RADIUS_EM, NODE_SIDE_EM, State};
pub use board::Stack;
pub use crop::CropFace;
pub use hex::{HexFace, layout as hex_layout};
pub use folder::Page;
pub use gizmo::Face;
pub use gun::GunFace;
pub use menu::{Content, Side};

/// Panel px per em.
const PX: f32 = 10.0;
/// Room beside, and above and below the middle sheet, for the nodes with their icons, em.
const MARGIN: Vec2 = Vec2::new(3.6, 5.4);
/// Size of a node's icon, and its centre below the node's, em.
const NODE_ICON: f32 = 1.6;
const NODE_ICON_DROP: f32 = 2.3;
const RADIUS: f32 = 1.4;
/// Area of an object with a picture, em², and the shapes it is kept within (width / height): always
/// wider than tall. An upright picture shows its middle, and all of itself when it is opened.
const AREA: f32 = 190.0;
const SHAPES: [f32; 2] = [1.25, 1.9];
const PLAIN: Vec2 = Vec2::new(18.0, 12.0);
/// A link: wide and low, em, with its icon in a round field of this radius.
const LINK: Vec2 = Vec2::new(27.0, 8.0);
const LINK_ICON: f32 = 2.4;
/// The address of a link.
const LINK_PALE: Rgba = Rgba::new(218, 207, 242, 255);
/// Room beside the front sheet for the three-dot button, em.
const FRONT_MARGIN: f32 = 1.8;
const SAVE_SIZE: Vec2 = Vec2::new(6.0, 2.8);
const SAVE_GAP: f32 = 0.7;

pub(super) fn save_half() -> Vec2 {
    SAVE_SIZE * EM * 0.5
}

/// The button on a closed text.
pub(super) fn expand_half() -> Vec2 {
    Vec2::splat(13.0 / PX * EM)
}

pub(super) fn expand_center(half: Vec2, gap: f32) -> glam::Vec3 {
    (half - expand_half() - Vec2::splat(6.0 / PX * EM)).extend(gap)
}

pub(super) fn save_center(half: Vec2) -> glam::Vec3 {
    glam::Vec3::new(half.x + SAVE_GAP * EM + save_half().x, half.y - save_half().y, 0.0)
}
/// Texts that were laid out are kept, up to this many: the names in a folder that is scrolled.
const TEXTS: usize = 600;
/// Longer side of the full picture, em (0.5 m).
const EXPANDED: f32 = 59.0;

// Each colour has one meaning.
/// Connected, working, chosen or ready; and the edge of what is not saved.
const LIVE: Rgba = Rgba::new(184, 152, 250, 255);
/// Pointed at, open, or being typed into.
const LIT: Rgba = Rgba::new(242, 170, 207, 255);
const LIT_PALE: Rgba = Rgba::new(251, 221, 236, 255);
const COPY: Rgba = LIT;
/// Much darker than a copy, for those who see no difference in hue.
const MOVE: Rgba = Rgba::new(192, 74, 144, 255);
/// Never without a sign or words, like the next one.
const WARN: Rgba = Rgba::new(255, 179, 107, 255);
const ERROR: Rgba = Rgba::new(242, 118, 107, 255);
/// The edge of a sheet at rest, and the line to a node.
const EDGE: Rgba = Rgba::new(218, 207, 242, 255);
const STEM: Rgba = Rgba::new(185, 181, 193, 170);
/// A gizmo's sheets: the one behind, and the front one from top to bottom.
const BEHIND: Rgba = Rgba::new(117, 96, 168, 255);
const SHEET_TOP: Rgba = Rgba::new(20, 20, 22, 255);
const SHEET_END: Rgba = Rgba::new(10, 10, 11, 255);
/// The front sheet of a file or folder.
const GLASS: [Rgba; 2] = [Rgba::new(35, 35, 39, 240), Rgba::new(16, 16, 18, 247)];
/// Words on a filled button.
const INK: Rgba = Rgba::new(20, 18, 23, 255);

/// The colours of the sort gun and the printer, which go with their models.
mod machine {
    use super::Rgba;

    pub const AMBER: Rgba = Rgba::new(255, 184, 107, 255);
    pub const RED: Rgba = Rgba::new(255, 92, 84, 255);
    pub const CYAN: Rgba = Rgba::new(84, 226, 255, 255);
    pub const DARK: Rgba = Rgba::new(8, 10, 15, 255);
    pub const WHITE: Rgba = Rgba::new(255, 255, 255, 255);
    pub const PALE: Rgba = Rgba::new(206, 214, 224, 255);
}

const DARK: Rgba = Rgba::new(10, 10, 11, 255);
const WHITE: Rgba = Rgba::new(241, 238, 247, 255);
const PALE: Rgba = Rgba::new(185, 181, 193, 255);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Document,
    Image,
    Video,
    Audio,
    Archive,
    Code,
    Folder,
}

impl Kind {
    /// By extension, in lower case.
    pub fn of(ext: &str) -> Self {
        match ext {
            "png" | "jpg" | "jpeg" | "jpe" | "jfif" | "gif" | "webp" | "avif" | "heic" | "heif" | "jxl" | "svg" | "bmp" | "tif" | "tiff" | "ico" | "xcf" | "kra"
            | "psd" | "raw" | "dng" | "cr2" | "cr3" | "nef" | "arw" | "exr" => Kind::Image,
            "mp4" | "mkv" | "webm" | "mov" | "avi" | "m4v" | "ogv" | "mpg" | "mpeg" | "wmv" => Kind::Video,
            "mp3" | "flac" | "ogg" | "oga" | "opus" | "wav" | "m4a" | "aac" | "wma" | "aiff" | "mid" | "midi" | "ape" | "tta" | "wv" => Kind::Audio,
            "zip" | "tar" | "gz" | "tgz" | "tbz" | "tbz2" | "txz" | "tzst" | "xz" | "bz2" | "zst" | "7z" | "rar" | "iso" | "deb" | "rpm" | "flatpak" | "appimage" => Kind::Archive,
            "rs" | "c" | "h" | "cpp" | "hpp" | "cc" | "py" | "js" | "ts" | "tsx" | "jsx" | "go" | "java" | "kt" | "swift" | "rb" | "php" | "sh" | "fish" | "lua" | "cs"
            | "zig" | "html" | "css" | "scss" | "json" | "toml" | "yaml" | "yml" | "xml" | "qml" | "sql" | "glsl" | "frag" | "vert" | "wgsl" => Kind::Code,
            _ => Kind::Document,
        }
    }

    pub fn color(self) -> Rgba {
        match self {
            Kind::Document => PALE,
            Kind::Image => Rgba::new(128, 214, 176, 255),
            Kind::Video => Rgba::new(236, 134, 150, 255),
            Kind::Audio => Rgba::new(186, 160, 240, 255),
            Kind::Archive => Rgba::new(226, 212, 140, 255),
            Kind::Code => Rgba::new(165, 162, 171, 255),
            Kind::Folder => Rgba::new(210, 206, 217, 255),
        }
    }

    /// A picture may be found for it.
    pub fn has_picture(self) -> bool {
        matches!(self, Kind::Image | Kind::Video | Kind::Audio | Kind::Document)
    }

    /// As in "image files".
    pub fn name(self) -> &'static str {
        &self.icon()[5..]
    }

    pub(super) fn icon(self) -> &'static str {
        match self {
            Kind::Document => "file:document",
            Kind::Image => "file:image",
            Kind::Video => "file:video",
            Kind::Audio => "file:audio",
            Kind::Archive => "file:archive",
            Kind::Code => "file:code",
            Kind::Folder => "file:folder",
        }
    }
}

/// A folder on the page of the file manager: a filled shape.
pub(super) const FULL_FOLDER: &str = "file:folder-full";

/// The picture of a kind, by its image id.
pub fn icon_svg(id: &str) -> Option<String> {
    if id == FULL_FOLDER {
        // The back with its tab shows a little darker above the front.
        return Some("<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 24 24'><g fill='#fff' stroke='#fff' stroke-width='2' stroke-linejoin='round'><path d='M3.500 5.500h6l2 2.500h9v10.500h-17z' opacity='0.6'/><path d='M3.500 10.500h17v8h-17z'/></g></svg>".into());
    }
    let path = match id.strip_prefix("file:")? {
        "document" => "M6 3h8l4 4v14H6zM14 3v4h4M9 12h6M9 16h6",
        "blank" => "M6 3h8l4 4v14H6zM14 3v4h4",
        "cut" => "M8.600 15.400L19 4M15.400 15.400L5 4M9 18a2.700 2.700 0 11-5.400 0 2.700 2.700 0 015.400 0zM20.400 18a2.700 2.700 0 11-5.400 0 2.700 2.700 0 015.400 0z",
        "paste" => "M9 5H5.500v15.500h13V5H15M9 3h6v4H9zM9 12h6M9 16h4",
        "select" => "M4 8V4h4M16 4h4v4M20 16v4h-4M8 20H4v-4M8 10h8M8 14h8",
        "mic" => "M12 3.500a3 3 0 013 3v5a3 3 0 01-6 0v-5a3 3 0 013-3zM6 11.500a6 6 0 0012 0M12 17.500v3.500",
        "image" => "M4 5h16v14H4zM4 16l5-5 4 4 3-3 4 4M15.5 8.5h.01",
        "video" | "video-large" => "M3.5 5.5h17v13h-17zM10 9v6l5-3z",
        "audio" => "M9 17.5V6l10-2v11.5M9 17.5a2.5 2.5 0 11-5 0 2.5 2.5 0 015 0zM19 15.500a2.5 2.5 0 11-5 0 2.5 2.5 0 015 0z",
        "archive" => "M4 4h16v5H4zM5.500 9v11h13V9M10 13h4",
        "extract" => "M4.500 13.500v6.500h15v-6.500M12 16V4M7.500 8.500L12 4l4.500 4.500",
        "lock" => "M6 11h12v9H6zM8.500 11V8a3.500 3.500 0 017 0v3",
        "alert" => "M20.500 12a8.500 8.500 0 11-17 0 8.500 8.500 0 0117 0zM12 7.500v5.500M12 16.400h.01",
        "code" => "M8.500 7L3.500 12l5 5M15.500 7l5 5-5 5M13.500 5l-3 14",
        "crop" | "crop-tool" | "crop-large" => "M7 2.500V17h14.500M2.500 7H17v14.500",
        "turn-left" => "M9 4.500L4.500 9 9 13.500M4.500 9H14a5.500 5.500 0 010 11h-4",
        "turn-right" => "M15 4.500L19.500 9 15 13.500M19.500 9H10a5.500 5.500 0 000 11h4",
        "flip" => "M12 3v18M9 7v11H3zM15 7v11h6z",
        "flop" => "M3 12h18M7 9h11V3zM7 15h11v6z",
        "hex" => "M8 3.500h8l5 8.500-5 8.500H8L3 12zM9.500 9v6M14.500 9v6M9.500 12h5",
        "expand" => "M14 4.500h5.500V10M10 19.500H4.500V14M19.500 4.500L13.500 10.500M4.500 19.500l6-6",
        "shrink" => "M19.500 10H14V4.500M4.500 14H10v5.500M14 10l6-6M10 14l-6 6",
        "link" => "M7.927 10.642L5.721 12.849A3.840 3.840 0 0 0 11.151 18.279L13.358 16.073M10.642 7.927L12.849 5.721A3.840 3.840 0 0 1 18.279 11.151L16.073 13.358M9.624 14.376L14.376 9.624",
        "copy" => "M8.500 8.500h12v12h-12zM15.500 8.500v-5h-12v12h5",
        "move" => "M3 12h17M13.500 5.500L20 12l-6.500 6.500",
        "folder" | "folder-small" => "M3.500 6h6l2 2.500h9V19h-17z",
        "folder-new" => "M3.500 6h6l2 2.500h9V19h-17zM12 11v5.500M9.250 13.750h5.500",
        "manager" => "M3.500 5h6l2 2.500h9V19h-17zM3.500 11h17M8 15h5",
        "disk" => "M3.500 13h17v6h-17zM3.500 13L6.500 5h11L20.500 13M16.800 16h.01",
        "download" => "M12 4v11M7 10.500l5 5 5-5M4.500 20h15",
        "up" => "M12 18V6M7 11l5-5 5 5",
        "open" => "M10 5H5v14h14v-5M13.500 4.500h6v6M19 5l-8.500 8.500",
        "away" => "M6 6l12 12M18 6L6 18",
        "trash" => "M4 6.500h16M9 6.500V4h6v2.500M6.500 6.500l1 13.500h9l1-13.500M10.200 10.500v5.500M13.800 10.500v5.500",
        "more" => "M9 5l7 7-7 7",
        "dots" => "M12 5h.01M12 12h.01M12 19h.01",
        "sliders" => "M4 8h8M17 8h3M4 16h3M12 16h8M14.500 5.500v5M9.500 13.500v5",
        "check" => "M5 12.500l4.500 4.500L19 7.500",
        "gizmos" => "M12 3l8 4.500v9L12 21l-8-4.500v-9zM4 7.500l8 4.500 8-4.500M12 12v9",
        "gun" => "M12 4.500L19.500 18.500H4.500zM1.500 13.500L8 11.500M16 11.500L22.500 9.500M17 13.500L22.500 14.500",
        "into" => "M3 12h13M11 6.500L16.500 12 11 17.500M20.500 4.500v15",
        "empty" => "M12 4v14.500M6.500 13L12 18.500 17.500 13",
        "out" => "M12 3v13M6.500 11L12 16.500 17.500 11M4.500 20.500h15",
        "clock" => "M20.500 12a8.500 8.500 0 11-17 0 8.500 8.500 0 0117 0zM12 7v5.500l3.500 2",
        "no" => "M20.500 12a8.500 8.500 0 11-17 0 8.500 8.500 0 0117 0zM6 6l12 12",
        // Its centre of mass is in the middle.
        "play" => "M7.500 4.500v15l12.500-7.500z",
        "pause" => "M6.500 5h3v14h-3zM14.500 5h3v14h-3z",
        "records" | "records-large" => "M10 18.500H3.500v-15h14V8M20.500 15.500a5 5 0 11-10 0 5 5 0 0110 0zM15.500 15.500h.01",
        "track-back" => "M18 5.500v13L8.500 12zM6 5.500v13",
        "track-next" => "M6 5.500v13l9.500-6.500zM18 5.500v13",
        "again" => "M19.500 12a7.500 7.500 0 11-2.200-5.300L19.500 9M19.500 4v5h-5",
        "graph" => "M3.500 5h6v5h-6zM3.500 15h6v5h-6zM15 9.500h6v5.500h-6zM9.500 7.500h2.500l3 3.500M9.500 17.500h2.500l3-4",
        "prompt" => "M4.500 6.500h15M4.500 12h11M4.500 17.500h7",
        "question" => "M7.500 8.500a4.500 4.500 0 119 0c0 3-4.500 3.500-4.500 6.500M12 19.500h.01",
        "printer" => "M7 9V3.500h10V9M6.500 17H3.500V9h17v8h-3M7 14h10v6.500H7z",
        "one-page" => "M6.500 3.500h11v17h-11zM9.500 8h5M9.500 12h5M9.500 16h3",
        "two-pages" => "M2.500 5h9.500v14H2.500zM12 5h9.500v14H12M5 9.500h4.500M5 13h4.500M14.500 9.500H19M14.500 13H19",
        "rename" => "M4 20h16M5 15.500V12L14.500 3.500l3.500 3.500L8.500 15.500z",
        _ => return None,
    };
    if matches!(id, "file:play" | "file:pause" | "file:track-back" | "file:track-next") {
        // Those of the players are full.
        return Some(format!("<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 24 24'><path d='{path}' fill='#fff' stroke='#fff' stroke-width='2' stroke-linejoin='round'/></svg>"));
    }
    // Those of the nodes and the menu are shown small.
    let width = if matches!(id, "file:crop-tool" | "file:turn-left" | "file:turn-right" | "file:flip" | "file:flop") { 1.8 } else if id == "file:dots" { 3.4 } else if id == "file:check" { 2.6 } else if id == "file:sliders" { 2.1 } else if matches!(id, "file:video-large" | "file:crop-large") { 1.2 } else if matches!(id, "file:link" | "file:extract" | "file:copy" | "file:move" | "file:folder-small" | "file:folder-new" | "file:open" | "file:away" | "file:trash" | "file:more" | "file:rename" | "file:no" | "file:into" | "file:gizmos" | "file:manager" | "file:out" | "file:empty" | "file:prompt" | "file:question" | "file:printer" | "file:clock" | "file:again" | "file:expand" | "file:shrink" | "file:blank" | "file:cut" | "file:paste" | "file:select" | "file:mic" | "file:one-page" | "file:two-pages") { 2.0 } else { 1.3 };
    Some(format!(
        "<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 24 24'><path d='{path}' fill='none' stroke='#fff' stroke-width='{width}' stroke-linecap='round' stroke-linejoin='round'/></svg>"
    ))
}

/// How a node looks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Glow {
    /// A wire is out that doesn't fit.
    Dim,
    Idle,
    Lit,
    Pulse(u8),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Dots {
    Idle,
    /// A press would open the menu.
    Lit,
    /// The menu is open.
    Open,
}

impl Dots {
    /// Fill, edge and what is on it.
    fn colors(self) -> (Rgba, Rgba, Rgba) {
        match self {
            Dots::Idle => (DARK.with_alpha(0.98), EDGE.with_alpha(0.75), WHITE),
            Dots::Lit => (Rgba::new(51, 35, 44, 255), LIT, LIT),
            Dots::Open => (LIT, LIT, INK),
        }
    }
}

/// It has no place on the disk that the user chose.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mark {
    /// A file of Halcyon's own, which may be deleted later.
    Temporary,
    /// Only in memory.
    Transient,
}

impl Mark {
    fn color(self) -> Rgba {
        match self {
            Mark::Temporary => LIVE,
            Mark::Transient => LIVE,
        }
    }
}

/// Everything the drawing depends on; the panels are only drawn again when it changes.
#[derive(Clone, Debug, PartialEq)]
pub struct View {
    pub kind: Kind,
    pub label: String,
    pub name: String,
    pub size: String,
    /// Image id and size, px.
    pub picture: Option<(String, (u32, u32))>,
    /// The files of an open folder.
    pub page: Option<Page>,
    pub expanded: bool,
    /// It plays, or can.
    pub card: Option<player::Card>,
    /// A grip would take it.
    pub lit: bool,
    /// A press would drag from this node, or does: copy, move.
    pub node_lit: [Glow; 2],
    /// The same for the node of what is in a folder, if it is one.
    pub contents: Option<Glow>,
    /// The nodes: not while the object is only passing through.
    pub node: bool,
    /// The three-dot button, if it is there.
    pub dots: Option<Dots>,
    /// The settings button of a gizmo, and its height like in [`Body::settings`].
    pub settings: Option<(Dots, f32)>,
    pub mark: Option<Mark>,
    /// Letting go joins it with something close by.
    pub joins: bool,
    /// The targeted folder action and its pulse strength.
    pub drop_glow: Option<(Action, u8)>,
    /// A text that can be written on, large or small.
    pub sheet: Option<text::SheetFace>,
    /// It has a button to open it, which may be pointed at.
    pub expand: Option<bool>,
    pub save: bool,
    pub save_lit: bool,
    /// A link to a web page: what it is called is its name, and its size the address.
    pub link: bool,
    /// It is an archive that is being unpacked.
    pub strip: Option<unpack::Strip>,
    /// It is a gizmo.
    pub face: Option<Face>,
}

impl View {
    fn color(&self) -> Rgba {
        if self.link {
            return LIVE;
        }
        if self.face.is_some() || self.mark == Some(Mark::Transient) {
            return BEHIND;
        }
        if self.kind != Kind::Audio {
            return self.kind.color();
        }
        let extension = Path::new(&self.name).extension().and_then(|ext| ext.to_str()).unwrap_or_default();
        match extension.to_ascii_lowercase().as_str() {
            "mp3" => Rgba::new(0xFF, 0x82, 0x50, 255),
            "flac" => Rgba::new(0x9C, 0xF9, 0x4F, 255),
            "m4a" | "aiff" => Rgba::new(0x51, 0xDC, 0xE1, 255),
            "ogg" | "oga" => Rgba::new(0xF4, 0xF4, 0x4E, 255),
            "wma" => Rgba::new(0xD5, 0x4F, 0xF7, 255),
            "ape" => Rgba::new(0xF7, 0x4F, 0x4F, 255),
            "tta" => Rgba::new(0x5E, 0x4E, 0xF4, 255),
            "opus" => Rgba::new(0xF7, 0x4F, 0x92, 255),
            "aac" => Rgba::new(0x4F, 0xF7, 0xA8, 255),
            "wv" => Rgba::new(0xE5, 0x17, 0x12, 255),
            _ => self.kind.color(),
        }
    }

    /// Size of its sheets, em.
    pub fn sheet(&self) -> Vec2 {
        if let Some(p) = &self.page {
            return p.sheet();
        }
        if let Some(f) = &self.face {
            return f.sheet();
        }
        if let Some(s) = &self.sheet {
            return text::plan(s.large).size / PX;
        }
        if let Some(s) = &self.strip {
            return s.sheet();
        }
        if self.link {
            return LINK;
        }
        if let Some(c) = self.card {
            return c.sheet();
        }
        let Some((_, (w, h))) = &self.picture else { return PLAIN };
        let shape = *w as f32 / (*h).max(1) as f32;
        if self.expanded {
            return if shape >= 1.0 { Vec2::new(EXPANDED, EXPANDED / shape) } else { Vec2::new(EXPANDED * shape, EXPANDED) }.max(Vec2::splat(4.0));
        }
        let shape = shape.clamp(SHAPES[0], SHAPES[1]);
        Vec2::new((AREA * shape).sqrt(), (AREA / shape).sqrt())
    }

    pub fn half_m(&self) -> Vec2 {
        self.sheet() * EM * 0.5
    }
}

pub fn width_m(list: &DisplayList) -> f32 {
    list.size[0] / PX * EM
}

/// Text, size, weight, room and whether all digits are as wide.
type TextKey = (String, u32, u16, u32, bool);

pub struct Look {
    fonts: Fonts,
    /// Laid out at the origin, with their width.
    texts: HashMap<TextKey, (Vec<GlyphRun>, f32)>,
    /// Those of the hex viewer, by size.
    letters: HashMap<(char, u32), hex::One>,
}

fn vertical(stops: &[(f32, Rgba)]) -> Fill {
    Fill::Linear { from: [0.0, 0.0], to: [0.0, 1.0], stops: stops.iter().map(|&(at, color)| Stop { at, color }).collect() }
}

fn plate(rect: Rect, fill: Fill, width: f32, color: Rgba) -> Primitive {
    Primitive::Rect { rect, radii: Radii::all(RADIUS * PX), fill, border: Some(Border { width, color }), shadow: None }
}

fn disc(x: f32, y: f32, r: f32, fill: Rgba, border: Option<Border>, shadow: Option<Shadow>) -> Primitive {
    Primitive::Rect { rect: Rect::new(x - r, y - r, 2.0 * r, 2.0 * r), radii: Radii::all(r), fill: Fill::Solid(fill), border, shadow }
}

impl Look {
    pub fn new() -> Self {
        Self { fonts: Fonts::embedded(), texts: HashMap::new(), letters: HashMap::new() }
    }

    /// Back, middle and front sheet, each centred on the object's axis.
    pub fn sheets(&mut self, v: &View) -> [DisplayList; 3] {
        if let Some(f) = &v.face && let Some(c) = &f.crop {
            return self.crop_sheets(v, f, c);
        }
        if let Some(s) = &v.strip {
            return self.strip_sheets(v, s);
        }
        let size = v.sheet() * PX;
        let sheet = Rect::new(0.0, 0.0, size.x, size.y);
        let tone = v.color();
        let mut back = DisplayList::new([size.x, size.y], 2.0);
        let side = if v.save { SAVE_SIZE.x + SAVE_GAP + 0.3 } else { FRONT_MARGIN } * PX;
        let mut front = DisplayList::new([size.x + 2.0 * side, size.y], 2.0);
        let clear = Rect::new(side, 0.0, size.x, size.y);
        let m = MARGIN * PX;
        let mut middle = DisplayList::new([size.x + 2.0 * m.x, size.y + 2.0 * m.y], 2.0);
        let large = v.sheet.as_ref().is_some_and(|s| s.large);
        let framed_picture = v.expanded && v.sheet.is_none() && v.kind == Kind::Image && v.picture.is_some();
        if let Some(page) = &v.page {
            self.folder(page, v.lit, [&mut back.prims, &mut middle.prims, &mut front.prims], [[0.0, 0.0], [m.x, m.y], [side, 0.0]]);
        } else if large || v.face.as_ref().is_some_and(|f| f.hex.is_some()) {
            back.prims.push(plate(sheet, Fill::Solid(SHEET_TOP.with_alpha(0.35)), 1.0, LIVE.with_alpha(0.12)));
        } else if !v.expanded {
            let fill = Fill::Linear { from: [0.8, 0.0], to: [0.2, 1.0], stops: vec![Stop { at: 0.0, color: tone.with_alpha(0.85) }, Stop { at: 1.0, color: tone.with_alpha(0.3) }] };
            back.prims.push(plate(sheet, fill, 1.2, tone.with_alpha(0.9)));
        } else if !framed_picture {
            back.prims.push(plate(sheet, Fill::Solid(tone.with_alpha(0.25)), 1.0, tone.with_alpha(0.5)));
        }

        let inner = Rect::new(m.x, m.y, size.x, size.y);
        let preview = v.drop_glow.map(|(action, pulse)| {
            let color = match action { Action::Copy => COPY, Action::Move => MOVE };
            (color, 0.35 + 0.65 * f32::from(pulse) / 8.0)
        });
        let normal_glow = if v.joins { Some(LIVE) } else { v.mark.map(Mark::color) };
        if let Some((color, gain)) = preview.or(normal_glow.map(|color| (color, 1.0))) {
            // The glow goes out from the edge; the sheet itself is drawn over its inside.
            for (out, alpha) in [(7.0, 0.16), (4.5, 0.26), (2.2, 0.5)] {
                let r = Rect::new(inner.x - out, inner.y - out, inner.w + 2.0 * out, inner.h + 2.0 * out);
                middle.prims.push(Primitive::Rect { rect: r, radii: Radii::all(RADIUS * PX + out), fill: Fill::None, border: Some(Border { width: 3.0, color: color.with_alpha(alpha * gain) }), shadow: None });
            }
            middle.prims.push(plate(inner, Fill::None, 2.4, color.with_alpha(gain)));
        }
        self.middle(v, tone, inner, &mut middle.prims);

        if let Some((color, gain)) = preview && !framed_picture && v.page.is_some() {
            front.prims.push(plate(clear, Fill::None, 2.2, color.with_alpha(gain)));
        }
        let keys = v.sheet.as_ref().is_some_and(|s| s.keys);
        let edge = if let Some((color, gain)) = preview { color.with_alpha(gain) } else if v.joins { LIVE } else if v.lit || keys { LIT } else if let Some(mark) = v.mark { mark.color() } else { EDGE.with_alpha(if large || v.face.as_ref().is_some_and(|f| f.board.is_some() || f.hex.is_some()) { 0.18 } else { 0.47 }) };
        let edge_width = if preview.is_some() { 2.2 } else if v.lit || keys || v.joins || v.mark.is_some() { 1.8 } else { 1.0 };
        if framed_picture {
            // The border and image share a surface so the edges stay aligned up close.
            middle.prims.push(plate(inner, Fill::None, edge_width, edge));
        } else if v.page.is_none() {
            let glass = v.expanded || v.face.as_ref().is_some_and(|f| f.board.is_some() || f.hex.is_some());
            front.prims.push(plate(clear, if glass { Fill::None } else { vertical(&[(0.0, WHITE.with_alpha(0.1)), (0.3, WHITE.with_alpha(0.01)), (1.0, DARK.with_alpha(0.2))]) }, edge_width, edge));
        }
        if !v.expanded && v.face.is_none() {
            // Light catches the upper edge.
            front.prims.push(Primitive::Line { from: [side + RADIUS * PX, 0.8], to: [side + size.x - RADIUS * PX, 0.8], width: 1.2, color: if v.lit { LIT } else { WHITE.with_alpha(0.9) } });
            if v.link {
                self.link(v, clear, &mut front.prims);
            }
            // The button is beside the end of it.
            let end = if v.dots.is_some() { 24.0 } else { 18.0 };
            if !v.link {
                self.caption(v, Rect::new(side + 10.0, size.y - 32.0, size.x - end, 25.0), &mut front.prims);
            }
        }
        if let Some(lit) = v.expand {
            // On the upper right corner, like the button that makes the open one small again.
            let (half, at) = (expand_half() / EM * PX, expand_center(v.half_m(), 0.0).truncate() / EM * PX);
            let r = Rect::new(side + size.x * 0.5 + at.x - half.x, size.y * 0.5 - at.y - half.y, 2.0 * half.x, 2.0 * half.y);
            front.prims.push(board::rounded(r, 7.0, if lit { LIT.with_alpha(0.2) } else { DARK.with_alpha(0.5) }, None));
            front.prims.push(Primitive::Image(Image { id: "file:expand".into(), rect: Rect::new(r.x + r.w * 0.5 - 8.0, r.y + r.h * 0.5 - 8.0, 16.0, 16.0), tint: Some(if lit { LIT } else { PALE }) }));
        }
        if let Some(mark) = v.mark {
            // On the upper left corner, with a sign that tells the two apart.
            let (x, y, color) = (side + 15.0, 15.0, mark.color());
            front.prims.push(disc(x, y, 10.5, DARK.with_alpha(0.92), Some(Border { width: 1.6, color }), None));
            match mark {
                Mark::Temporary => front.prims.push(Primitive::Image(Image { id: "file:clock".into(), rect: Rect::new(x - 8.0, y - 8.0, 16.0, 16.0), tint: Some(color) })),
                Mark::Transient => self.centered("?", 14.5, 700, WHITE, x - 10.0, y - 9.5, 20.0, &mut front.prims),
            }
        }
        let mut body = Body::new(Default::default(), Default::default(), v.half_m(), State::Resting);
        body.settings = v.settings.map(|s| s.1);
        let round = |front: &mut DisplayList, at: glam::Vec3, state: Dots| {
            let at = at.truncate() / EM * PX;
            let (x, y) = (side + size.x * 0.5 + at.x, size.y * 0.5 - at.y);
            let (fill, edge, ink) = state.colors();
            front.prims.push(disc(x, y, DOTS_RADIUS_EM * PX, fill, Some(Border { width: 1.3, color: edge }), None));
            (x, y, ink)
        };
        if let Some(((state, _), at)) = v.settings.zip(body.settings_at()) {
            let (x, y, ink) = round(&mut front, at, state);
            front.prims.push(Primitive::Image(Image { id: "file:sliders".into(), rect: Rect::new(x - 8.0, y - 8.0, 16.0, 16.0), tint: Some(ink) }));
        }
        if let Some(dots) = v.dots {
            let (x, y, ink) = round(&mut front, body.dots_at(), dots);
            for dy in [-5.0, 0.0, 5.0] {
                front.prims.push(disc(x, y + dy, 1.5, ink, None, None));
            }
        }
        if v.save {
            let button = Rect::new(clear.right() + SAVE_GAP * PX, 0.0, SAVE_SIZE.x * PX, SAVE_SIZE.y * PX);
            front.prims.push(plate(button, Fill::Solid(if v.save_lit { LIVE } else { DARK }), 1.8, LIVE));
            self.centered("Save", 15.0, 700, if v.save_lit { DARK } else { LIVE }, button.x, button.y + 4.0, button.w, &mut front.prims);
        }
        for list in [&mut back, &mut middle, &mut front] {
            list.font_table_hash = Some(self.fonts.table_info().hash);
        }
        [back, middle, front]
    }

    fn middle(&mut self, v: &View, tone: Rgba, sheet: Rect, out: &mut Vec<Primitive>) {
        let radii = Radii::all(RADIUS * PX);
        let (cx, cy) = (sheet.x + sheet.w * 0.5, sheet.y + sheet.h * 0.5);
        if v.page.is_some() {
            // Drawn already.
        } else if let Some(f) = &v.face {
            self.face(f, Vec2::new(sheet.x, sheet.y), out);
            return;
        } else if let Some(s) = &v.sheet {
            self.open_text(s, sheet, out);
        } else if let Some(card) = v.card {
            self.card(v, card, sheet, tone, out);
        } else if let Some((id, (w, h))) = &v.picture {
            let shape = *w as f32 / (*h).max(1) as f32;
            // It covers the sheet; what sticks out is cut off. The renderer fits images into the
            // middle of a square with the rectangle's shorter side.
            let long = if shape > sheet.w / sheet.h { sheet.h * shape } else { sheet.w / shape }.max(sheet.w.max(sheet.h));
            out.push(Primitive::Rect { rect: sheet, radii, fill: Fill::Solid(DARK.with_alpha(0.6)), border: None, shadow: None });
            out.push(Primitive::PushClip { rect: sheet, radii });
            out.push(Primitive::Image(Image { id: id.clone(), rect: Rect::new(cx - long * 0.5, cy - long * 0.5, long, long), tint: None }));
            if !v.expanded {
                let h = sheet.h.min(52.0);
                let rect = Rect::new(sheet.x, sheet.bottom() - h, sheet.w, h);
                out.push(Primitive::Rect { rect, radii: Radii::default(), fill: vertical(&[(0.0, DARK.with_alpha(0.0)), (1.0, DARK.with_alpha(0.86))]), border: None, shadow: None });
            }
            out.push(Primitive::PopClip);
            if !v.expanded || v.kind != Kind::Image {
                out.push(plate(sheet, Fill::None, 0.8, tone.with_alpha(0.6)));
            }
            if v.kind == Kind::Video {
                out.push(disc(cx, cy, 15.0, DARK.with_alpha(0.66), None, None));
                out.push(Primitive::Image(Image { id: "icon:play".into(), rect: Rect::new(cx - 9.0, cy - 9.0, 18.0, 18.0), tint: Some(WHITE) }));
            }
        } else {
            out.push(plate(sheet, vertical(&[(0.0, GLASS[0]), (1.0, GLASS[1])]), 0.8, tone.with_alpha(0.45)));
            if v.link {
                let (x, r) = (sheet.x + sheet.h * 0.5, LINK_ICON * PX);
                out.push(disc(x, cy, r, tone.with_alpha(0.2), Some(Border { width: 1.4, color: tone }), None));
                out.push(Primitive::Image(Image { id: "file:link".into(), rect: Rect::new(x - r * 0.62, cy - r * 0.62, r * 1.24, r * 1.24), tint: Some(WHITE) }));
                return;
            }
            out.push(Primitive::Image(Image { id: v.kind.icon().into(), rect: Rect::new(cx - 34.0, cy - 50.0, 68.0, 68.0), tint: Some(if tone == BEHIND { Rgba::new(203, 181, 251, 255) } else { tone }) }));
        }
        if v.expanded && v.sheet.is_none() && v.page.is_none() && v.card != Some(player::Card::Sound) {
            let mut line = Rect::new(sheet.x + 4.0, sheet.bottom() + 5.0, sheet.w * 0.5 - NODE_SIDE_EM * PX - 16.0, 25.0);
            line.w = line.w.max(40.0);
            self.caption(v, line, out);
        }
        if v.node || v.node_lit.iter().chain(&v.contents).any(|glow| matches!(glow, Glow::Pulse(_))) {
            let r = NODE_RADIUS_EM * PX;
            // Each with where its line begins.
            let below = |side: f32| ([cx + side * NODE_SIDE_EM * PX, sheet.bottom()], [0.0, NODE_DROP_EM * PX]);
            let beside = ([sheet.right(), sheet.y + CONTENTS_EM.y * PX], [CONTENTS_EM.x * PX, 0.0]);
            let nodes = [(below(-1.0), COPY, "file:copy", Some(v.node_lit[0])), (below(1.0), MOVE, "file:move", Some(v.node_lit[1])), (beside, MOVE, "file:empty", v.contents)];
            for ((from, way), color, icon, glow) in nodes {
                let Some(glow) = glow else { continue };
                if !v.node && !matches!(glow, Glow::Pulse(_)) {
                    continue;
                }
                let pulse = if let Glow::Pulse(n) = glow { f32::from(n) / 8.0 } else { 1.0 };
                let lit = matches!(glow, Glow::Lit | Glow::Pulse(_));
                let (color, pale) = if glow == Glow::Dim { (color.with_alpha(0.3), PALE.with_alpha(0.3)) } else { (color, PALE) };
                let (x, y) = (from[0] + way[0], from[1] + way[1]);
                let short = 1.0 - r / way[0].max(way[1]);
                out.push(Primitive::Line { from, to: [from[0] + way[0] * short, from[1] + way[1] * short], width: 1.4, color: STEM });
                let (half, at) = (NODE_ICON * PX * 0.5, y + NODE_ICON_DROP * PX);
                // Dark behind the icon, as it may hang in front of a white window. The node's glow goes over it.
                out.push(disc(x, at, half * 1.4, DARK.with_alpha(0.7), None, None));
                let glow = Shadow { offset: [0.0, 0.0], blur: if lit { 8.0 } else { 4.0 }, spread: 1.0, color: color.with_alpha(match glow { Glow::Lit => 0.8, Glow::Pulse(_) => 0.4 + 0.4 * pulse, Glow::Idle => 0.4, Glow::Dim => 0.0 }) };
                out.push(disc(x, y, if lit { r * 1.25 } else { r }, if lit { color.with_alpha(0.4 + 0.6 * pulse) } else { DARK }, Some(Border { width: 2.2, color }), Some(glow)));
                out.push(Primitive::Image(Image { id: icon.into(), rect: Rect::new(x - half, at - half, 2.0 * half, 2.0 * half), tint: Some(if lit { color } else { pale }) }));
            }
        }
    }

    /// What a link is called, in one line or two, and below that where it leads.
    fn link(&mut self, v: &View, sheet: Rect, out: &mut Vec<Primitive>) {
        let x = sheet.x + sheet.h + 2.0;
        let room = sheet.right() - x - 17.0;
        const SIZE: f32 = 14.0;
        // As many words as go into the first line.
        let mut first = String::new();
        for word in v.name.split_whitespace() {
            let more = if first.is_empty() { word.to_owned() } else { format!("{first} {word}") };
            if self.width(&more, SIZE, 600) > room {
                break;
            }
            first = more;
        }
        let rest = v.name.get(first.len()..).unwrap_or_default().trim();
        let lines = if first.is_empty() || rest.is_empty() { vec![&v.name[..]] } else { vec![&first[..], rest] };
        let step = 18.0;
        let low = if v.size.is_empty() { 0.0 } else { 16.0 };
        let mut y = sheet.y + (sheet.h - step * lines.len() as f32 - low) * 0.5;
        for line in lines {
            self.text(line, SIZE, 600, WHITE, x, y, room, out);
            y += step;
        }
        self.text(&v.size, 10.5, 400, LINK_PALE, x, y + 2.0, room, out);
    }

    /// The kind in large letters, then the name above the size.
    fn caption(&mut self, v: &View, at: Rect, out: &mut Vec<Primitive>) {
        let used = self.text(&v.label, 17.5, 600, WHITE, at.x, at.y + 1.0, at.w, out);
        let (x, left) = (at.x + used + 8.0, at.w - used - 8.0);
        if left > 24.0 {
            self.text(&v.name, 9.5, 500, WHITE, x, at.y + if v.size.is_empty() { 6.0 } else { 0.0 }, left, out);
            self.text(&v.size, 8.4, 400, PALE, x, at.y + 12.5, left, out);
        }
    }

    /// One line, cut off with an ellipsis; its width.
    #[allow(clippy::too_many_arguments)]
    fn text(&mut self, text: &str, size: f32, weight: u16, color: Rgba, x: f32, y: f32, room: f32, out: &mut Vec<Primitive>) -> f32 {
        let (runs, width) = self.lay_out(text, size, weight, room, false);
        out.extend(runs.iter().map(|run| Primitive::Text(GlyphRun { origin: [run.origin[0] + x, run.origin[1] + y], color, ..run.clone() })));
        *width
    }

    fn width(&mut self, text: &str, size: f32, weight: u16) -> f32 {
        self.lay_out(text, size, weight, 1e4, false).1
    }

    /// In the middle of the room.
    #[allow(clippy::too_many_arguments)]
    fn centered(&mut self, text: &str, size: f32, weight: u16, color: Rgba, x: f32, y: f32, room: f32, out: &mut Vec<Primitive>) {
        let used = self.lay_out(text, size, weight, room, false).1;
        self.text(text, size, weight, color, x + (room - used) * 0.5, y, room, out);
    }

    fn lay_out(&mut self, text: &str, size: f32, weight: u16, room: f32, tabular: bool) -> &(Vec<GlyphRun>, f32) {
        let key = (text.to_owned(), size.to_bits(), weight, room.to_bits(), tabular);
        if self.texts.len() >= TEXTS && !self.texts.contains_key(&key) {
            self.texts.clear();
        }
        let fonts = &mut self.fonts;
        self.texts.entry(key).or_insert_with(|| {
            // A file name may hold anything, a line break too.
            let clean: Vec<char> = text.chars().map(|c| if c.is_control() { ' ' } else { c }).take(200).collect();
            if clean.is_empty() {
                return (Vec::new(), 0.0);
            }
            let style = TextStyle { family: None, size, weight, color: WHITE, tabular, line_height: 1.3 };
            let mut layout = TextLayout::new(fonts);
            let mut fits = |fonts: &mut Fonts, n: usize| {
                let s: String = if n == clean.len() { clean.iter().collect() } else { clean[..n].iter().collect::<String>().trim_end().to_owned() + "…" };
                layout.layout(fonts, &s, &style, None)[0] <= room
            };
            let (mut low, mut high) = (0, clean.len());
            if !fits(fonts, high) {
                while low + 1 < high {
                    let mid = (low + high) / 2;
                    if fits(fonts, mid) { low = mid } else { high = mid }
                }
                fits(fonts, low);
            }
            (layout.glyph_runs(fonts, 0.0, 0.0, room, 0.0, &style), layout.size[0])
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn view(picture: Option<(u32, u32)>, expanded: bool) -> View {
        View {
            kind: Kind::Image,
            label: "PNG".into(),
            name: "a name that is far too long for the sheet it is on.png".into(),
            size: "8.1 MB".into(),
            picture: picture.map(|p| ("cover:1".into(), p)),
            page: None,
            expanded,
            card: None,
            lit: false,
            node_lit: [Glow::Idle, Glow::Dim],
            contents: None,
            node: true,
            dots: Some(Dots::Idle),
            settings: None,
            mark: Some(Mark::Temporary),
            joins: false,
            drop_glow: None,
            sheet: None,
            expand: None,
            save: false,
            save_lit: false,
            link: false,
            strip: None,
            face: None,
        }
    }

    #[test]
    fn audio_objects_use_the_format_color_on_the_sheet_and_icon() {
        let mut look = Look::new();
        for (ext, hex) in [
            ("MP3", "#FF8250"), ("flac", "#9CF94F"), ("m4a", "#51DCE1"), ("AIFF", "#51DCE1"),
            ("ogg", "#F4F44E"), ("oga", "#F4F44E"), ("wma", "#D54FF7"), ("ape", "#F74F4F"),
            ("tta", "#5E4EF4"), ("opus", "#F74F92"), ("aac", "#4FF7A8"), ("WV", "#E51712"),
            ("wav", "#BAA0F0"),
        ] {
            let about = super::super::preview::at_first(&[format!("track.{ext}").into()], None);
            assert_eq!(about.kind, Kind::Audio, "{ext}");
            let mut object = view(None, false);
            (object.kind, object.label, object.name) = (about.kind, about.label, about.name);
            let [back, middle, _] = look.sheets(&object);
            let color = Rgba::from_hex(hex).unwrap();
            assert!(back.prims.iter().any(|p| matches!(p, Primitive::Rect {
                fill: Fill::Linear { stops, .. }, ..
            } if stops[0].color == color.with_alpha(0.85))), "{ext}");
            assert!(middle.prims.iter().any(|p| matches!(p, Primitive::Image(image)
                if image.id == "file:audio" && image.tint == Some(color))), "{ext}");
        }
    }

    #[test]
    fn sheets_take_the_shape_of_the_picture() {
        assert_eq!(view(None, true).sheet(), PLAIN, "nothing to expand");
        let wide = view(Some((1600, 1000)), false).sheet();
        assert!((wide.x / wide.y - 1.6).abs() < 1e-3 && (wide.x * wide.y - AREA).abs() < 0.1);
        let strip = view(Some((9000, 300)), false).sheet();
        assert!((strip.x / strip.y - SHAPES[1]).abs() < 1e-3);
        let upright = view(Some((1000, 2000)), false).sheet();
        assert!((upright.x / upright.y - SHAPES[0]).abs() < 1e-3);
        // All are wider than tall, and the button on the edge and the node of a folder have room.
        for s in [PLAIN, wide, strip, upright] {
            assert!(s.x > s.y && s.x * s.y < 15.0 * 17.0, "{s}");
            assert!(s.y - CONTENTS_EM.y - NODE_RADIUS_EM > crate::files::object::DOTS_UP_EM + DOTS_RADIUS_EM, "{s}");
        }
        assert_eq!(view(Some((1000, 2000)), true).sheet(), Vec2::new(EXPANDED * 0.5, EXPANDED));
    }

    #[test]
    fn every_look_is_a_valid_panel_with_its_text_inside() {
        let mut look = Look::new();
        let hash = Fonts::embedded().table_info().hash;
        for (p, e) in [(None, false), (Some((800, 500)), false), (Some((800, 500)), true), (Some((300, 900)), true)] {
            let sheets = look.sheets(&view(p, e));
            for list in &sheets {
                crate::panels::module_panels::validate(list, hash).unwrap();
                for prim in &list.prims {
                    if let Primitive::Text(run) = prim {
                        let end = run.origin[0] + run.glyphs.last().map_or(0.0, |g| g.x);
                        assert!(end < list.size[0] && run.origin[1] < list.size[1], "{p:?} {e}: {end} of {:?}", list.size);
                    }
                }
            }
            assert!(sheets.iter().flat_map(|l| &l.prims).any(|p| matches!(p, Primitive::Text(_))));
        }
    }

    #[test]
    fn a_link_shows_all_its_lines_inside() {
        let long = "A page about herbs, teas and gardens that has a very long title and goes on";
        for (name, size) in [("Herbs", "herbs.example"), (long, "herbs.example/kitchen/thyme?from=tea&and=a-very-long-rest-of-the-address"), ("herbs.example", ""), ("oneverylongwordthatdoesnotfitintoalineofthis", "a")] {
            let v = View { name: name.into(), size: size.into(), link: true, node: false, mark: None, kind: Kind::Document, ..view(None, false) };
            assert!(v.sheet().x > 3.0 * v.sheet().y);
            let [back, middle, front] = Look::new().sheets(&v);
            for list in [&back, &middle, &front] {
                crate::panels::module_panels::validate(list, Fonts::embedded().table_info().hash).unwrap();
            }
            assert!(middle.prims.iter().any(|p| matches!(p, Primitive::Image(i) if i.id == "file:link")));
            let runs: Vec<&GlyphRun> = front.prims.iter().filter_map(|p| if let Primitive::Text(run) = p { Some(run) } else { None }).collect();
            assert!((1..=3).contains(&runs.len()), "{name}: {}", runs.len());
            for run in runs {
                let end = run.origin[0] + run.glyphs.last().map_or(0.0, |g| g.x);
                assert!(end < FRONT_MARGIN * PX + LINK.x * PX - 14.0 && (0.0..LINK.y * PX).contains(&run.origin[1]), "{name}: {end}");
            }
        }
    }

    #[test]
    fn an_open_folder_is_three_valid_panels() {
        for n in [0, 1, 4, 13, 400] {
            let v = View { page: Some(folder::sample(n)), kind: Kind::Folder, expanded: true, ..view(None, true) };
            let sheets = Look::new().sheets(&v);
            for list in &sheets {
                crate::panels::module_panels::validate(list, Fonts::embedded().table_info().hash).unwrap();
            }
            assert!(sheets[1].size[0] > sheets[0].size[0] && sheets[2].size[0] > sheets[0].size[0], "room for the nodes and the button");
        }
    }

    #[test]
    fn every_kind_has_an_icon() {
        for k in [Kind::Document, Kind::Image, Kind::Video, Kind::Audio, Kind::Archive, Kind::Code, Kind::Folder] {
            assert!(icon_svg(k.icon()).is_some(), "{k:?}");
        }
        for id in ["blank", "cut", "paste", "select", "mic", "extract", "lock", "alert", "link", "copy", "crop", "crop-tool", "crop-large", "turn-left", "turn-right", "flip", "flop", "move", "open", "folder-small", "folder-new", "folder-full", "empty", "graph", "away", "trash", "more", "rename", "no", "dots", "sliders", "check", "video-large", "hex", "expand", "shrink", "play", "pause", "again"] {
            assert!(icon_svg(&format!("file:{id}")).is_some(), "{id}");
        }
    }
}
