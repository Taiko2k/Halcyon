//! Records from Tauon Music Box: they fall from the sky into a pile beside the user, and are taken,
//! looked at, played from the hand, thrown, and dismissed. What is here is where they are and what
//! hands do with them; how they fall is worked out in halcyon-records, on its own thread. The gizmo
//! that summons them is in `files/record_player.rs`.

pub mod cover;
mod leaf;
mod ring;
pub mod tauon;

use std::collections::{BTreeMap, HashSet, VecDeque};
use std::sync::Arc;

use glam::{Mat4, Quat, Vec2, Vec3};
use halcyon_ui::render::Picture;
use halcyon_records::{HALF, HALF_THICK, Runner, STEP, Seen, World};

use crate::files::object::{Body, State, facing};
use crate::files::look::tracks::{On, Songs, Tracks};
use crate::gfx::records::Drawn;
use cover::Cover;
use leaf::Leaf;
use tauon::{Album, Key, Link, Now, Tauon, Told, Which};

type Pose = (Vec3, Quat);

/// So many can be there. Then no more can be summoned.
pub const MOST: usize = 1000;
/// The side of a cover in the pile, and in the hand, px.
pub const SMALL: u32 = 256;
const LARGE: u32 = 1024;

/// They fall from this far above the floor, m, already this fast, m/s.
const SKY: f32 = 7.0;
const FALLS: f32 = 1.0;
/// One comes after the other in this time, s, when no more than `FEW` are to come; the more there
/// were to begin with, the faster all of them come, down to `LEAST`.
const PAUSE: f64 = 0.09;
const FEW: f64 = 100.0;
const LEAST: f64 = 0.012;
/// Where the pile is: so far out from the left edge of the dashboard, and so far from there towards
/// the user, m.
const OUT: f32 = 0.5;
const NEARER: f32 = 0.5;
/// Without a dashboard, seen from the user: ahead and to the left, m. A larger one spreads, and its
/// edge stays this far from the user, m.
const AHEAD: f32 = 1.25;
const LEFT: f32 = 1.35;
const CLEAR: f32 = 0.75;
/// The user's own place for them is no further away than this, m: beyond `LOST` they vanish.
const FARTHEST: f32 = 7.0;
/// How far from its middle they fall: at least this, m, and more by the root of how many there are.
const SPREAD: f32 = 0.22;
const SPREAD_MORE: f32 = 0.055;

/// In the hand's aim frame: the middle of a held record, ahead and above, so that the hand has its
/// lower edge.
const HOLD: Vec3 = Vec3::new(0.0, 0.13, -0.13);
/// It leans back a little, towards the eyes.
const LEAN: f32 = -0.35;
/// A hand this close takes one, m.
const TOUCH: f32 = 0.06;
/// The light of an aimed one comes and goes in this time, s.
const LIGHT: f32 = 0.09;
/// One that an agent has sent for waits this long, s.
const WAITS: f64 = 25.0;
/// Farther from the user than this, m, one is lost.
const LOST: f32 = 12.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Feel {
    Hover(usize),
    Click(usize),
    Refuse(usize),
    Dismiss(usize),
}

struct Record {
    album: Album,
    body: Body,
    lit: f32,
    playing: f32,
    /// Its large cover was asked for.
    large: bool,
    /// An agent has sent for it: it waits before the user until then, and falls down.
    waits: Option<f64>,
    /// Its place in the rings around the user, also while a hand has it.
    ring: Option<ring::Place>,
}

/// What the renderer has to do.
pub enum Change {
    Cover { id: u32, cover: Cover, first: bool },
    Gone(u32),
}

/// What the gizmo shows.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Shown {
    pub link: Link,
    /// Still to come.
    pub waiting: usize,
    /// Asked for, but Tauon has not said which yet.
    pub drawing: bool,
    pub there: usize,
    /// Those that are in no ring around the user.
    pub loose: usize,
    pub problem: Option<String>,
}

pub struct Records {
    address: String,
    tauon: Option<Tauon>,
    /// Gizmos that need the link.
    gizmos: usize,
    link: Link,
    playlists: Vec<(String, String)>,
    runner: Option<Runner>,
    seen: Vec<Seen>,
    all: BTreeMap<u32, Record>,
    next: u32,
    waiting: VecDeque<Album>,
    /// The most that waited since there were none: they set the pace up to the last one.
    most: usize,
    /// Requests that Tauon has not answered.
    drawing: usize,
    /// So many of their answers are not wanted any more.
    dropped: usize,
    due: f64,
    /// The middle of the pile on the floor.
    pile: Option<Vec3>,
    /// The middle of it, as the user has chosen it.
    spot: Option<Vec3>,
    /// Where it is to be beside the dashboard, if that is there.
    beside: Option<Vec3>,
    floor: f32,
    eye: Vec3,
    look: Quat,
    now: f64,
    aimed: [Option<u32>; 2],
    before: [Option<u32>; 2],
    gripping: [bool; 2],
    /// The tracks of a held one.
    leaf: Option<Leaf>,
    changes: Vec<Change>,
    /// What an agent looks for: the words, and what came of it.
    asked: Option<(u64, String)>,
    answer: String,
    asks: u64,
    /// Of what plays: the track whose cover was asked for, and a new one for the gizmo.
    art: Option<i64>,
    new_art: Option<Option<Arc<Picture>>>,
    /// The program is to be opened, by its desktop entry.
    pub open: Option<String>,
    problem: Option<(String, f64)>,
    pub feel: Vec<Feel>,
}

impl Records {
    pub fn new() -> Self {
        Self {
            address: tauon::ADDRESS.into(),
            tauon: None,
            gizmos: 0,
            link: Link::Looking,
            playlists: Vec::new(),
            runner: None,
            seen: Vec::new(),
            all: BTreeMap::new(),
            next: 1,
            waiting: VecDeque::new(),
            most: 0,
            drawing: 0,
            dropped: 0,
            due: 0.0,
            pile: None,
            spot: None,
            beside: None,
            floor: 0.0,
            eye: Vec3::new(0.0, 1.6, 0.0),
            look: Quat::IDENTITY,
            now: 0.0,
            aimed: [None; 2],
            before: [None; 2],
            gripping: [false; 2],
            leaf: None,
            changes: Vec::new(),
            asked: None,
            answer: String::new(),
            asks: 0,
            art: None,
            new_art: None,
            open: None,
            problem: None,
            feel: Vec::new(),
        }
    }

    // ---- the gizmo, and agents

    /// So many gizmos are there. The records stay without one, and still play.
    pub fn gizmos(&mut self, count: usize) {
        self.gizmos = count;
        if count > 0 {
            self.connect();
        }
    }

    fn connect(&mut self) {
        if self.tauon.is_none() {
            self.link = Link::Looking;
            self.tauon = Tauon::new(&self.address).map_err(|e| log::warn!("[records] no thread: {e}")).ok();
        }
    }

