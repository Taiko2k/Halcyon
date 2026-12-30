//! What Halcyon and its launcher say to each other: lines of JSON on a Unix socket in the user's
//! runtime folder. A connection is for one thing, which its first line says ([`First`]).
//!
//! A job that is connected belongs to who asked for it. If the connection ends without a word, as
//! when Halcyon crashes, the job goes on; only [`Next::Stop`] ends it.

use std::ffi::OsString;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

use crate::convert::facts::Facts;
use crate::convert::settings::Settings;
use crate::make::{self, Placed, Way};
use crate::unpack::Step;

/// Both have to have the same. Without that, Halcyon does its work itself.
pub const VERSION: u32 = 1;
/// No line is longer, bytes.
const LONGEST: u64 = 64 << 20;

pub fn folder() -> Option<PathBuf> {
    Some(PathBuf::from(std::env::var_os("XDG_RUNTIME_DIR").filter(|v| !v.is_empty())?).join("halcyon"))
}

pub fn socket() -> Option<PathBuf> {
    Some(folder()?.join("launcher.sock"))
}

/// Not every path is text.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Name {
    Text(String),
    Bytes(Vec<u8>),
}

impl From<&Path> for Name {
    fn from(p: &Path) -> Self {
        p.to_str().map_or_else(|| Name::Bytes(p.as_os_str().as_bytes().to_vec()), |s| Name::Text(s.into()))
    }
}

impl From<Name> for PathBuf {
    fn from(n: Name) -> Self {
        match n {
            Name::Text(s) => s.into(),
            Name::Bytes(b) => OsString::from_vec(b).into(),
        }
    }
}

/// For fields with paths.
pub mod paths {
    use super::*;
    use serde::{Deserializer, Serializer};

    pub mod one {
        use super::*;
        pub fn serialize<S: Serializer>(p: &Path, s: S) -> Result<S::Ok, S::Error> {
            Name::from(p).serialize(s)
        }
        pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<PathBuf, D::Error> {
            Name::deserialize(d).map(PathBuf::from)
        }
    }

    pub mod many {
        use super::*;
        pub fn serialize<S: Serializer>(p: &[PathBuf], s: S) -> Result<S::Ok, S::Error> {
            s.collect_seq(p.iter().map(|p| Name::from(p.as_path())))
        }
        pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<PathBuf>, D::Error> {
            Ok(Vec::<Name>::deserialize(d)?.into_iter().map(PathBuf::from).collect())
        }
    }

    pub mod pairs {
        use super::*;
        pub fn serialize<S: Serializer>(p: &[(PathBuf, PathBuf)], s: S) -> Result<S::Ok, S::Error> {
            s.collect_seq(p.iter().map(|(a, b)| (Name::from(a.as_path()), Name::from(b.as_path()))))
        }
        pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<(PathBuf, PathBuf)>, D::Error> {
            Ok(Vec::<(Name, Name)>::deserialize(d)?.into_iter().map(|(a, b)| (a.into(), b.into())).collect())
        }
    }
}

/// Something to do with files: see the functions of [`make`] with these names.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Files {
    Put {
        #[serde(with = "paths::one")]
        folder: PathBuf,
        #[serde(with = "paths::many")]
        files: Vec<PathBuf>,
        moved: bool,
    },
    Place {
        #[serde(with = "paths::one")]
        folder: PathBuf,
        #[serde(with = "paths::many")]
        files: Vec<PathBuf>,
        moved: bool,
    },
    Give {
        #[serde(with = "paths::one")]
        folder: PathBuf,
        #[serde(with = "paths::many")]
        files: Vec<PathBuf>,
    },
    Back {
        #[serde(with = "paths::pairs")]
        moved: Vec<(PathBuf, PathBuf)>,
    },
}

impl Files {
    pub fn run(&self, way: &mut Way) -> Placed {
        match self {
            Files::Put { folder, files, moved } => make::put(folder, files, *moved, way),
            Files::Place { folder, files, moved } => make::place(folder, files, *moved, way),
            Files::Give { folder, files } => make::give(folder, files, way),
            Files::Back { moved } => make::back(moved, way),
        }
    }

    /// The same for what is not done yet; none if that is nothing.
    pub fn rest(&self, done: &[(PathBuf, PathBuf)]) -> Option<Self> {
        let left = |files: &[PathBuf]| -> Vec<PathBuf> { files.iter().filter(|f| !done.iter().any(|d| d.0 == **f)).cloned().collect() };
        let rest = match self {
            Files::Put { folder, files, moved } => Files::Put { folder: folder.clone(), files: left(files), moved: *moved },
            Files::Place { folder, files, moved } => Files::Place { folder: folder.clone(), files: left(files), moved: *moved },
            Files::Give { folder, files } => Files::Give { folder: folder.clone(), files: left(files) },
            Files::Back { moved } => Files::Back { moved: moved.iter().filter(|(_, now)| !done.iter().any(|d| d.0 == *now)).cloned().collect() },
        };
        (rest.count() > 0).then_some(rest)
    }

    pub fn count(&self) -> usize {
        match self {
            Files::Put { files, .. } | Files::Place { files, .. } | Files::Give { files, .. } => files.len(),
            Files::Back { moved } => moved.len(),
        }
    }

