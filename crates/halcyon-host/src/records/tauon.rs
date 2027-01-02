//! Tauon Music Box, over its remote control interface on this computer (the API that its wiki
//! describes). One thread asks how it is and does what it is told, two more fetch covers. What is
//! played never gets into the log.

use std::collections::{HashMap, HashSet, VecDeque};
use std::path::PathBuf;
use std::sync::{Arc, Condvar, Mutex, mpsc};
use std::time::{Duration, Instant};

use serde::Deserialize;

use super::cover::Cover;
use halcyon_ui::render::Picture;

pub const ADDRESS: &str = "http://127.0.0.1:7814/api1";
/// How often it is asked how it is; and looked for, while it doesn't answer.
const ASK: Duration = Duration::from_millis(700);
const LOOK: Duration = Duration::from_secs(2);
const TIMEOUT: Duration = Duration::from_secs(5);
/// A list of a very large library takes a while.
const LIST_TIMEOUT: Duration = Duration::from_secs(60);
const MOST_BYTES: u64 = 256 << 20;
const COVER_BYTES: u64 = 12 << 20;
const COVER_THREADS: usize = 2;
/// An album with more tracks ends there.
const MOST_SONGS: usize = 300;

/// Artist, title and the name of its folder, in small letters.
pub type Which = (String, String, String);

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Album {
    pub title: String,
    pub artist: String,
    /// The name of the one its first track is in, if it is a file.
    pub folder: String,
    pub playlist: String,
    /// Of its first track in the playlist, and that track.
    pub position: i64,
    pub track: i64,
}

impl Album {
    /// The same album in another playlist is the same.
    pub fn key(&self) -> Which {
        (self.artist.to_lowercase(), self.title.to_lowercase(), self.folder.to_lowercase())
    }

    pub fn is(&self, artist: &str, title: &str) -> bool {
        self.artist.to_lowercase() == artist.to_lowercase() && self.title.to_lowercase() == title.to_lowercase()
    }
}