    #[cfg(test)]
    pub fn connect_to(&mut self, fake: &tauon::fake::Fake) {
        self.tauon = Some(tauon::fake::connect(fake));
    }

    pub fn shown(&self) -> Shown {
        Shown { link: self.link.clone(), waiting: self.waiting.len(), drawing: self.drawing > self.dropped, there: self.all.len(), loose: self.all.values().filter(|r| r.ring.is_none()).count(), problem: self.problem.as_ref().map(|p| p.0.clone()) }
    }

    pub fn key(&self, key: Key) {
        if let Some(t) = &self.tauon {
            t.key(key);
        }
    }

    pub fn seek(&self, to: f32) {
        if let Some(t) = &self.tauon {
            t.seek((to.max(0.0) * 1000.0) as u32);
        }
    }

    /// The cover of what plays, if it is another one now; or that there is none.
    pub fn take_art(&mut self) -> Option<Option<Arc<Picture>>> {
        self.new_art.take()
    }

    // For agents.

    pub fn told(&self) -> String {
        match &self.link {
            Link::Here(n) if n.playing => format!("playing {} by {}, from {}", n.title, n.artist, n.album),
            Link::Here(n) if n.paused => format!("paused: {} by {}", n.title, n.artist),
            Link::Here(_) => "nothing plays".into(),
            Link::Looking => "connecting to Tauon Music Box".into(),
            Link::Missing => "Tauon Music Box isn't installed".into(),
            Link::Silent(_) => "Tauon Music Box isn't running, or its remote control is off in its settings".into(),
        }
    }

    pub fn answer(&self) -> &str {
        if self.asked.is_some() { "still looking" } else { &self.answer }
    }

    /// Id and name of each.
    pub fn playlists(&self) -> &[(String, String)] {
        &self.playlists
    }

    /// Random ones, of this playlist or of all.
    pub fn summon(&mut self, count: usize, playlist: Option<String>) {
        let room = self.room();
        if let (Some(t), Link::Here(_)) = (&self.tauon, &self.link) {
            // None goes to make room: it could come again, and that would never end.
            if room == 0 {
                self.problem = Some((format!("{MOST} is the most"), self.now + 5.0));
                return;
            }
            self.drawing += 1;
            t.draw(count.min(room), playlist, self.there());
        }
        self.place_pile();
    }

    /// So many more can come.
    fn room(&self) -> usize {
        MOST.saturating_sub(self.all.values().filter(|r| r.body.real()).count() + self.waiting.len())
    }

    /// The albums that lie there or wait.
    fn there(&self) -> HashSet<Which> {
        self.all.values().filter(|r| r.body.real()).map(|r| &r.album).chain(&self.waiting).map(Album::key).collect()
    }

    /// The album that these words mean; [`Self::answer`] says whether there is one.
    pub fn summon_album(&mut self, words: &str) -> Result<(), String> {
        if matches!(self.link, Link::Missing | Link::Silent(_)) {
            return Err(self.told());
        }
        let t = self.tauon.as_ref().ok_or("it isn't connected")?;
        self.asks += 1;
        t.find(self.asks, words.into());
        self.asked = Some((self.asks, words.trim().into()));
        self.place_pile();
        Ok(())
    }

    /// No more come.
    pub fn stop(&mut self) {
        self.waiting.clear();
        self.dropped = self.drawing;
    }

    /// All go but those in a hand, and none comes any more.
    pub fn clear(&mut self) {
        self.stop();
        let now = self.now;
        for (id, r) in self.all.iter_mut().filter(|(_, r)| r.body.holder().is_none() && r.body.real()) {
            // Not all at once: from the oldest to the newest.
            r.body.leave(now + f64::from(id % 16) * 0.03);
        }
    }

    /// All that lie there fly up, go round the user, and stand in rings around them, by artist and
    /// title. When all of them do already, they fall down.
    pub fn circle(&mut self) {
        let free = |r: &Record| r.body.real() && r.body.holder().is_none() && r.waits.is_none();
        let mut ids: Vec<u32> = self.all.iter().filter(|(_, r)| free(r)).map(|(id, _)| *id).collect();
        if self.all.values().all(|r| r.ring.is_some()) {
            self.all.values_mut().for_each(|r| r.ring = None);
            for id in ids {
                let (pos, rot) = (self.all[&id].body.pos, self.all[&id].body.rot);
                // Each a little differently.
                let turn = Vec3::new((id as f32 * 0.71).fract() - 0.5, (id as f32 * 0.29).fract() - 0.5, (id as f32 * 0.53).fract() - 0.5) * 2.0;
                self.simulate(id, pos, rot, Vec3::ZERO, turn);
            }
            return;
        }
        ids.sort_by_cached_key(|id| self.all[id].album.key());
        // One in a hand has lost its place.
        self.all.values_mut().for_each(|r| r.ring = None);
        let places = ring::places(ids.len(), self.eye, self.look, self.floor);
        // The upper ones of the pile start first.
        let mut order = ids.clone();
        order.sort_by(|a, b| self.all[b].body.pos.y.total_cmp(&self.all[a].body.pos.y));
        let part: BTreeMap<u32, f32> = order.iter().enumerate().map(|(i, id)| (*id, i as f32 / ids.len().max(2) as f32)).collect();
        for (id, place) in ids.into_iter().zip(places) {
            let r = self.all.get_mut(&id).unwrap();
            r.body.state = State::Resting;
            r.ring = Some(ring::Place::new((r.body.pos, r.body.rot), part[&id], place, self.eye, self.now));
            if let Some(run) = &mut self.runner {
                run.hold(id);
            }
        }
    }

    /// Where the dashboard is, and how wide its main window is, m.
    pub fn dashboard(&mut self, anchor: Option<Pose>, width: f32) {
        let spot = halcyon_layout::spec::MAIN_AREA_OFFSET + Vec3::new(-width * 0.5 - OUT, 0.0, NEARER);
        self.beside = anchor.map(|(pos, rot)| pos + rot * spot);
    }

    pub fn spot(&self) -> Option<Vec3> {
        self.spot
    }

    /// From now on they land around this place on the floor; without one beside the dashboard.
    pub fn set_spot(&mut self, at: Option<Vec3>) {
        self.spot = at;
        match at {
            // Also those that wait already.
            Some(_) => self.pile = at,
            None => {
                self.pile = None;
                self.place_pile();
            }
        }
    }

    /// Where a laser meets the floor, if that is near enough for records to land.
    pub fn floor_at(&self, from: Vec3, way: Vec3) -> Option<Vec3> {
        let t = (self.floor - from.y) / way.y;
        let at = from + way * t;
        (way.y < 0.0 && t > 0.0 && (at - self.eye).with_y(0.0).length() < FARTHEST).then(|| at.with_y(self.floor))
    }

