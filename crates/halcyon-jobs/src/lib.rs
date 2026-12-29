//! Work on files that must not end when VR does: video conversions, unpacking archives, and copying
//! and moving files. Halcyon and its launcher share this crate. The launcher does the work ([`wire`]
//! is how it is asked), and without a launcher Halcyon does it itself, with the same code.

pub mod choice;
pub mod convert;
pub mod link;
pub mod make;
pub mod temp;
pub mod unpack;
pub mod wire;

/// Where the extension begins, dot included: at the end, if there is none.
pub fn extension(name: &str, folder: bool) -> usize {
    let end = name.len();
    let Some(dot) = name.rfind('.').filter(|d| *d > 0 && *d + 1 < end && !folder) else { return end };
    // "backup.tar.gz"
    name[..dot].strip_suffix(".tar").filter(|s| !s.is_empty()).map_or(dot, str::len)
}
