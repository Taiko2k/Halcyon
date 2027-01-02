//! What is on a record: whoever holds one and looks at it for a moment gets a list of its tracks
//! beside it, and picks one with the other hand's laser. The look is in `files/look/tracks.rs`.

use std::sync::Arc;

use glam::{Quat, Vec3};
use halcyon_records::HALF;

use super::tauon::Song;
use crate::files::look::tracks::{Line, On, SHOWN, Songs};

type Pose = (Vec3, Quat);

/// It opens after the record was looked at for so long, s; and sooner once it was open.
const DWELL: f32 = 0.4;
const AGAIN: f32 = 0.25;
/// From when on after the grip the record has arrived in the hand, s.
const ARRIVED: f64 = 0.25;
/// What counts as looking at it: how far away it is, m, how far from straight ahead, and how far
/// its cover is turned from the eyes, in degrees; how fast it moves, m/s, and turns, rad/s.
const NEAR: f32 = 0.25;
const FAR: f32 = 0.80;
const AHEAD: f32 = 25.0;
const TURNED: f32 = 40.0;
const MOVES: f32 = 0.35;
const TURNS: f32 = 1.2;
/// It closes after this time, s, beyond these, which are wider so that it doesn't flicker.
const LEAVES: f32 = 0.5;
const STAY_FAR: f32 = 0.95;
const STAY_AHEAD: f32 = 45.0;
const STAY_TURNED: f32 = 60.0;
/// It stays this long after a laser was on it, s.
const POINTED: f64 = 0.3;
/// Opening, closing, and closing because the record is let go, s.
const OPENS: f32 = 0.24;
const CLOSES: f32 = 0.18;
const DROPPED: f32 = 0.12;
/// Its hinge is so far from the sleeve's edge and in front of it, m, and how far it is turned
/// towards the eyes there, folded and open, rad.
const HINGE: (f32, f32) = (0.008, 0.004);
const FOLDED: f32 = 0.80;
const OPEN: f32 = 0.38;
/// The stick, and a laser that rests on a strip, scroll again after this time, s, and then this
/// often.
const REPEAT: [f64; 2] = [0.45, 0.13];
const EDGE_REST: f64 = 0.25;
const FLICK: [f32; 2] = [0.65, 0.35];
const PRESSED: f64 = 0.12;
const WAITS: f64 = 3.0;
const REFUSED: f64 = 2.5;

pub struct Leaf {
    pub record: u32,
    /// The hand that holds the record. None: it was let go, and this fades.
    pub hand: Option<usize>,
    pub songs: Songs,
    taken: f64,
    looked: f32,
    away: f32,
    was_open: bool,
    /// The sleeve in the frame before.
    last: Pose,
    /// Its back is what one looks at.
    back: bool,
    wanted: bool,
    /// 0 to 1.
    open: f32,
    pub first: usize,
    /// What the other hand's laser is on, now and in the frame before; and when it last was.
    pub on: Option<On>,
    before: Option<On>,
    pointed: f64,
    repeat: f64,
    stick: i8,
    pressed: f64,
    waits: Option<(i64, f64)>,
    refused: Option<(i64, f64)>,
}

/// Number, if the file has one: "3" or "3/12".
fn number(s: &Song) -> Option<u32> {
    let digits: String = s.number.trim().chars().take_while(char::is_ascii_digit).collect();
    digits.parse().ok().filter(|n| *n > 0)
}

/// The rows: with a line before each disc, if there are several.
pub fn lines(songs: &[Song], artist: &str) -> Vec<Line> {
    let numbers: Vec<Option<u32>> = songs.iter().map(number).collect();
    // Another one begins where the numbers do.
    let begins = |i: usize| i > 0 && numbers[i] == Some(1) && numbers[i - 1].is_some_and(|n| n > 1);
    let several = (0..songs.len()).any(begins);
    let mut disc = 1;
    let mut out = Vec::new();
    for (i, s) in songs.iter().enumerate() {
        disc += u32::from(begins(i));
        if several && (i == 0 || begins(i)) {
            out.push(Line::Disc(disc));
        }
        let differs = !s.artist.trim().is_empty() && s.artist.trim().to_lowercase() != artist.trim().to_lowercase();
        out.push(Line::Song {
            number: numbers[i].unwrap_or(i as u32 + 1).to_string(),
            title: if s.title.trim().is_empty() { "Untitled".into() } else { s.title.clone() },
            artist: differs.then(|| s.artist.clone()),
            length: s.length as u32,
            track: s.track,
        });
    }
    out
}

fn degrees(a: Vec3, b: Vec3) -> f32 {
    a.angle_between(b).to_degrees()
}