    fn place_pile(&mut self) {
        if self.spot.is_some() {
            self.pile = self.spot.map(|s| s.with_y(self.floor));
            return;
        }
        // While some lie there or are on their way, it stays where it is.
        if self.pile.is_some() && !(self.all.is_empty() && self.waiting.is_empty() && self.drawing <= 1) {
            return;
        }
        let ahead = (self.look * Vec3::NEG_Z).with_y(0.0).normalize_or(Vec3::NEG_Z);
        let spot = self.beside.unwrap_or(self.eye + ahead * AHEAD - ahead.cross(Vec3::Y) * LEFT);
        self.pile = Some(spot.with_y(self.floor));
    }

    // ---- once per frame

    pub fn frame(&mut self, now: f64, dt: f32, hands: [Option<Pose>; 2], head: Option<Pose>, floor: f32) {
        self.now = now;
        if let Some((pos, rot)) = head {
            (self.eye, self.look) = (pos, rot);
        }
        if floor != self.floor {
            self.floor = floor;
            if let Some(r) = &mut self.runner {
                r.floor(floor);
            }
        }
        while let Some(told) = self.tauon.as_ref().and_then(Tauon::poll) {
            self.heard(told);
        }
        self.problem.take_if(|p| now > p.1);
        self.drop_waiting();

        if let Some(r) = &mut self.runner
            && r.frame(now, &mut self.seen)
        {
            for s in &self.seen {
                // One that was just taken may still be on its way out of there.
                if let Some(r) = self.all.get_mut(&s.id).filter(|r| r.body.holder().is_none() && r.ring.is_none()) {
                    (r.body.pos, r.body.rot) = (s.pos, s.rot);
                }
            }
        }
        let late: Vec<u32> = self.all.iter().filter(|(_, r)| r.waits.is_some_and(|t| self.now >= t) && r.body.real()).map(|(id, _)| *id).collect();
        for id in late {
            let r = self.all.get_mut(&id).unwrap();
            (r.waits, r.body.state) = (None, State::Resting);
            let (pos, rot) = (r.body.pos, r.body.rot);
            self.simulate(id, pos, rot, Vec3::ZERO, Vec3::new(0.4, 0.0, 0.2));
        }
        let far = self.eye;
        for r in self.all.values_mut() {
            // The simulation moves all others.
            r.body.step(now, dt, hands, None, None);
            if let Some(p) = r.ring.filter(|_| r.body.real() && r.body.holder().is_none()) {
                (r.body.pos, r.body.rot) = p.at(now);
            }
            if r.body.holder().is_none() && r.body.pos.distance_squared(far) > LOST * LOST {
                r.body.vanish(now);
            }
        }
        self.turn_leaf(dt);
        let playing = match &self.link {
            Link::Here(n) if n.playing => Some(n),
            _ => None,
        };
        let left = (-dt / LIGHT).exp();
        for (id, r) in &mut self.all {
            let lit = if self.aimed.contains(&Some(*id)) && r.body.holder().is_none() { 1.0 } else { 0.0 };
            let on = playing.is_some_and(|n| plays(n, &r.album));
            r.lit = lit + (r.lit - lit) * left;
            r.playing = f32::from(u8::from(on)) + (r.playing - f32::from(u8::from(on))) * left;
        }
        let gone: Vec<u32> = self.all.iter().filter(|(_, r)| r.body.gone(now)).map(|(id, _)| *id).collect();
        for id in gone {
            self.all.remove(&id);
            self.changes.push(Change::Gone(id));
            if let Some(r) = &mut self.runner {
                r.remove(id);
            }
            if let Some(t) = &self.tauon {
                t.forget_cover(id);
            }
        }
        if self.gizmos == 0 && self.all.is_empty() && self.waiting.is_empty() && self.drawing == 0 && self.tauon.is_some() {
            (self.tauon, self.runner, self.pile, self.link, self.art, self.asked) = (None, None, None, Link::Looking, None, None);
            self.new_art = Some(None);
        }
        self.before = std::mem::take(&mut self.aimed);
    }

    fn heard(&mut self, told: Told) {
        match told {
            Told::Link(l) => {
                if !matches!(l, Link::Here(_)) {
                    (self.drawing, self.dropped, self.asked) = (0, 0, None);
                }
                let track = if let Link::Here(n) = &l && (n.playing || n.paused) { Some(n.track) } else { None };
                if track != self.art && self.gizmos > 0 {
                    self.art = track;
                    match (&self.tauon, track) {
                        (Some(t), Some(track)) => t.picture(track),
                        _ => self.new_art = Some(None),
                    }
                }
                self.link = l;
            }
            Told::Playlists(all) => self.playlists = all,
            Told::Drawn(all) => {
                self.drawing = self.drawing.saturating_sub(1);
                if self.dropped > 0 {
                    self.dropped -= 1;
                    return;
                }
                if all.is_empty() {
                    self.problem = Some(("There are no albums there".into(), self.now + 5.0));
                }
                // Another request can have brought one meanwhile.
                let (there, room) = (self.there(), self.room());
                self.waiting.extend(all.into_iter().filter(|a| !there.contains(&a.key())).take(room));
            }
            Told::Found { number, album } => {
                let Some((_, words)) = self.asked.take_if(|a| a.0 == number) else { return };
                self.answer = match &album {
                    Some(a) => format!("found: {} by {}. Its record is before the user", a.title, a.artist),
                    None => format!("no album like {words} is in the library"),
                };
                if let Some(a) = album {
                    self.present(a);
                }
            }
            Told::Picture { track, picture } => {
                if self.art == Some(track) {
                    self.new_art = Some(picture);
                }
            }
            Told::Cover { record, side, cover } => {
                // Let go meanwhile, it needs no large one.
                if let (Some(cover), true) = (cover, self.all.get(&record).is_some_and(|r| r.large || side == SMALL)) {
                    self.changes.push(Change::Cover { id: record, cover, first: side == LARGE });
                }
            }
            Told::Songs { record, songs } => {
                let track = self.track();
                if let (Some(l), Some(r)) = (self.leaf.as_mut().filter(|l| l.record == record), self.all.get(&record)) {
                    l.fill(songs.map(|s| leaf::lines(&s, &r.album.artist)), track);
                }
            }
            Told::Refused(track) => {
                let now = self.now;
                if let Some(l) = self.leaf.as_mut()
                    && let Some(holder) = l.hand
                    && l.refuse(track, now)
                {
                    self.feel.push(Feel::Refuse(1 - holder));
                }
            }
            Told::Problem(p) => self.problem = Some((p, self.now + 5.0)),
        }
    }

    fn drop_waiting(&mut self) {
        // After a pause it doesn't make up for the time.
        self.due = self.due.max(self.now - 0.1);
        self.most = if self.waiting.is_empty() { 0 } else { self.most.max(self.waiting.len()) };
        while self.now >= self.due && !self.waiting.is_empty() {
            self.due += pause(self.most);
            let album = self.waiting.pop_front().unwrap();
            self.fall(album);
        }
    }