    /// "photo.jpg" or "12 files".
    pub fn label(&self) -> String {
        let first = match self {
            Files::Put { files, .. } | Files::Place { files, .. } | Files::Give { files, .. } => files.first(),
            Files::Back { moved } => moved.first().map(|m| &m.1),
        };
        match (self.count(), first) {
            (1, Some(f)) => make::shown(f),
            (n, _) => format!("{n} files"),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Job {
    Files(Files),
    /// `facts`: if they are known already.
    Convert {
        #[serde(with = "paths::one")]
        path: PathBuf,
        settings: Settings,
        facts: Option<Facts>,
    },
    /// Into a folder among the temporary files: see [`crate::unpack`].
    Unpack {
        #[serde(with = "paths::one")]
        path: PathBuf,
    },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum First {
    Job { version: u32, job: Job },
    /// Halcyon runs. More lines follow, each a [`Now`]; the launcher says [`Wish`].
    Halcyon { version: u32 },
    /// Show the window. `token`: with which the desktop lets it come to the front.
    Show { token: Option<String> },
}

/// How things stand in VR.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Now {
    /// The VR runtime.
    pub runtime: String,
    /// How many of the desktop's windows are in VR.
    pub windows: usize,
    /// The user wants all of VR to end (only said if it is [`Wish::Ours`]).
    #[serde(default)]
    pub exit: bool,
    /// Whether the desktop's audio is used rather than a profile for VR. None: this Halcyon
    /// can't be asked to change it, and doesn't know [`Wish::Audio`].
    #[serde(default)]
    pub desktop_audio: Option<bool>,
    /// The user wants Halcyon to end and start again, VR staying as it is. None: this Halcyon
    /// doesn't know [`Wish::Restarts`].
    #[serde(default)]
    pub restart: Option<bool>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Wish {
    /// All windows go back to the desktop.
    Recall,
    /// Whether the launcher has started VR, and so can end it.
    Ours(bool),
    /// The desktop's audio, or the profile for VR.
    Audio { desktop: bool },
    /// The launcher can restart Halcyon.
    Restarts,
}

/// Who asked for a job says.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Next {
    Stop,
    /// It has the result.
    Got,
}

/// Of a job. The last one is `Placed`, `Made`, `Failed` or `Stopped`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Say {
    /// It is in the list.
    Taken,
    /// It is being done; how much of it, if that is known.
    Going { part: Option<f32>, finishing: bool },
    /// The same of an archive.
    Unpacking(Step),
    Placed {
        #[serde(with = "paths::pairs")]
        done: Vec<(PathBuf, PathBuf)>,
        problem: Option<String>,
    },
    Made {
        #[serde(with = "paths::one")]
        file: PathBuf,
    },
    Failed(String),
    Stopped,
}

/// One end of a connection.
pub struct Line {
    read: BufReader<UnixStream>,
    write: UnixStream,
    part: Vec<u8>,
}

pub enum Heard<T> {
    Said(T),
    /// Nothing for now.
    Quiet,
    Ended,
}

impl Line {
    pub fn new(stream: UnixStream) -> io::Result<Self> {
        // One that doesn't read must not hold up the other.
        stream.set_write_timeout(Some(Duration::from_secs(5)))?;
        Ok(Self { write: stream.try_clone()?, read: BufReader::new(stream), part: Vec::new() })
    }

    pub fn other(&self) -> io::Result<UnixStream> {
        self.write.try_clone()
    }

    pub fn say<T: Serialize>(&mut self, what: &T) -> io::Result<()> {
        say(&mut self.write, what)
    }

    /// Waits this long, or for as long as it takes.
    pub fn hear<T: DeserializeOwned>(&mut self, wait: Option<Duration>) -> Heard<T> {
        if self.read.get_ref().set_read_timeout(wait).is_err() {
            return Heard::Ended;
        }
        // What has come of a line stays until the rest is there.
        let room = LONGEST.saturating_sub(self.part.len() as u64);
        match (&mut self.read).take(room).read_until(b'\n', &mut self.part) {
            Ok(_) if self.part.last() == Some(&b'\n') => {
                let line = std::mem::take(&mut self.part);
                serde_json::from_slice(&line).map_or(Heard::Ended, Heard::Said)
            }
            Ok(_) => Heard::Ended,
            Err(e) if matches!(e.kind(), io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut | io::ErrorKind::Interrupted) => Heard::Quiet,
            Err(_) => Heard::Ended,
        }
    }
}

pub fn say<T: Serialize>(to: &mut UnixStream, what: &T) -> io::Result<()> {
    let mut line = serde_json::to_vec(what)?;
    line.push(b'\n');
    to.write_all(&line)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lines_come_whole_and_paths_as_they_are() {
        let (a, b) = UnixStream::pair().unwrap();
        let (mut a, mut b) = (a, Line::new(b).unwrap());
        let odd = PathBuf::from(OsString::from_vec(b"/x/\xff\n".to_vec()));
        let first = First::Job { version: VERSION, job: Job::Files(Files::Back { moved: vec![("/a b".into(), odd)] }) };
        let line = [serde_json::to_vec(&first).unwrap(), b"\n".to_vec()].concat();
        let short = Some(Duration::from_millis(10));
        a.write_all(&line[..9]).unwrap();
        assert!(matches!(b.hear::<First>(short), Heard::Quiet));
        a.write_all(&line[9..]).unwrap();
        assert!(matches!(b.hear::<First>(short), Heard::Said(f) if f == first));
        say(&mut a, &Next::Got).unwrap();
        drop(a);
        assert!(matches!(b.hear::<Next>(short), Heard::Said(Next::Got)));
        assert!(matches!(b.hear::<Next>(short), Heard::Ended));
    }

    #[test]
    fn a_second_try_is_for_what_is_left() {
        let all: Vec<PathBuf> = ["/a", "/b"].map(PathBuf::from).to_vec();
        let job = Files::Put { folder: "/to".into(), files: all, moved: false };
        assert_eq!(job.label(), "2 files");
        let rest = job.rest(&[("/a".into(), "/to/a".into())]).unwrap();
        assert_eq!((rest.count(), rest.label()), (1, "b".into()));
        assert_eq!(rest.rest(&[("/b".into(), "/to/b".into())]), None);
    }
}