fn ease(t: f32) -> f32 {
    1.0 - (1.0 - t.clamp(0.0, 1.0)).powi(3)
}

impl Leaf {
    pub fn new(record: u32, hand: usize, sleeve: Pose, now: f64) -> Self {
        Self {
            record, hand: Some(hand), songs: Songs::Waiting, taken: now, looked: 0.0, away: 0.0, was_open: false, last: sleeve, back: false, wanted: false, open: 0.0,
            first: 0, on: None, before: None, pointed: f64::NEG_INFINITY, repeat: 0.0, stick: 0, pressed: f64::NEG_INFINITY, waits: None, refused: None,
        }
    }

    /// Something of it shows.
    pub fn shows(&self) -> bool {
        self.open > 0.0
    }

    pub fn gone(&self) -> bool {
        self.hand.is_none() && !self.shows()
    }

    /// Once per frame. `sleeve`: of the held record; `playing`: the track that plays. True: it opens
    /// now.
    pub fn step(&mut self, now: f64, dt: f32, sleeve: Option<Pose>, (eye, look): Pose, playing: Option<i64>) -> bool {
        (self.before, self.on) = (self.on, None);
        if self.before.is_some() {
            self.pointed = now;
        }
        self.waits.take_if(|w| now > w.1 || playing == Some(w.0));
        self.refused.take_if(|r| now > r.1);
        let Some(sleeve) = sleeve else {
            (self.hand, self.wanted) = (None, false);
            self.open = (self.open - dt / DROPPED).max(0.0);
            return false;
        };
        let (moved, turned) = (sleeve.0.distance(self.last.0), sleeve.1.angle_between(self.last.1));
        self.last = sleeve;
        let (to, ahead) = (sleeve.0 - eye, look * Vec3::NEG_Z);
        let cover = sleeve.1 * Vec3::Z;
        let back = cover.dot(to) > 0.0;
        let mut opens = false;
        if self.wanted {
            let facing = degrees(if self.back { -cover } else { cover }, -to);
            let aside = degrees(ahead, to).min(degrees(ahead, self.pose().0 - eye));
            let stays = to.length() < STAY_FAR && aside < STAY_AHEAD && facing < STAY_TURNED || now - self.pointed < POINTED;
            self.away = if stays { 0.0 } else { self.away + dt };
            if self.away > LEAVES {
                (self.wanted, self.looked) = (false, 0.0);
            }
        } else {
            let facing = degrees(if back { -cover } else { cover }, -to);
            let looks = now - self.taken > ARRIVED && (NEAR..FAR).contains(&to.length()) && degrees(ahead, to) < AHEAD && facing < TURNED
                && moved < MOVES * dt && turned < TURNS * dt;
            // One shaky frame doesn't start it anew.
            self.looked = (self.looked + if looks { dt } else { -2.0 * dt }).max(0.0);
            if looks && self.looked >= if self.was_open { AGAIN } else { DWELL } {
                (self.wanted, self.was_open, self.away, opens) = (true, true, 0.0, true);
                // While it still closes it stays on its side.
                if !self.shows() {
                    self.back = back;
                    self.show(playing);
                }
            }
        }
        self.open = (self.open + if self.wanted { dt / OPENS } else { -dt / CLOSES }).clamp(0.0, 1.0);
        opens
    }

    /// From the start, or from just above what plays.
    fn show(&mut self, playing: Option<i64>) {
        let Songs::Here(lines) = &self.songs else { return };
        let at = lines.iter().position(|l| matches!(l, Line::Song { track, .. } if Some(*track) == playing));
        self.first = at.map_or(0, |i| i.saturating_sub(1)).min(self.songs.last_first());
    }

    pub fn fill(&mut self, songs: Option<Vec<Line>>, playing: Option<i64>) {
        self.songs = songs.filter(|s| !s.is_empty()).map_or(Songs::Failed, |s| Songs::Here(Arc::new(s)));
        self.show(playing);
    }

    pub fn opacity(&self) -> f32 {
        ease(self.open * 1.5)
    }

    /// Its middle, and how it is turned: rigid with the sleeve, at the user's right of it, with the
    /// upper edges level.
    pub fn pose(&self) -> Pose {
        let size = self.songs.size_m();
        let rot = if self.back { self.last.1 * Quat::from_rotation_y(std::f32::consts::PI) } else { self.last.1 };
        let turn = Quat::from_rotation_y(-(FOLDED + (OPEN - FOLDED) * ease(self.open)));
        let middle = Vec3::new(HALF + HINGE.0, HALF - size.y * 0.5, HINGE.1) + turn * Vec3::X * size.x * 0.5;
        (self.last.0 + rot * middle, rot * turn)
    }