    /// The one that an agent has sent for comes to the user and waits there.
    fn present(&mut self, album: Album) {
        self.all.values_mut().filter(|r| r.waits.is_some()).for_each(|r| r.waits = Some(self.now));
        let ahead = (self.look * Vec3::NEG_Z).with_y(0.0).normalize_or(Vec3::NEG_Z);
        let to = self.eye + ahead * 0.8 + ahead.cross(Vec3::Y) * 0.44 - Vec3::Y * 0.2;
        // One that is there already comes itself.
        self.waiting.retain(|a| a.key() != album.key());
        let there = self.all.iter().find(|(_, r)| r.body.real() && r.album.key() == album.key()).map(|(id, r)| (*id, r.body.holder()));
        let id = match there {
            Some((_, Some(_))) => return,
            Some((id, None)) => {
                if let Some(run) = &mut self.runner {
                    run.hold(id);
                }
                id
            }
            None => self.add(album, to + Vec3::Y * 1.5, facing(to, self.eye)),
        };
        let r = self.all.get_mut(&id).unwrap();
        (r.body.state, r.waits, r.ring) = (State::Arriving { to }, Some(self.now + WAITS), None);
    }

    /// One comes from the sky.
    fn fall(&mut self, album: Album) {
        let Some(pile) = self.pile else { return };
        // The user's own place is the middle, even close to them.
        let clear = if self.spot.is_some() { pile } else { self.eye };
        let (at, rot, turn) = start(self.next, self.all.len() + self.waiting.len(), pile, clear);
        let at = at - glide(at, rot, turn, self.floor);
        let id = self.add(album, at, rot);
        self.simulate(id, at, rot, Vec3::NEG_Y * FALLS, turn);
    }

    /// From now on it falls.
    fn simulate(&mut self, id: u32, at: Vec3, rot: Quat, vel: Vec3, turn: Vec3) {
        if self.runner.is_none() {
            self.runner = Runner::new(self.floor).map_err(|e| log::warn!("[records] no thread: {e}")).ok();
        }
        if let Some(r) = &mut self.runner {
            r.put(id, at, rot, vel, turn);
        }
    }

    fn add(&mut self, album: Album, at: Vec3, rot: Quat) -> u32 {
        if self.all.len() >= MOST
            && let Some(r) = self.all.values_mut().find(|r| r.body.real() && r.body.holder().is_none())
        {
            r.body.vanish(self.now);
        }
        let id = self.next;
        self.next += 1;
        if let Some(t) = &self.tauon {
            t.cover(id, album.track, SMALL, false);
        }
        let body = Body::new(at, rot, Vec2::splat(HALF), State::Resting);
        self.all.insert(id, Record { album, body, lit: 0.0, playing: 0.0, large: false, waits: None, ring: None });
        id
    }

    // ---- the tracks of a held one

    /// Where the one is that an agent has sent for.
    #[cfg(test)]
    pub fn sent_for(&self) -> Option<Vec3> {
        self.all.values().find(|r| r.waits.is_some()).map(|r| r.body.pos)
    }

    /// What plays, or pauses.
    fn track(&self) -> Option<i64> {
        if let Link::Here(n) = &self.link { (n.playing || n.paused).then_some(n.track) } else { None }
    }

    fn turn_leaf(&mut self, dt: f32) {
        let held = |id: u32| self.all.get(&id).filter(|r| r.body.real() && r.body.holder().is_some()).map(|r| (r.body.pos, r.body.rot));
        let (now, track) = (self.now, self.track());
        if let Some(l) = &mut self.leaf {
            let sleeve = l.hand.and_then(|_| held(l.record));
            let opens = l.step(now, dt, sleeve, (self.eye, self.look), track);
            let again = opens && l.songs == Songs::Failed;
            if again {
                l.songs = Songs::Waiting;
                let id = l.record;
                self.ask_songs(id);
            }
        }
        self.leaf.take_if(|l| l.gone());
        // It begins with the grip, so that the tracks are there when it opens.
        if self.leaf.is_none()
            && let Some((id, hand, pose)) = (0..2).find_map(|h| self.held(h).map(|id| (id, h, (self.all[&id].body.pos, self.all[&id].body.rot))))
        {
            self.leaf = Some(Leaf::new(id, hand, pose, now));
            self.ask_songs(id);
        }
    }

    fn ask_songs(&self, id: u32) {
        if let (Some(t), Some(r)) = (&self.tauon, self.all.get(&id)) {
            t.songs(id, r.album.clone());
        }
    }

    /// The list, where it is, and how opaque.
    pub fn tracks(&self) -> Option<(Tracks, Pose, f32)> {
        let l = self.leaf.as_ref().filter(|l| l.shows())?;
        let album = &self.all.get(&l.record)?.album;
        let (pressed, waits, refused) = l.state(self.now);
        let now = self.track().map(|t| (t, matches!(&self.link, Link::Here(n) if n.playing)));
        let view = Tracks { title: album.title.clone(), artist: album.artist.clone(), songs: l.songs.clone(), first: l.first, on: l.on, pressed, now, waits, refused };
        Some((view, l.pose(), l.opacity()))
    }

    /// The laser of this hand is on the list.
    pub fn on_tracks(&self, hand: usize) -> bool {
        self.leaf.as_ref().is_some_and(|l| l.on.is_some() && l.hand.is_some_and(|h| h != hand))
    }

    /// The thumbstick scrolls the list that the hand points at. True: it is for that.
    pub fn stick(&mut self, hand: usize, stick: (f32, f32)) -> bool {
        let Some(moved) = self.leaf.as_mut().filter(|l| l.hand.is_some_and(|h| h != hand)).and_then(|l| l.stick(hand, stick, self.now)) else { return false };
        if moved {
            self.feel.push(Feel::Click(hand));
        }
        true
    }

    /// The trigger on the list: a track plays, and the one that plays pauses, or goes on.
    pub fn press(&mut self, hand: usize) -> bool {
        if !self.on_tracks(hand) {
            return false;
        }
        let Some(l) = &mut self.leaf else { return false };
        let done = match l.on {
            Some(On::Strip(down)) => l.page(down, self.now),
            Some(On::Line(i)) => match (l.track(i), &self.tauon, &self.link, self.all.get(&l.record)) {
                (Some(track), Some(t), Link::Here(n), Some(r)) => {
                    l.press(self.now);
                    if n.track == track && n.playing {
                        t.key(Key::Pause);
                    } else if n.track == track && n.paused {
                        t.key(Key::Play);
                    } else {
                        l.asked_for(track, self.now);
                        t.start_song(r.album.clone(), track);
                    }
                    true
                }
                _ => false,
            },
            _ => return true,
        };
        self.feel.push(if done { Feel::Click(hand) } else { Feel::Refuse(hand) });
        true
    }

    // ---- hands

