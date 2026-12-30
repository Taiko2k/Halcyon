//! A fingerprint of all that is in a scaffold's folder. What the user allows is just this content: with any
//! change to it they are asked again.

use std::fs;
use std::io::{self, Read};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;

use sha2::{Digest, Sha256};

/// A scaffold is a few small files. What it downloads or makes belongs into its data folder.
const MOST_FILES: usize = 2000;
const MOST_BYTES: u64 = 64 << 20;

/// Fails if the folder is too large for this, or holds what can't be pinned down: a link that leads out of it, or
/// something that is no file.
pub(crate) fn fingerprint(folder: &Path) -> Result<String, String> {
    let folder = folder.canonicalize().map_err(|e| format!("the folder can't be read: {e}"))?;
    let mut all = Print { hash: Sha256::new(), files: 0, bytes: 0 };
    all.folder(&folder, &folder)?;
    Ok(all.hash.finalize().iter().map(|b| format!("{b:02x}")).collect())
}

struct Print {
    hash: Sha256,
    files: usize,
    bytes: u64,
}

impl Print {
    /// With its length, so that no two different lists of parts are the same.
    fn part(&mut self, bytes: &[u8]) {
        self.hash.update((bytes.len() as u64).to_le_bytes());
        self.hash.update(bytes);
    }

    fn folder(&mut self, root: &Path, folder: &Path) -> Result<(), String> {
        let no = |e: io::Error| format!("{} can't be read: {e}", folder.strip_prefix(root).unwrap_or(folder).display());
        let mut entries = fs::read_dir(folder).map_err(no)?.collect::<Result<Vec<_>, _>>().map_err(no)?;
        entries.sort_by_key(|e| e.file_name());
        for e in entries {
            let path = e.path();
            let name = path.strip_prefix(root).unwrap_or(&path).to_owned();
            let no = |e: io::Error| format!("{} can't be read: {e}", name.display());
            self.files += 1;
            if self.files > MOST_FILES {
                return Err(format!("its folder holds more than {MOST_FILES} files"));
            }
            self.part(name.as_os_str().as_bytes());
            let kind = e.file_type().map_err(no)?;
            if kind.is_dir() {
                self.part(b"folder");
                self.folder(root, &path)?;
            } else if kind.is_symlink() {
                if !path.canonicalize().map_err(no)?.starts_with(root) {
                    return Err(format!("{} is a link that leads out of its folder", name.display()));
                }
                self.part(b"link");
                self.part(fs::read_link(&path).map_err(no)?.as_os_str().as_bytes());
            } else if kind.is_file() {
                let file = fs::File::open(&path).map_err(no)?;
                let runs = file.metadata().map_err(no)?.permissions().mode() & 0o111 != 0;
                let left = MOST_BYTES - self.bytes;
                let mut data = Vec::new();
                file.take(left + 1).read_to_end(&mut data).map_err(no)?;
                if data.len() as u64 > left {
                    return Err(format!("its folder holds more than {} MB", MOST_BYTES >> 20));
                }
                self.bytes += data.len() as u64;
                self.part(if runs { b"program" } else { b"file" });
                self.part(&data);
            } else {
                return Err(format!("{} is not an ordinary file", name.display()));
            }
        }
        // Where the folder ends.
        self.part(b"");
        Ok(())
    }
}