    /// The other hand's laser meets it: how far away, and what is there.
    pub fn meets(&self, hand: usize, at: Pose) -> Option<(f32, On)> {
        if !self.wanted || self.hand.is_none_or(|h| h == hand) {
            return None;
        }
        let (pos, rot) = self.pose();
        let inv = rot.inverse();
        let (o, d) = (inv * (at.0 - pos), inv * at.1 * Vec3::NEG_Z);
        let t = Some(-o.z / d.z).filter(|t| t.is_finite() && *t > 0.0)?;
        let on = self.songs.at(self.first, (o + d * t).truncate())?;
        // From behind it only ends there.
        Some((t, if o.z > 0.0 { on } else { On::Blank }))
    }

    /// That laser is on it, and nothing is nearer. True: on something new.
    pub fn point(&mut self, on: On, now: f64) -> bool {
        self.on = Some(on);
        if self.before != self.on {
            if matches!(on, On::Strip(_)) {
                self.repeat = now + EDGE_REST;
            }
            return matches!(on, On::Line(_) | On::Strip(_));
        }
        if let On::Strip(down) = on && self.stick == 0 && now >= self.repeat {
            self.repeat = now + REPEAT[1];
            return self.scroll(if down { 1 } else { -1 });
        }
        false
    }

    fn scroll(&mut self, by: isize) -> bool {
        let first = self.first.saturating_add_signed(by).min(self.songs.last_first());
        first != std::mem::replace(&mut self.first, first)
    }

    /// The thumbstick of the hand that points at it scrolls. None: it doesn't point at it.
    pub fn stick(&mut self, hand: usize, stick: (f32, f32), now: f64) -> Option<bool> {
        if self.before.is_none() || self.hand.is_none_or(|h| h == hand) {
            self.stick = 0;
            return None;
        }
        let was = self.stick;
        self.stick = match stick.1 {
            y if y.abs() >= FLICK[0] && y.abs() >= stick.0.abs() => y.signum() as i8,
            y if y.abs() < FLICK[1] => 0,
            _ => was,
        };
        let begins = self.stick != was;
        if self.stick == 0 || !begins && now < self.repeat {
            return Some(false);
        }
        self.repeat = now + REPEAT[usize::from(!begins)];
        let moved = self.scroll(-isize::from(self.stick));
        Some(moved)
    }

    /// The trigger on a strip: a page on, but for one row.
    pub fn page(&mut self, down: bool, now: f64) -> bool {
        self.repeat = now + REPEAT[0];
        let page = SHOWN as isize - 1;
        self.scroll(if down { page } else { -page })
    }

    /// The track of a row.
    pub fn track(&self, line: usize) -> Option<i64> {
        let Songs::Here(lines) = &self.songs else { return None };
        if let Some(Line::Song { track, .. }) = lines.get(line) { Some(*track) } else { None }
    }

    pub fn press(&mut self, now: f64) {
        self.pressed = now;
    }

    pub fn asked_for(&mut self, track: i64, now: f64) {
        (self.waits, self.refused) = (Some((track, now + WAITS)), None);
    }

    /// True: it shows that.
    pub fn refuse(&mut self, track: i64, now: f64) -> bool {
        if self.track_line(track).is_none() {
            return false;
        }
        (self.waits, self.refused) = (None, Some((track, now + REFUSED)));
        true
    }

    fn track_line(&self, track: i64) -> Option<usize> {
        let Songs::Here(lines) = &self.songs else { return None };
        lines.iter().position(|l| matches!(l, Line::Song { track: t, .. } if *t == track))
    }

    /// Whether it was pressed a moment ago, and the tracks that wait and that were refused.
    pub fn state(&self, now: f64) -> (bool, Option<i64>, Option<i64>) {
        (now - self.pressed < PRESSED, self.waits.map(|w| w.0), self.refused.map(|r| r.0))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn discs_numbers_and_other_artists() {
        let song = |n: &str, artist: &str| Song { title: "A".into(), artist: artist.into(), number: n.into(), ..Default::default() };
        let one = lines(&[song("1/2", "x"), song("2/2", "Y"), song("", "")], "X");
        let got: Vec<_> = one.iter().map(|l| if let Line::Song { number, artist, .. } = l { (number.as_str(), artist.as_deref()) } else { panic!() }).collect();
        assert_eq!(got, [("1", None), ("2", Some("Y")), ("3", None)]);
        let two = lines(&[song("1", ""), song("2", ""), song("1", ""), song("2", "")], "X");
        assert!(two.len() == 6 && two[0] == Line::Disc(1) && two[3] == Line::Disc(2));
        // All have the same number: that says nothing.
        assert_eq!(lines(&[song("1", ""), song("1", "")], "X").len(), 2);
    }
}
