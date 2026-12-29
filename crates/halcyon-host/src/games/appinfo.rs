//! Which icon file Steam made for a game's shortcuts (`common/clienticon`), from its cache of the
//! apps' data (`appcache/appinfo/appinfo_<xx>.vdf`). Read-only, and nothing is taken on trust:
//! the format is Steam's own and may change, and then there is just no such icon.
//!
//! A file, all little-endian: nine u32 (magic, version, number of the file, how many files, apps,
//! bytes of the index, strings, bytes of the strings, bytes of the data) and 8 bytes; the index,
//! 80 bytes an app: its id, where its data starts and how long it is; the strings, each ended by
//! NUL; the data. An app's data is 20 bytes and then a section: entries of a type, the number of
//! the string that names it and the value, up to a type of 8.

use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

const MAGIC: u32 = 0x0756_442a;
const HEADER: usize = 44;
const ENTRY: usize = 80;
/// Before an app's section.
const LEAD: usize = 20;
/// More than any file has of anything.
const LIMIT: u32 = 64 << 20;

fn u32_at(b: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(b.get(at..at.checked_add(4)?)?.try_into().ok()?))
}

fn read_at(f: &mut File, at: u64, len: usize) -> Option<Vec<u8>> {
    f.seek(SeekFrom::Start(at)).ok()?;
    let mut b = vec![0; len];
    f.read_exact(&mut b).ok()?;
    Some(b)
}

/// The value of `path` (names of sections, then of a text) in the section that starts at `at`.
fn text(b: &[u8], at: &mut usize, names: &[&[u8]], path: &[&str], depth: u32) -> Option<Option<String>> {
    let mut found = None;
    loop {
        let kind = *b.get(*at)?;
        *at += 1;
        if kind == 8 {
            return Some(found);
        }
        let name = *names.get(u32_at(b, *at)? as usize)?;
        *at += 4;
        let (here, rest) = match path.split_first() {
            Some((first, rest)) if name.eq_ignore_ascii_case(first.as_bytes()) => (true, rest),
            _ => (false, &[][..]),
        };
        match kind {
            0 if depth < 32 => {
                let inner = text(b, at, names, if here { rest } else { &[] }, depth + 1)?;
                found = found.or(inner);
            }
            1 => {
                let end = *at + b.get(*at..)?.iter().position(|c| *c == 0)?;
                if here && rest.is_empty() {
                    found = Some(String::from_utf8_lossy(&b[*at..end]).into_owned());
                }
                *at = end + 1;
            }
            // Numbers, a colour, a pointer.
            2 | 3 | 4 | 6 => *at += 4,
            7 | 10 => *at += 8,
            _ => return None,
        }
    }
}

/// The app's `clienticon` if this file has the app.
fn in_file(f: &mut File, app_id: u32) -> Option<String> {
    let head = read_at(f, 0, HEADER)?;
    let field = |i: usize| u32_at(&head, i * 4).filter(|n| *n < LIMIT || i == 0);
    let (apps, index_len, strings_len, data_len) = (field(4)? as usize, field(5)? as usize, field(7)? as usize, field(8)? as usize);
    if field(0)? != MAGIC || index_len != apps * ENTRY {
        return None;
    }
    let index = read_at(f, HEADER as u64, index_len)?;
    let entry = index.chunks_exact(ENTRY).find(|e| u32_at(e, 0) == Some(app_id))?;
    let (start, len) = (u32_at(entry, 4)? as usize, u32_at(entry, 8)? as usize);
    if start.checked_add(len)? > data_len {
        return None;
    }
    let strings = read_at(f, (HEADER + index_len) as u64, strings_len)?;
    let names: Vec<&[u8]> = strings.split(|c| *c == 0).collect();
    let data = read_at(f, (HEADER + index_len + strings_len + start) as u64, len)?;
    text(&data, &mut { LEAD }, &names, &["appinfo", "common", "clienticon"], 0)?
}

/// The name of the app's icon file in `steam/games`, without `.ico`: 40 hex digits.
pub fn client_icon(root: &Path, app_id: u32) -> Option<String> {
    std::fs::read_dir(root.join("appcache/appinfo"))
        .ok()?
        .flatten()
        .filter(|e| e.file_name().to_str().is_some_and(|n| n.starts_with("appinfo_") && n.ends_with(".vdf")))
        .find_map(|e| in_file(&mut File::open(e.path()).ok()?, app_id))
        .filter(|h| h.len() == 40 && h.bytes().all(|b| b.is_ascii_hexdigit()))
}

#[cfg(test)]
pub mod tests {
    use super::*;

    /// A file with these apps and their icons.
    pub fn file(apps: &[(u32, &str)]) -> Vec<u8> {
        let strings = b"appinfo\0appid\0common\0name\0clienticon\0extended\0";
        let (mut index, mut data) = (Vec::new(), Vec::new());
        for (id, icon) in apps {
            let mut d = vec![7u8; LEAD];
            let mut put = |kind: u8, name: u32, value: &[u8]| {
                d.push(kind);
                d.extend(name.to_le_bytes());
                d.extend(value);
            };
            put(0, 0, &[]);
            put(2, 1, &id.to_le_bytes());
            // Another section has one too.
            put(0, 5, &[]);
            put(1, 4, b"wrong\0\x08");
            put(0, 2, &[]);
            put(1, 3, b"Example\0");
            put(7, 3, &[0; 8]);
            put(1, 4, &[icon.as_bytes(), b"\0\x08\x08\x08"].concat());
            index.extend([*id, data.len() as u32, d.len() as u32].iter().flat_map(|n| n.to_le_bytes()));
            index.extend([0; ENTRY - 12]);
            data.extend(d);
        }
        let head = [MAGIC, 1, 0, 256, apps.len() as u32, index.len() as u32, 6, strings.len() as u32, data.len() as u32, 0, 0];
        [head.iter().flat_map(|n| n.to_le_bytes()).collect(), index, strings.to_vec(), data].concat()
    }

    #[test]
    fn icons_by_app_and_broken_files() {
        let root = std::env::temp_dir().join(format!("halcyon-appinfo-{}", std::process::id()));
        let dir = root.join("appcache/appinfo");
        std::fs::create_dir_all(&dir).unwrap();
        let hash = "0123456789abcdef0123456789abcdef01234567";
        let whole = file(&[(10, "../../etc/passwd"), (11, hash)]);
        std::fs::write(dir.join("appinfo_00.vdf"), file(&[(9, hash)])).unwrap();
        std::fs::write(dir.join("appinfo_01.vdf"), &whole).unwrap();
        assert_eq!(client_icon(&root, 11).as_deref(), Some(hash));
        assert_eq!(client_icon(&root, 10), None, "not a hash");
        assert_eq!(client_icon(&root, 12), None);
        // Cut off or changed anywhere: no icon or this one, never a panic.
        for n in 0..whole.len() {
            std::fs::write(dir.join("appinfo_01.vdf"), &whole[..n]).unwrap();
            assert_eq!(client_icon(&root, 11), None);
            let mut odd = whole.clone();
            odd[n] ^= 0xff;
            std::fs::write(dir.join("appinfo_01.vdf"), odd).unwrap();
            client_icon(&root, 11);
        }
        std::fs::remove_dir_all(&root).unwrap();
    }
}