/// A track of an album.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Song {
    pub title: String,
    pub artist: String,
    /// As its file has it: it may be empty.
    pub number: String,
    /// s; 0 if it isn't known.
    pub length: f32,
    pub track: i64,
    /// In the playlist of its album.
    pub position: i64,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Now {
    pub playing: bool,
    pub paused: bool,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub album_artist: String,
    pub track: i64,
    /// s.
    pub at: f32,
    pub length: f32,
    pub volume: u8,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub enum Link {
    /// Not known yet.
    #[default]
    Looking,
    Missing,
    /// Installed, but nothing answers: it isn't running, or its remote control is off.
    /// With its desktop entry, by which it can be opened, if it has one.
    Silent(Option<String>),
    Here(Now),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Key {
    Play,
    Pause,
    Next,
    Back,
}

#[derive(Debug)]
enum Do {
    Key(Key),
    /// ms.
    Seek(u32),
    Start(Album),
    /// One track of it.
    StartSong(Album, i64),
    Songs { record: u32, album: Album },
    /// Out of this playlist, or all.
    Draw(usize, Option<String>, HashSet<Which>),
    Find { number: u64, words: String },
}

#[derive(Clone)]
pub enum Told {
    /// This track didn't start.
    Refused(i64),
    Link(Link),
    /// Id and name of each.
    Playlists(Vec<(String, String)>),
    /// As many as there are, up to what was asked for; none if there are none.
    Drawn(Vec<Album>),
    Found { number: u64, album: Option<Album> },
    /// The tracks of a record's album, in their order. None: they can't be had.
    Songs { record: u32, songs: Option<Vec<Song>> },
    /// None: it has no cover.
    Cover { record: u32, side: u32, cover: Option<Cover> },
    /// Of what plays.
    Picture { track: i64, picture: Option<Arc<Picture>> },
    /// For the user.
    Problem(String),
}

struct Wanted {
    /// None: for the gizmo.
    record: Option<u32>,
    track: i64,
    side: u32,
}

#[derive(Default)]
struct Covers {
    wanted: Mutex<(VecDeque<Wanted>, bool)>,
    more: Condvar,
}

pub struct Tauon {
    orders: mpsc::Sender<Do>,
    told: mpsc::Receiver<Told>,
    covers: Arc<Covers>,
}

impl Tauon {
    pub fn new(address: &str) -> std::io::Result<Self> {
        Self::with(address, installed)
    }

    fn with(address: &str, installed: fn() -> Option<Option<String>>) -> std::io::Result<Self> {
        let (orders, rx) = mpsc::channel();
        let (tx, told) = mpsc::channel();
        let covers = Arc::new(Covers::default());
        for _ in 0..COVER_THREADS {
            let (covers, tx, web) = (covers.clone(), tx.clone(), Web::new(address));
            std::thread::Builder::new().name("record covers".into()).spawn(move || fetch_covers(&covers, &web, &tx))?;
        }
        let mut w = Worker { web: Web::new(address), tx, installed, link: Link::Looking, library: None, bags: HashMap::new(), lists: None, dice: Dice::new() };
        std::thread::Builder::new().name("tauon".into()).spawn(move || w.run(&rx))?;
        Ok(Self { orders, told, covers })
    }

    fn order(&self, what: Do) {
        let _ = self.orders.send(what);
    }

    pub fn key(&self, key: Key) {
        self.order(Do::Key(key));
    }

    pub fn seek(&self, ms: u32) {
        self.order(Do::Seek(ms));
    }

    pub fn start(&self, album: Album) {
        self.order(Do::Start(album));
    }

    /// This track of the album.
    pub fn start_song(&self, album: Album, track: i64) {
        self.order(Do::StartSong(album, track));
    }

    /// What is on this record.
    pub fn songs(&self, record: u32, album: Album) {
        self.order(Do::Songs { record, album });
    }

    /// So many random albums, of this playlist or of all, but none of these, which are there already.
    /// Those that were never drawn come first.
    pub fn draw(&self, count: usize, playlist: Option<String>, there: HashSet<Which>) {
        self.order(Do::Draw(count, playlist, there));
    }

    /// The album that these words describe best.
    pub fn find(&self, number: u64, words: String) {
        self.order(Do::Find { number, words });
    }

    /// `soon`: before the others.
    pub fn cover(&self, record: u32, track: i64, side: u32, soon: bool) {
        self.want(Wanted { record: Some(record), track, side }, soon);
    }

    /// The cover of what plays, for a panel.
    pub fn picture(&self, track: i64) {
        self.want(Wanted { record: None, track, side: 256 }, true);
    }

    fn want(&self, new: Wanted, soon: bool) {
        let mut w = self.covers.wanted.lock().unwrap();
        if soon { w.0.push_front(new) } else { w.0.push_back(new) }
        self.covers.more.notify_one();
    }

    /// Of a record that is gone.
    pub fn forget_cover(&self, record: u32) {
        self.covers.wanted.lock().unwrap().0.retain(|w| w.record != Some(record));
    }

    pub fn poll(&self) -> Option<Told> {
        self.told.try_recv().ok()
    }
}

impl Drop for Tauon {
    fn drop(&mut self) {
        // The other thread ends with its channel.
        self.covers.wanted.lock().unwrap().1 = true;
        self.covers.more.notify_all();
    }
}

/// None: it isn't. Else its desktop entry, if there is one.
fn installed() -> Option<Option<String>> {
    let var = |name: &str| std::env::var_os(name).filter(|v| !v.is_empty());
    let home = var("HOME").map(PathBuf::from).unwrap_or_default();
    let program = var("PATH").is_some_and(|p| std::env::split_paths(&p).any(|d| ["tauon", "tauonmb"].iter().any(|n| d.join(n).is_file())));
    let data = var("XDG_DATA_HOME").map_or_else(|| home.join(".local/share"), PathBuf::from);
    let all = var("XDG_DATA_DIRS").unwrap_or_else(|| "/usr/local/share:/usr/share".into());
    let flatpak = [data.join("flatpak/exports/share"), "/var/lib/flatpak/exports/share".into()];
    let folders: Vec<PathBuf> = std::env::split_paths(&all).chain([data]).chain(flatpak).collect();
    let entry = ["tauonmb.desktop", "com.github.taiko2k.tauonmb.desktop"].into_iter().find(|n| folders.iter().any(|d| d.join("applications").join(n).exists()));
    (program || entry.is_some()).then(|| entry.map(Into::into))
}

// ---------------------------------------------------------------- over the wire

struct Web {
    agent: ureq::Agent,
    address: String,
}

#[derive(Debug, PartialEq)]
enum Fault {
    /// Nothing answers.
    Silent,
    /// Something else than expected.
    Odd,
}

/// Fields may be missing or null: the interface may change.
fn lenient<'de, D: serde::Deserializer<'de>, T: serde::de::DeserializeOwned + Default>(d: D) -> Result<T, D::Error> {
    let v = serde_json::Value::deserialize(d)?;
    Ok(serde_json::from_value(v).unwrap_or_default())
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
struct Track {
    #[serde(deserialize_with = "lenient")]
    title: String,
    #[serde(deserialize_with = "lenient")]
    artist: String,
    #[serde(deserialize_with = "lenient")]
    album: String,
    #[serde(deserialize_with = "lenient")]
    album_artist: String,
    #[serde(deserialize_with = "lenient")]
    duration: f64,
    #[serde(deserialize_with = "lenient")]
    id: i64,
    #[serde(deserialize_with = "lenient")]
    position: i64,
    /// The same for all tracks of an album that follow each other.
    #[serde(deserialize_with = "lenient")]
    album_id: i64,
    #[serde(deserialize_with = "lenient")]
    track_number: String,
    #[serde(deserialize_with = "lenient")]
    path: String,
}

impl Track {
    fn song(self) -> Song {
        Song { title: self.title, artist: self.artist, number: self.track_number, length: (self.duration / 1000.0).max(0.0) as f32, track: self.id, position: self.position }
    }

    fn album(&self, playlist: &str) -> Album {
        let artist = if self.album_artist.is_empty() { &self.artist } else { &self.album_artist };
        let folder = self.path.rsplit(['/', '\\']).nth(1).unwrap_or_default();
        Album { title: self.album.clone(), artist: artist.clone(), folder: folder.into(), playlist: playlist.into(), position: self.position, track: self.id }
    }
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct Status {
    #[serde(deserialize_with = "lenient")]
    status: String,
    #[serde(deserialize_with = "lenient")]
    inc: i64,
    #[serde(deserialize_with = "lenient")]
    id: i64,
    #[serde(deserialize_with = "lenient")]
    title: String,
    #[serde(deserialize_with = "lenient")]
    artist: String,
    #[serde(deserialize_with = "lenient")]
    album: String,
    #[serde(deserialize_with = "lenient")]
    progress: f64,
    #[serde(deserialize_with = "lenient")]
    volume: f64,
    #[serde(deserialize_with = "lenient")]
    track: Track,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Playlist {
    #[serde(deserialize_with = "lenient")]
    name: String,
    #[serde(deserialize_with = "lenient")]
    id: String,
}

#[derive(Deserialize)]
struct Playlists {
    playlists: Vec<Playlist>,
}

#[derive(Deserialize)]
struct Albums {
    albums: Vec<Track>,
}

impl Web {
    fn new(address: &str) -> Self {
        // Only this computer, whatever the environment says.
        let agent = ureq::Agent::config_builder().proxy(None).max_redirects(0).timeout_connect(Some(Duration::from_secs(1))).timeout_global(Some(TIMEOUT)).build().into();
        Self { agent, address: address.into() }
    }

    fn get(&self, path: &str, limit: u64, timeout: Duration) -> Result<Vec<u8>, Fault> {
        let r = self.agent.get(format!("{}/{path}", self.address)).config().timeout_global(Some(timeout)).build().call();
        let mut r = r.map_err(|e| if matches!(e, ureq::Error::StatusCode(_)) { Fault::Odd } else { Fault::Silent })?;
        r.body_mut().with_config().limit(limit).read_to_vec().map_err(|_| Fault::Odd)
    }

    fn read<T: serde::de::DeserializeOwned>(&self, path: &str, timeout: Duration) -> Result<T, Fault> {
        serde_json::from_slice(&self.get(path, MOST_BYTES, timeout)?).map_err(|_| Fault::Odd)
    }

    fn tell(&self, path: &str) -> Result<(), Fault> {
        self.get(path, 1 << 20, TIMEOUT).map(drop)
    }
}

/// An id becomes part of an address.
fn plain(id: &str) -> bool {
    !id.is_empty() && id.len() < 64 && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

// ---------------------------------------------------------------- the worker

struct Dice(u64);

impl Dice {
    fn new() -> Self {
        use std::hash::{BuildHasher, Hasher};
        Self(std::collections::hash_map::RandomState::new().build_hasher().finish() | 1)
    }

    fn below(&mut self, n: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        ((self.0 >> 16) % n.max(1) as u64) as usize
    }
}

struct Worker {
    web: Web,
    tx: mpsc::Sender<Told>,
    installed: fn() -> Option<Option<String>>,
    link: Link,
    /// The albums of all playlists, and what `inc` was when they were read.
    library: Option<(i64, Vec<Album>)>,
    /// Those that were not drawn yet, by their place in the library: of a playlist, or of all.
    bags: HashMap<Option<String>, Vec<usize>>,
    /// The playlists that were told, and `inc` then.
    lists: Option<(i64, Vec<(String, String)>)>,
    dice: Dice,
}

impl Worker {
    fn run(&mut self, orders: &mpsc::Receiver<Do>) {
        let mut inc = 0;
        let mut next = Instant::now();
        loop {
            match orders.recv_timeout(next.saturating_duration_since(Instant::now())) {
                Ok(o) => {
                    self.carry_out(o, inc);
                    // What it changed shows at once.
                    next = next.min(Instant::now() + Duration::from_millis(60));
                    continue;
                }
                Err(mpsc::RecvTimeoutError::Disconnected) => return,
                Err(mpsc::RecvTimeoutError::Timeout) => {}
            }
            let link = match self.web.read::<Status>("status", TIMEOUT) {
                Ok(s) => {
                    inc = s.inc;
                    Link::Here(now(s))
                }
                Err(_) => (self.installed)().map_or(Link::Missing, Link::Silent),
            };
            let here = matches!(link, Link::Here(_));
            if std::mem::discriminant(&link) != std::mem::discriminant(&self.link) {
                log::info!("[records] Tauon {}", match link { Link::Here(_) => "answers", Link::Silent(_) => "doesn't answer", _ => "isn't installed" });
            }
            if !here {
                (self.library, self.lists) = (None, None);
            } else if self.lists.as_ref().is_none_or(|l| l.0 != inc) {
                self.tell_playlists(inc);
            }
            if link != self.link {
                self.link = link.clone();
                if self.tx.send(Told::Link(link)).is_err() {
                    return;
                }
            }
            next = Instant::now() + if here { ASK } else { LOOK };
        }
    }

    fn tell(&self, what: Told) {
        let _ = self.tx.send(what);
    }

    fn carry_out(&mut self, what: Do, inc: i64) {
        let done = match what {
            Do::Key(k) => self.web.tell(match k {
                Key::Play => "play",
                Key::Pause => "pause",
                Key::Next => "next",
                Key::Back => "back",
            }),
            Do::Seek(ms) => self.web.tell(&format!("seek/{ms}")),
            Do::Start(a) => self.start(a),
            Do::StartSong(a, track) => {
                if self.start_song(a, track).is_err() {
                    self.tell(Told::Refused(track));
                }
                return;
            }
            Do::Songs { record, album } => {
                let songs = self.locate(album).and_then(|a| self.songs(&a)).ok();
                return self.tell(Told::Songs { record, songs });
            }
            Do::Draw(count, playlist, there) => {
                let drawn = self.draw(count, playlist, &there, inc);
                let none_left = !there.is_empty() && drawn.as_ref().is_ok_and(Vec::is_empty);
                let ok = drawn.as_ref().map(|_| ()).map_err(|_| Fault::Odd);
                self.tell(Told::Drawn(drawn.unwrap_or_default()));
                if none_left {
                    self.tell(Told::Problem("No more albums to come".into()));
                }
                ok
            }
            Do::Find { number, words } => {
                let album = self.albums(inc).ok().and_then(|all| best(all, &words)).cloned();
                return self.tell(Told::Found { number, album });
            }
        };
        if done.is_err() {
            self.tell(Told::Problem("Tauon didn't do that".into()));
        }
    }

    fn tell_playlists(&mut self, inc: i64) {
        // Next time, if it fails.
        let Ok(p) = self.web.read::<Playlists>("playlists", TIMEOUT) else { return };
        let new: Vec<_> = p.playlists.into_iter().filter(|p| plain(&p.id)).map(|p| (p.id, p.name)).collect();
        if self.lists.as_ref().is_none_or(|l| l.1 != new) {
            self.tell(Told::Playlists(new.clone()));
        }
        self.lists = Some((inc, new));
    }

    /// An album is there once for each playlist that has it.
    fn albums(&mut self, inc: i64) -> Result<&[Album], Fault> {
        if self.library.as_ref().is_none_or(|l| l.0 != inc) {
            let mut all: Vec<Album> = Vec::new();
            for p in self.web.read::<Playlists>("playlists", LIST_TIMEOUT)?.playlists.iter().filter(|p| plain(&p.id)) {
                // One may have been closed meanwhile.
                let Ok(list) = self.web.read::<Albums>(&format!("albums/{}", p.id), LIST_TIMEOUT) else { continue };
                let mut known = HashSet::new();
                all.extend(list.albums.iter().map(|t| t.album(&p.id)).filter(|a| !a.title.trim().is_empty() && known.insert(a.key())));
            }
            log::info!("[records] {} albums in all playlists", all.len());
            self.bags.clear();
            self.library = Some((inc, all));
        }
        Ok(&self.library.as_ref().unwrap().1)
    }

    fn draw(&mut self, count: usize, playlist: Option<String>, there: &HashSet<Which>, inc: i64) -> Result<Vec<Album>, Fault> {
        self.albums(inc)?;
        let all = &self.library.as_ref().unwrap().1;
        let mut known = HashSet::new();
        let full: Vec<usize> = (0..all.len()).filter(|i| playlist.as_ref().is_none_or(|p| all[*i].playlist == *p)).filter(|i| {
            let key = all[*i].key();
            !there.contains(&key) && known.insert(key)
        }).collect();
        let bag = self.bags.entry(playlist).or_default();
        // One can have come in another way since.
        bag.retain(|i| !there.contains(&all[*i].key()));
        let mut out: Vec<usize> = Vec::new();
        // Never the same one twice at once: a small playlist gives fewer.
        while out.len() < count.min(full.len()) {
            if bag.is_empty() {
                bag.extend(full.iter().filter(|i| !out.contains(i)));
            }
            out.push(bag.swap_remove(self.dice.below(bag.len())));
        }
        Ok(out.into_iter().map(|i| all[i].clone()).collect())
    }

    fn track_at(&self, playlist: &str, position: i64) -> Result<Track, Fault> {
        self.web.read(&format!("trackposition/{playlist}/{position}"), TIMEOUT)
    }

    /// Its place in the playlist may be another one by now.
    fn locate(&mut self, a: Album) -> Result<Album, Fault> {
        if plain(&a.playlist) && self.track_at(&a.playlist, a.position).is_ok_and(|t| t.album(&a.playlist).key() == a.key()) {
            return Ok(a);
        }
        self.library = None;
        let inc = self.web.read::<Status>("status", TIMEOUT)?.inc;
        // In the playlist it came from, if it is still there.
        self.albums(inc)?.iter().filter(|b| b.key() == a.key()).min_by_key(|b| b.playlist != a.playlist).cloned().ok_or(Fault::Odd)
    }

    fn start(&mut self, a: Album) -> Result<(), Fault> {
        let a = self.locate(a)?;
        self.web.tell(&format!("start/{}/{}", a.playlist, a.position))
    }

    fn start_song(&mut self, a: Album, track: i64) -> Result<(), Fault> {
        let a = self.locate(a)?;
        let at = self.songs(&a)?.iter().find(|s| s.track == track).ok_or(Fault::Odd)?.position;
        self.web.tell(&format!("start/{}/{at}", a.playlist))
    }

    /// From its first track on, as long as they belong to it. One by one: the list of a whole
    /// playlist can have many thousands.
    fn songs(&self, a: &Album) -> Result<Vec<Song>, Fault> {
        let first = self.track_at(&a.playlist, a.position)?;
        let (album, title) = (first.album_id, first.album.clone());
        let mut all = vec![first.song()];
        // After the last one of the playlist there is no answer.
        while all.len() < MOST_SONGS
            && let Ok(t) = self.track_at(&a.playlist, a.position + all.len() as i64)
            && (t.album_id, &t.album) == (album, &title)
        {
            all.push(t.song());
        }
        Ok(all)
    }
}

fn now(s: Status) -> Now {
    let either = |a: String, b: String| if a.is_empty() { b } else { a };
    let album_artist = either(s.track.album_artist, either(s.artist.clone(), s.track.artist.clone()));
    Now {
        playing: s.status == "playing",
        paused: s.status == "paused",
        title: either(s.title, s.track.title),
        artist: either(s.artist, s.track.artist),
        album: either(s.album, s.track.album),
        album_artist,
        track: s.id,
        // Whole seconds: nothing finer is shown, and each change is drawn.
        at: (s.progress / 1000.0).max(0.0).floor() as f32,
        length: (s.track.duration / 1000.0).max(0.0).floor() as f32,
        volume: s.volume.clamp(0.0, 100.0) as u8,
    }
}

/// Letters and digits in lower case, in words.
fn words(text: &str) -> Vec<String> {
    text.to_lowercase().split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).map(Into::into).collect()
}

/// Most of the words have to be in its title or artist; those in the title count more, and a title
/// without other words is better.
fn best<'a>(all: &'a [Album], asked: &str) -> Option<&'a Album> {
    let mut asked = words(asked);
    if asked.iter().any(|w| !matches!(w.as_str(), "the" | "a" | "by" | "album")) {
        asked.retain(|w| !matches!(w.as_str(), "the" | "a" | "by" | "album"));
    }
    if asked.is_empty() {
        return None;
    }
    let score = |a: &Album| {
        let (title, artist) = (words(&a.title), words(&a.artist));
        let hit = asked.iter().filter(|w| title.contains(w) || artist.contains(w)).count();
        let of_title = title.iter().filter(|w| asked.contains(w)).count();
        (hit * 3 >= asked.len() * 2).then(|| hit as f32 / asked.len() as f32 + of_title as f32 / title.len().max(1) as f32 * 0.5)
    };
    all.iter().filter_map(|a| Some((score(a)?, a))).max_by(|a, b| a.0.total_cmp(&b.0)).map(|b| b.1)
}

// ---------------------------------------------------------------- covers

fn fetch_covers(covers: &Covers, web: &Web, tx: &mpsc::Sender<Told>) {
    loop {
        let next = {
            let mut w = covers.wanted.lock().unwrap();
            loop {
                if w.1 {
                    return;
                }
                if let Some(n) = w.0.pop_front() {
                    break n;
                }
                w = covers.more.wait(w).unwrap();
            }
        };
        let cover = web.get(&format!("pic/medium/{}", next.track), COVER_BYTES, TIMEOUT).ok().and_then(|b| square(&b, next.side));
        let told = match next.record {
            Some(record) => Told::Cover { record, side: next.side, cover: cover.and_then(|p| Cover::new(next.side, p)) },
            None => Told::Picture { track: next.track, picture: cover.and_then(|p| Picture::new(next.side as usize, next.side as usize, p)).map(Arc::new) },
        };
        if tx.send(told).is_err() {
            return;
        }
    }
}

/// The middle of the picture, `side` px square.
fn square(bytes: &[u8], side: u32) -> Option<Vec<u8>> {
    let mut reader = image::ImageReader::new(std::io::Cursor::new(bytes)).with_guessed_format().ok()?;
    let mut limits = image::Limits::default();
    (limits.max_image_width, limits.max_image_height, limits.max_alloc) = (Some(4096), Some(4096), Some(128 << 20));
    reader.limits(limits);
    let picture = reader.decode().ok()?;
    let (w, h) = (picture.width(), picture.height());
    let least = w.min(h);
    if least < 8 {
        return None;
    }
    let cut = picture.crop_imm((w - least) / 2, (h - least) / 2, least, least);
    Some(cut.resize_exact(side, side, image::imageops::FilterType::Triangle).into_rgba8().into_raw())
}

#[cfg(test)]
pub(crate) mod fake {
    //! Something that answers like Tauon, as its wiki describes.

    use std::io::{BufRead, BufReader, Write};
    use std::net::TcpListener;

    use super::*;

    pub struct Fake {
        pub address: String,
        pub asked: mpsc::Receiver<String>,
    }

    /// How many tracks each album has. The first has the number of the album, the others
    /// that number and 10000 more each.
    pub const SONGS: i64 = 12;

    fn track(id: i64, position: i64) -> String {
        let (n, k) = (id % 10000, id / 10000);
        let title = if k == 0 { format!("Track {n}") } else { format!("Track {n}, part {}", k + 1) };
        format!(r#"{{"title":"{title}","artist":"Someone {n}","album":"Album {n}","album_artist":"Artist {n}","duration":200000,"id":{id},"position":{position},"album_id":{n},"path":"/music/Artist {n}/Album {n}/{k}.flac","track_number":"{}","can_download":true,"has_lyrics":false}}"#, k + 1)
    }

    fn id_at(position: i64) -> i64 {
        position / 100 + position % 100 * 10000
    }

    pub fn start(albums: i64) -> Fake {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = format!("http://{}/api1", listener.local_addr().unwrap());
        let (tx, asked) = mpsc::channel();
        std::thread::spawn(move || {
            let mut playing = HashMap::from([("status", "stopped".to_string()), ("id", "0".into())]);
            for stream in listener.incoming() {
                let Ok(mut s) = stream else { continue };
                let mut line = String::new();
                let mut r = BufReader::new(s.try_clone().unwrap());
                let _ = r.read_line(&mut line);
                loop {
                    let mut l = String::new();
                    if r.read_line(&mut l).unwrap_or(0) <= 2 {
                        break;
                    }
                }
                let path = line.split(' ').nth(1).unwrap_or_default().trim_start_matches("/api1/").to_string();
                let parts: Vec<&str> = path.split('/').collect();
                let mut kind = "application/json";
                let body: Vec<u8> = match parts[..] {
                    ["status"] => {
                        let id: i64 = playing["id"].parse().unwrap();
                        let n = id % 10000;
                        format!(r#"{{"status":"{}","inc":1,"id":{id},"title":"Track {n}","artist":"Someone {n}","album":"Album {n}","progress":61500,"volume":50,"playlist":"11","position":0,"track":{}}}"#, playing["status"], track(id, 0)).into()
                    }
                    ["playlists"] => r#"{"playlists":[{"name":"One","id":"11","count":9},{"name":"Two","id":"22","count":9}]}"#.into(),
                    // Each playlist has the same albums.
                    ["albums", _] => format!(r#"{{"albums":[{}]}}"#, (1..=albums).map(|n| track(n, n * 100)).collect::<Vec<_>>().join(",")).into(),
                    ["trackposition", _, p] => {
                        let p: i64 = p.parse().unwrap();
                        // What follows is another album.
                        let id = if p % 100 < SONGS { id_at(p) } else { p / 100 + 1 };
                        track(id, p).into()
                    }
                    ["start", _, p] => {
                        playing = HashMap::from([("status", "playing".to_string()), ("id", id_at(p.parse().unwrap()).to_string())]);
                        "{}".into()
                    }
                    ["pause"] => {
                        playing.insert("status", "paused".into());
                        "{}".into()
                    }
                    ["pic", "medium", n] if n != "3" => {
                        kind = "image/png";
                        let mut png = Vec::new();
                        let shade = (n.parse::<u32>().unwrap() * 40 % 256) as u8;
                        image::RgbImage::from_pixel(40, 20, image::Rgb([shade, 90, 200])).write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png).unwrap();
                        png
                    }
                    ["pic", ..] => Vec::new(),
                    _ => "{}".into(),
                };
                let _ = tx.send(path.clone());
                let _ = write!(s, "HTTP/1.1 200 OK\r\nContent-Type: {kind}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len());
                let _ = s.write_all(&body);
            }
        });
        Fake { address, asked }
    }

    pub fn connect(f: &Fake) -> Tauon {
        Tauon::with(&f.address, || Some(None)).unwrap()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn until<T>(t: &Tauon, mut found: impl FnMut(Told) -> Option<T>) -> T {
        let end = Instant::now() + Duration::from_secs(10);
        while Instant::now() < end {
            while let Some(told) = t.poll() {
                if let Some(x) = found(told) {
                    return x;
                }
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        panic!("it never came");
    }

    #[test]
    fn it_draws_plays_and_gets_covers() {
        let fake = fake::start(7);
        let t = fake::connect(&fake);
        assert_eq!(until(&t, |s| if let Told::Playlists(p) = s { Some(p) } else { None }), [("11", "One"), ("22", "Two")].map(|(a, b)| (a.to_string(), b.to_string())));
        t.draw(7, None, HashSet::new());
        let drawn = until(&t, |s| if let Told::Drawn(a) = s { Some(a) } else { None });
        // Each once, though they are in two playlists.
        assert_eq!(drawn.iter().map(|a| a.track).collect::<HashSet<_>>().len(), 7);
        // No more than there are at once; and only of the playlist that was chosen.
        for (of, all) in [(None, 7), (Some("22".to_string()), 7), (Some("33".into()), 0)] {
            t.draw(9, of.clone(), HashSet::new());
            let got = until(&t, |s| if let Told::Drawn(a) = s { Some(a) } else { None });
            assert_eq!(got.iter().map(|a| a.track).collect::<HashSet<_>>().len(), all);
            assert!(got.len() == all && of.is_none_or(|p| got.iter().all(|a| a.playlist == p)));
        }

        // None that is there already, in whatever playlist; and when all are, none.
        for there in [5, 7] {
            t.draw(9, Some("22".into()), drawn[..there].iter().map(Album::key).collect());
            let got = until(&t, |s| if let Told::Drawn(a) = s { Some(a) } else { None });
            assert!(got.len() == 7 - there && got.iter().all(|a| drawn[there..].iter().any(|d| d.key() == a.key())));
        }
        until(&t, |s| matches!(s, Told::Problem(_)).then_some(()));

        t.start(drawn[0].clone());
        let playing = until(&t, |s| if let Told::Link(Link::Here(n)) = s { n.playing.then_some(n) } else { None });
        assert!(drawn[0].is(&playing.album_artist, &playing.album));
        assert_eq!((playing.at, playing.length, playing.volume), (61.0, 200.0, 50));
        assert!(fake.asked.try_iter().any(|p| p == format!("start/11/{}", drawn[0].position)));
        t.key(Key::Pause);
        until(&t, |s| matches!(s, Told::Link(Link::Here(n)) if n.paused).then_some(()));

        // What is on it, and one of its tracks.
        t.songs(8, drawn[1].clone());
        let songs = until(&t, |s| if let Told::Songs { record: 8, songs } = s { songs } else { None });
        assert_eq!(songs.len() as i64, fake::SONGS);
        assert!(songs[0].track == drawn[1].track && songs[2].title.ends_with("part 3") && (songs[2].number.as_str(), songs[2].length) == ("3", 200.0));
        t.start_song(drawn[1].clone(), songs[2].track);
        until(&t, |s| matches!(s, Told::Link(Link::Here(n)) if n.playing && n.track == songs[2].track).then_some(()));
        t.start_song(drawn[1].clone(), 7_777_777);
        until(&t, |s| matches!(s, Told::Refused(7_777_777)).then_some(()));

        t.cover(5, 2, 64, false);
        t.cover(6, 3, 64, false);
        let mut got = HashMap::new();
        until(&t, |s| {
            if let Told::Cover { record, cover, .. } = s {
                got.insert(record, cover.map(|c| c.side));
            }
            (got.len() == 2).then_some(())
        });
        assert_eq!(got, HashMap::from([(5, Some(64)), (6, None)]));
    }

    #[test]
    fn an_album_is_the_same_by_artist_title_and_folder() {
        let a = |album_artist: &str, artist: &str, path: &str, playlist: &str| {
            Track { album_artist: album_artist.into(), artist: artist.into(), album: "Night".into(), path: path.into(), ..Default::default() }.album(playlist)
        };
        let one = a("Otto Vale", "", "/music/Night/01.flac", "11");
        // In another playlist, where it begins with another track.
        assert_eq!(one.key(), a("otto vale", "Someone", "/music/Night/04.flac", "22").key());
        assert_ne!(one.key(), a("Otto Vale", "", "/music/Night (live)/01.flac", "11").key());
        assert_ne!(one.key(), a("Another", "", "/music/Night/01.flac", "11").key());
        assert_eq!((a("x", "", r"C:\music\Night\1.mp3", "1").folder, a("x", "", "", "1").folder), ("Night".into(), String::new()));
    }

    #[test]
    fn an_album_is_found_by_its_words() {
        let a = |artist: &str, title: &str| Album { artist: artist.into(), title: title.into(), ..Default::default() };
        let all = [a("The Paper Lanterns", "Night Swimming Pool"), a("The Paper Lanterns", "Night"), a("Otto Vale", "Greatest Hits")];
        let title = |w: &str| best(&all, w).map(|a| a.title.as_str());
        assert_eq!(title("Night by the Paper Lanterns"), Some("Night"));
        assert_eq!(title("night swimming pool"), Some("Night Swimming Pool"));
        assert_eq!(title("otto vale"), Some("Greatest Hits"));
        assert_eq!((title("something else entirely"), title("  ")), (None, None));
    }

    #[test]
    fn nothing_there_is_said_in_two_ways() {
        // A port that was free a moment ago.
        let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
        let address = format!("http://127.0.0.1:{port}/api1");
        for (installed, link) in [((|| Some(None)) as fn() -> _, Link::Silent(None)), (|| None, Link::Missing)] {
            let t = Tauon::with(&address, installed).unwrap();
            assert_eq!(until(&t, |s| if let Told::Link(l) = s { Some(l) } else { None }), link);
        }
    }

    #[test]
    fn odd_answers_are_no_harm() {
        let s: Status = serde_json::from_str(r#"{"status":"playing","title":null,"id":"x","progress":-5,"volume":900,"new":{}}"#).unwrap();
        let n = now(s);
        assert!(n.playing && n.title.is_empty() && n.at == 0.0 && n.volume == 100);
        assert!(!plain("../x") && plain("12-ab_3"));
        assert!(square(b"not a picture", 64).is_none());
    }
}