    /// What the hand's laser meets nearer than `limit`, or what the hand touches: how far away.
    pub fn point(&mut self, hand: usize, at: Pose, limit: f32) -> Option<f32> {
        let way = at.1 * Vec3::NEG_Z;
        let mut best: Option<(u32, f32)> = None;
        for (id, r) in self.all.iter().filter(|(_, r)| r.body.real() && r.body.holder().is_none()) {
            // Far from the ray, by a ball around it.
            let to = r.body.pos - at.0;
            let along = to.dot(way).max(0.0);
            if (to - way * along).length_squared() > 0.09 {
                continue;
            }
            if let Some(d) = meets(&r.body, at.0, way, TOUCH).filter(|d| *d < best.map_or(limit, |b| b.1)) {
                best = Some((*id, d));
            }
        }
        // The one in the other hand stops the laser, and has nothing to take.
        let sleeve = self.held(1 - hand).and_then(|id| meets(&self.all[&id].body, at.0, way, 0.0)).filter(|d| *d < best.map_or(limit, |b| b.1));
        if sleeve.is_some() {
            best = None;
        }
        // The list is in front of what lies behind it.
        if let Some(l) = &mut self.leaf
            && let Some((d, on)) = l.meets(hand, at).filter(|m| m.0 < sleeve.or(best.map(|b| b.1)).unwrap_or(limit))
        {
            if l.point(on, self.now) {
                self.feel.push(Feel::Hover(hand));
            }
            return Some(d);
        }
        if sleeve.is_some() {
            return sleeve;
        }
        let (id, d) = best?;
        self.aimed[hand] = Some(id);
        if self.before[hand] != Some(id) {
            self.feel.push(Feel::Hover(hand));
        }
        Some(d)
    }

    pub fn aims(&self, hand: usize) -> bool {
        self.aimed[hand].is_some()
    }

    pub fn held(&self, hand: usize) -> Option<u32> {
        self.all.iter().find(|(_, r)| r.body.holder() == Some(hand)).map(|(id, _)| *id)
    }

    /// The grip went down: the aimed one comes to the hand.
    pub fn grip(&mut self, hand: usize, at: Pose) -> bool {
        let Some((id, r)) = self.aimed[hand].and_then(|id| Some((id, self.all.get_mut(&id)?))).filter(|(_, r)| r.body.real()) else { return false };
        // Its cover towards the user, upright.
        r.waits = None;
        r.body.hold(hand, at, HOLD, Quat::from_rotation_x(LEAN));
        if let Some(run) = &mut self.runner {
            run.hold(id);
        }
        if let (Some(t), false) = (&self.tauon, std::mem::replace(&mut r.large, true)) {
            t.cover(id, r.album.track, LARGE, true);
        }
        self.gripping[hand] = true;
        self.feel.push(Feel::Click(hand));
        true
    }

    /// The grip that took one is still down, or was until now.
    pub fn owns_grip(&self, hand: usize) -> bool {
        self.gripping[hand]
    }

    /// Let go it falls, or flies on with the hand's speed.
    pub fn release(&mut self, hand: usize) {
        self.gripping[hand] = false;
        let Some(id) = self.held(hand) else { return };
        let r = self.all.get_mut(&id).unwrap();
        // Large covers are only for the hands: they take 16 times the memory.
        if let (Some(t), true) = (&self.tauon, std::mem::take(&mut r.large)) {
            t.forget_cover(id);
            t.cover(id, r.album.track, SMALL, false);
        }
        let b = &mut r.body;
        b.release(None);
        // Out of a ring and not thrown, it goes back to its place.
        r.ring = r.ring.take().filter(|_| !matches!(b.state, State::Flying { .. })).map(|p| p.back((b.pos, b.rot), self.now));
        if r.ring.is_some() {
            return;
        }
        let (vel, turn) = if let State::Flying { vel, spin, .. } = b.state { (vel, spin) } else { (Vec3::ZERO, Vec3::ZERO) };
        b.state = State::Resting;
        let (pos, rot) = (b.pos, b.rot);
        self.simulate(id, pos, rot, vel, turn);
    }

    /// Released behind the shoulder it goes away, as other things do.
    pub fn release_behind(&mut self, hand: usize, (head, look): Pose) {
        let Some(id) = self.held(hand) else { return };
        let off = self.all[&id].body.pos - head;
        if off.length() < 0.95 && off.y > -0.6 && off.dot(look * Vec3::NEG_Z) < -0.12 {
            self.dismiss_one(hand, id);
        }
    }

    /// A click with one in the hand: it plays; the one that plays pauses, and goes on.
    pub fn press_held(&mut self, hand: usize) -> bool {
        let Some(id) = self.held(hand) else { return false };
        let album = &self.all[&id].album;
        let Some((t, Link::Here(now))) = self.tauon.as_ref().map(|t| (t, &self.link)) else {
            self.feel.push(Feel::Refuse(hand));
            return true;
        };
        match plays(now, album) {
            true if now.playing => t.key(Key::Pause),
            true if now.paused => t.key(Key::Play),
            _ => t.start(album.clone()),
        }
        self.feel.push(Feel::Click(hand));
        true
    }

    /// The held one, or else the one that is aimed at.
    pub fn dismiss(&mut self, hand: usize) -> bool {
        self.held(hand).or(self.aimed[hand]).is_some_and(|id| self.dismiss_one(hand, id))
    }

    fn dismiss_one(&mut self, hand: usize, id: u32) -> bool {
        let Some(r) = self.all.get_mut(&id).filter(|r| r.body.real()) else { return false };
        r.body.vanish(self.now);
        // What lay on it falls at once.
        if let Some(run) = &mut self.runner {
            run.hold(id);
        }
        self.feel.push(Feel::Dismiss(hand));
        true
    }

    /// Nothing stays in a hand: the records can't be seen.
    pub fn let_go(&mut self) {
        for hand in 0..2 {
            self.release(hand);
            self.aimed[hand] = None;
        }
        self.leaf = None;
    }

    // ---- drawing

    pub fn take_changes(&mut self) -> Vec<Change> {
        std::mem::take(&mut self.changes)
    }

    pub fn drawn(&self) -> Vec<Drawn> {
        self.all.iter().map(|(&id, r)| {
            let size = Vec3::splat(r.body.presence(self.now).max(0.001));
            Drawn { id, model: Mat4::from_scale_rotation_translation(size, r.body.rot, r.body.pos), lit: r.lit, playing: r.playing }
        }).collect()
    }

    /// The `n`th that lies there (`halcyonctl aim`).
    pub fn aim_point(&self, n: usize) -> Option<Vec3> {
        self.all.values().filter(|r| r.body.real()).nth(n).map(|r| r.body.pos)
    }
}

fn plays(n: &Now, a: &Album) -> bool {
    a.is(&n.album_artist, &n.album)
}

/// From one to the next, of so many, s.
fn pause(waiting: usize) -> f64 {
    (PAUSE * (FEW / waiting.max(1) as f64).min(1.0)).max(LEAST)
}

/// Where the `n`th begins to fall, how it is turned, and how it turns. `there`: so many will lie there.
/// `user`: they keep clear of there, unless it is the pile itself.
fn start(n: u32, there: usize, pile: Vec3, user: Vec3) -> (Vec3, Quat, Vec3) {
    // Evenly over the circle, and never two after each other at the same place.
    let part = |k: f32| (n as f32 * k).fract();
    let spread = SPREAD + SPREAD_MORE * (there as f32).sqrt();
    let angle = part(0.618_034) * std::f32::consts::TAU;
    let off = spread * part(0.754_877_7).sqrt();
    // A large pile moves away from the user, not over them.
    let way = (pile - user).with_y(0.0);
    let middle = if way == Vec3::ZERO { pile } else { pile + way.normalize() * (spread + CLEAR - way.length()).max(0.0) };
    let at = middle + Vec3::new(angle.cos() * off, SKY + part(0.43) * 0.3, angle.sin() * off);
    // Nearly flat, more or less tilted, with either side up.
    let tilt = std::f32::consts::FRAC_PI_2 * if part(0.379) < 0.7 { -1.0 } else { 1.0 } + (part(0.569_840_3) - 0.5) * 1.1;
    let rot = Quat::from_rotation_y(part(0.324_718) * std::f32::consts::TAU) * Quat::from_rotation_x(tilt);
    let turn = Vec3::new(part(0.71) - 0.5, part(0.29) - 0.5, part(0.53) - 0.5) * 3.0;
    (at, rot, turn)
}

/// How far one goes to the side while it falls from there, as a tilted one glides on the air.
fn glide(at: Vec3, rot: Quat, turn: Vec3, floor: f32) -> Vec3 {
    let mut alone = World::new(floor);
    alone.put(0, at, rot, Vec3::NEG_Y * FALLS, turn);
    let mut now = at;
    // It falls for little more than a second.
    for _ in 0..(4.0 / STEP) as usize {
        alone.step();
        now = alone.places().next().map_or(now, |p| p.1);
        if now.y < floor + HALF {
            break;
        }
    }
    (now - at).with_y(0.0)
}

/// How far along the ray it is met; 0 if the start is nearer to it than `touch`.
fn meets(b: &Body, from: Vec3, way: Vec3, touch: f32) -> Option<f32> {
    let inv = b.rot.inverse();
    let (o, d) = (inv * (from - b.pos), inv * way);
    // Seen from the side it is very thin.
    let half = Vec3::new(HALF, HALF, HALF_THICK + 0.002);
    if (o.abs() - half).max(Vec3::ZERO).length() < touch {
        return Some(0.0);
    }
    let (mut near, mut far) = (0.0f32, f32::INFINITY);
    for k in 0..3 {
        if d[k].abs() < 1e-6 {
            if o[k].abs() > half[k] {
                return None;
            }
            continue;
        }
        let (a, b) = ((-half[k] - o[k]) / d[k], (half[k] - o[k]) / d[k]);
        (near, far) = (near.max(a.min(b)), far.min(a.max(b)));
    }
    (near <= far).then_some(near)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    const HEAD: Pose = (Vec3::new(0.0, 1.6, 0.0), Quat::IDENTITY);

    struct Rig {
        r: Records,
        fake: tauon::fake::Fake,
        now: f64,
        hand: Pose,
    }

    impl Rig {
        fn new(albums: i64) -> Self {
            let fake = tauon::fake::start(albums);
            let mut r = Records::new();
            r.tauon = Some(tauon::fake::connect(&fake));
            r.gizmos = 1;
            let mut rig = Self { r, fake, now: 5.0, hand: (Vec3::new(0.3, 1.2, -0.2), Quat::IDENTITY) };
            rig.until(|r| matches!(r.link, Link::Here(_)));
            rig
        }

        fn frame(&mut self) {
            self.now += 1.0 / 90.0;
            self.r.frame(self.now, 1.0 / 90.0, [None, Some(self.hand)], Some(HEAD), 0.0);
        }

        /// Time goes on as fast as the threads can follow.
        fn until(&mut self, ready: impl Fn(&Records) -> bool) {
            let end = Instant::now() + Duration::from_secs(15);
            while !ready(&self.r) {
                assert!(Instant::now() < end, "it never came to that");
                self.frame();
                std::thread::sleep(Duration::from_micros(500));
            }
        }

        fn aim_at(&mut self, id: u32) -> Option<f32> {
            let to = self.r.all[&id].body.pos;
            self.hand.0 = to + Vec3::new(-0.2, 1.0, 0.3);
            self.hand.1 = Quat::from_rotation_arc(Vec3::NEG_Z, (to - self.hand.0).normalize());
            self.r.point(1, self.hand, 10.0)
        }

        fn lies(r: &Records) -> bool {
            r.waiting.is_empty() && r.drawing == 0 && !r.all.is_empty() && r.all.values().all(|r| r.body.holder().is_some() || r.body.pos.y < 0.25)
        }
    }

    #[test]
    fn the_pile_is_left_of_the_dashboard_wherever_the_user_looks() {
        let mut g = Rig::new(8);
        // The dashboard is to the user's right, and they look ahead.
        let turned = Quat::from_rotation_y(-std::f32::consts::FRAC_PI_2);
        let anchor = (HEAD.0 + turned * Vec3::new(0.0, 0.0, -1.2), turned);
        g.r.dashboard(Some(anchor), 1.6);
        g.r.place_pile();
        let pile = g.r.pile.unwrap();
        let seen = turned.inverse() * (pile - anchor.0);
        let edge = halcyon_layout::spec::MAIN_AREA_OFFSET + Vec3::new(-0.8, 0.0, 0.0);
        assert!((seen.x - (edge.x - OUT)).abs() < 1e-4 && (seen.z - (edge.z + NEARER)).abs() < 1e-4 && pile.y == 0.0, "{seen}");
        assert!((pile - HEAD.0).with_y(0.0).length() > CLEAR + SPREAD, "not on the user");
    }

    #[test]
    fn records_fall_and_are_taken_played_and_thrown() {
        let mut g = Rig::new(8);
        g.r.summon(5, None);
        assert!(g.r.shown().drawing);
        g.until(Rig::lies);
        assert_eq!(g.r.shown().there, 5);
        // In front of the user and to the left.
        assert!(g.r.all.values().all(|r| r.body.pos.x < -0.3 && r.body.pos.z < -0.2), "{:?}", g.r.all.values().map(|r| r.body.pos).collect::<Vec<_>>());

        let id = *g.r.all.keys().last().unwrap();
        assert!(g.aim_at(id).is_some());
        // Another one may lie on it.
        let id = g.r.aimed[1].unwrap();
        assert!(g.r.grip(1, g.hand) && g.r.owns_grip(1));
        (0..60).for_each(|_| g.frame());
        let held = &g.r.all[&id].body;
        assert!(held.pos.distance(g.hand.0 + g.hand.1 * HOLD) < 0.01);
        // The cover looks at the user, not away.
        assert!((held.rot * Vec3::Z).dot(g.hand.1 * Vec3::Z) > 0.8);
        assert!(!g.r.dismiss(0));

        let album = g.r.all[&id].album.clone();
        assert!(g.r.press_held(1) && !g.r.press_held(0));
        g.until(|r| matches!(&r.link, Link::Here(n) if n.playing && plays(n, &album)));
        assert!(g.fake.asked.try_iter().any(|p| p.starts_with("start/")));
        // Once more: a pause.
        g.r.press_held(1);
        g.until(|r| matches!(&r.link, Link::Here(n) if n.paused));

        for _ in 0..12 {
            g.hand.0.x += 0.03;
            g.frame();
        }
        let from = g.r.all[&id].body.pos;
        g.r.release(1);
        assert!(g.r.held(1).is_none() && !g.r.owns_grip(1));
        (0..40).for_each(|_| {
            g.frame();
            std::thread::sleep(Duration::from_millis(1));
        });
        assert!(g.r.all[&id].body.pos.x > from.x + 0.4, "it was thrown");
        g.until(Rig::lies);

        g.aim_at(id);
        assert!(g.r.dismiss(1));
        g.until(|r| r.all.len() == 4);
        assert!(g.r.take_changes().iter().any(|c| matches!(c, Change::Gone(_))));
        g.r.clear();
        g.until(|r| r.all.is_empty());
    }

    #[test]
    fn a_held_record_that_is_looked_at_shows_its_tracks() {
        let mut g = Rig::new(8);
        g.r.summon(3, None);
        g.until(Rig::lies);
        let id = *g.r.all.keys().last().unwrap();
        g.aim_at(id);
        let id = g.r.aimed[1].unwrap();
        assert!(g.r.grip(1, g.hand));
        // Low in the hand nothing opens.
        g.hand = (Vec3::new(0.2, 0.7, -0.2), Quat::IDENTITY);
        (0..120).for_each(|_| g.frame());
        assert!(g.r.tracks().is_none());
        // Before the eyes it does, after a moment.
        g.hand = (HEAD.0 + Vec3::new(0.0, -0.2, -0.35), Quat::IDENTITY);
        (0..30).for_each(|_| g.frame());
        assert!(g.r.tracks().is_none(), "not at once");
        g.until(|r| matches!(r.tracks(), Some((Tracks { songs: Songs::Here(_), .. }, _, a)) if a == 1.0));
        (0..30).for_each(|_| g.frame());
        let (view, (pos, rot), _) = g.r.tracks().unwrap();
        let sleeve = g.r.all[&id].body.pos;
        assert!(pos.x > sleeve.x + 0.2 && (rot * Vec3::Z).dot((HEAD.0 - pos).normalize()) > 0.8, "at the right, towards the eyes");
        assert!(view.songs.scrolls() && view.title == g.r.all[&id].album.title);

        // The other hand picks one; the one that holds it can't.
        let from = Vec3::new(-0.2, 1.3, -0.1);
        let aim = |on: On, first: usize| {
            let at = pos + rot * view.songs.center(first, on).extend(0.0);
            (from, Quat::from_rotation_arc(Vec3::NEG_Z, (at - from).normalize()))
        };
        let third = aim(On::Line(2), 0);
        assert!(g.r.point(1, third, 9.0).is_none() && !g.r.on_tracks(1) && !g.r.press(1));
        assert!(g.r.point(0, third, 9.0).is_some() && g.r.on_tracks(0) && !g.r.aims(0));
        assert!(g.r.press(0));
        let wanted = g.r.leaf.as_ref().unwrap().track(2).unwrap();
        assert_eq!(g.r.tracks().unwrap().0.waits, Some(wanted));
        g.until(|r| matches!(&r.link, Link::Here(n) if n.playing && n.track == wanted));
        g.frame();
        assert_eq!((g.r.tracks().unwrap().0.now, g.r.tracks().unwrap().0.waits), (Some((wanted, true)), None));
        // Once more: a pause.
        g.r.point(0, third, 9.0);
        assert!(g.r.press(0));
        g.until(|r| matches!(&r.link, Link::Here(n) if n.paused));

        // Its laser ends on the sleeve, and takes nothing there.
        let way = (sleeve - from).normalize();
        let d = g.r.point(0, (from, Quat::from_rotation_arc(Vec3::NEG_Z, way)), 9.0).unwrap();
        assert!((d - from.distance(sleeve)).abs() < 0.02 && !g.r.aims(0) && !g.r.on_tracks(0));

        // The stick and the strip scroll it, and it stays while the laser is on it.
        g.r.point(0, third, 9.0);
        g.frame();
        assert!(g.r.stick(0, (0.0, -1.0)) && !g.r.stick(1, (0.0, -1.0)));
        assert_eq!(g.r.leaf.as_ref().unwrap().first, 1);
        g.r.stick(0, (0.0, 0.0));
        let strip = aim(On::Strip(true), 0);
        for _ in 0..90 {
            g.r.point(0, strip, 9.0);
            g.frame();
        }
        assert_eq!(g.r.leaf.as_ref().unwrap().first, 2, "the end");

        // Looking away closes it, and letting go too.
        g.hand = (Vec3::new(0.3, 0.6, 0.3), Quat::IDENTITY);
        g.until(|r| r.tracks().is_none());
        g.hand = (HEAD.0 + Vec3::new(0.0, -0.2, -0.35), Quat::IDENTITY);
        g.until(|r| r.tracks().is_some());
        g.r.release(1);
        (0..20).for_each(|_| g.frame());
        assert!(g.r.leaf.is_none());
    }

    #[test]
    fn records_stand_in_rings_around_the_user() {
        let mut g = Rig::new(60);
        g.r.summon(45, None);
        g.until(Rig::lies);
        assert_eq!(g.r.shown().loose, 45);
        g.r.circle();
        assert_eq!(g.r.shown().loose, 0);
        (0..600).for_each(|_| g.frame());
        let all: Vec<&Record> = g.r.all.values().collect();
        assert!(all.iter().all(|r| r.body.pos.y > HEAD.0.y - 0.01 && (r.body.pos - HEAD.0).with_y(0.0).length() > 4.9));
        assert!(all.iter().any(|r| r.body.pos.z > 4.0), "also behind the user");
        // The first by name is straight ahead.
        let first = g.r.all.iter().min_by_key(|(_, r)| r.album.key()).map(|(id, _)| *id).unwrap();
        let place = g.r.all[&first].body.pos;
        assert!(place.x.abs() < 0.01 && place.z < -1.5, "{place}");

        // One is taken, and goes back when it is let go.
        g.hand = (Vec3::new(0.0, 1.2, 0.0), Quat::from_rotation_arc(Vec3::NEG_Z, (place - Vec3::new(0.0, 1.2, 0.0)).normalize()));
        assert!(g.r.point(1, g.hand, 10.0).is_some() && g.r.aimed[1] == Some(first) && g.r.grip(1, g.hand));
        (0..60).for_each(|_| g.frame());
        assert!(g.r.all[&first].body.pos.distance(place) > 0.5);
        g.r.release(1);
        (0..90).for_each(|_| g.frame());
        assert!(g.r.all[&first].body.pos.distance(place) < 0.001);

        // More come down meanwhile: then all go into the rings. Once more, and they fall.
        g.r.summon(3, None);
        g.until(|r| r.shown().loose == 3 && r.waiting.is_empty());
        g.r.circle();
        assert_eq!(g.r.shown().loose, 0);
        (0..600).for_each(|_| g.frame());
        g.r.circle();
        assert_eq!(g.r.shown().loose, 48);
        g.until(|r| r.all.values().all(|r| r.body.pos.y < 1.0));
    }

    #[test]
    fn an_album_comes_by_its_name() {
        let mut g = Rig::new(30);
        g.r.summon_album("Album 17 by Artist 17").unwrap();
        assert_eq!(g.r.answer(), "still looking");
        g.until(|r| r.asked.is_none());
        assert!(g.r.answer().starts_with("found: Album 17 by Artist 17"), "{}", g.r.answer());
        (0..200).for_each(|_| g.frame());
        // It waits within reach, its cover towards the user, and falls later.
        let r = g.r.all.values().next().unwrap();
        assert_eq!(r.album.title, "Album 17");
        assert!(r.body.pos.distance(HEAD.0) < 1.1 && r.body.pos.y > 1.3);
        assert!((r.body.rot * Vec3::Z).dot((HEAD.0 - r.body.pos).normalize()) > 0.9);
        g.now += WAITS;
        g.until(Rig::lies);
        g.r.summon_album("nothing of that kind").unwrap();
        g.until(|r| r.asked.is_none());
        assert!(g.r.answer().starts_with("no album like nothing"));
        assert_eq!(g.r.all.len(), 1);
        // Asked for again, the same record comes back.
        g.r.summon_album("Album 17 by Artist 17").unwrap();
        g.until(|r| r.asked.is_none());
        (0..200).for_each(|_| g.frame());
        let r = g.r.all.values().next().unwrap();
        assert!(g.r.all.len() == 1 && r.body.pos.y > 1.3 && r.waits.is_some(), "{}", r.body.pos);
    }

    #[test]
    fn stop_and_the_limit_hold() {
        let mut g = Rig::new(1300);
        g.r.summon(100, None);
        g.r.stop();
        assert!(!g.r.shown().drawing);
        g.until(|r| r.drawing == 0);
        assert!(g.r.waiting.is_empty() && g.r.all.is_empty());
        for _ in 0..13 {
            g.r.summon(100, None);
        }
        g.until(|r| r.waiting.is_empty() && r.drawing == 0 && r.all.len() >= MOST);
        // No more come, and none goes for another one.
        let all = g.r.there();
        assert!(g.r.all.len() == MOST && all.len() == MOST);
        g.r.summon(100, None);
        assert!(g.r.drawing == 0 && g.r.shown().problem.is_some());
        (0..200).for_each(|_| g.frame());
        assert!(g.r.there() == all && g.r.all.len() == MOST);
    }

    #[test]
    fn no_album_is_there_twice_and_when_all_are_none_comes() {
        let mut g = Rig::new(12);
        for _ in 0..4 {
            g.r.summon(5, None);
        }
        g.until(|r| r.drawing == 0 && r.waiting.is_empty());
        assert_eq!((g.r.all.len(), g.r.there().len()), (12, 12));
        g.r.summon(5, None);
        g.until(|r| r.shown().problem.is_some());
        assert!(g.r.waiting.is_empty() && g.r.all.len() == 12);
        // Dismissed ones can be summoned again.
        g.r.clear();
        g.until(|r| r.all.is_empty());
        g.r.summon(100, None);
        g.until(|r| r.all.len() == 12 && r.waiting.is_empty());
    }

    #[test]
    fn a_record_that_glides_still_comes_down_on_the_pile() {
        let (pile, user) = (Vec3::new(-1.3, 0.0, -1.0), HEAD.0);
        let (mut most, mut before) = (0.0f32, 0.0f32);
        let began = Instant::now();
        for n in 0..300 {
            let (at, rot, turn) = start(n, 5, pile, user);
            let from = at - glide(at, rot, turn, 0.0);
            most = most.max((from + glide(from, rot, turn, 0.0) - at).with_y(0.0).length());
            before = before.max(glide(at, rot, turn, 0.0).length());
        }
        println!("{before:.2} m to the side, {most:.4} m left, {:.3} ms each", began.elapsed().as_secs_f64() * 1e3 / 900.0);
        assert!(before > 0.5 && most < 0.01, "{before} {most}");
    }

    #[test]
    fn they_come_as_fast_to_the_last_one() {
        let mut g = Rig::new(400);
        g.r.summon(400, None);
        g.until(|r| !r.waiting.is_empty());
        let mut left = Vec::new();
        while !g.r.waiting.is_empty() {
            left.push(g.r.waiting.len());
            g.frame();
        }
        // The last hundred take a quarter of the time.
        let last = left.iter().filter(|n| **n <= 100).count() as f32 / left.len() as f32;
        assert!((0.23..0.27).contains(&last), "{last}");
        g.frame();
        assert_eq!(g.r.most, 0);
    }

    #[test]
    fn many_come_faster_and_stay_clear_of_the_user() {
        let time = |n: usize| n as f64 * pause(n);
        assert!((time(100) - 9.0).abs() < 0.1);
        assert!(time(500) < 10.0 && time(1000) < 13.0, "{} {}", time(500), time(1000));
        let (pile, user) = (Vec3::new(1.35, 0.0, -1.25), HEAD.0);
        for there in [1, 100, 1000] {
            for n in 0..500 {
                let (at, rot, _) = start(n, there, pile, user);
                assert!((at - user).with_y(0.0).length() > CLEAR - 0.01 && rot.is_normalized());
            }
        }
    }

    #[test]
    fn a_ray_meets_a_record() {
        let b = Body::new(Vec3::new(0.0, 0.0, -1.0), Quat::IDENTITY, Vec2::splat(HALF), State::Resting);
        let d = meets(&b, Vec3::ZERO, Vec3::NEG_Z, TOUCH).unwrap();
        assert!((d - 1.0).abs() < 0.01);
        assert!(meets(&b, Vec3::ZERO, Vec3::X, TOUCH).is_none() && meets(&b, Vec3::new(0.3, 0.0, 0.0), Vec3::NEG_Z, TOUCH).is_none());
        assert_eq!(meets(&b, Vec3::new(0.0, 0.0, -0.96), Vec3::X, TOUCH), Some(0.0));
        assert_eq!(meets(&b, Vec3::new(0.0, 0.0, -0.96), Vec3::X, 0.0), None);
    }
}
