//! The Tauon gizmo: it shows what Tauon Music Box plays and summons records ([`crate::records`]).

use super::gizmo::{self, Design, InputDesign, Takes};
use super::menu::Choice;
use super::object::Node;
use super::look::records::Press;
use super::{Feel, Files, Stuff};
use crate::records::Shown;
use crate::records::tauon::{Key, Link};

pub const ID: &str = "halcyon.tauon";
/// The choice that is no playlist. Tauon's ids are letters and digits.
const ALL: &str = "all-playlists";

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Player {
    pub shown: Shown,
    /// The cover of what plays, by its image id.
    pub cover: Option<String>,
    /// The name of the one that records come from; none: all.
    pub playlist: Option<String>,
}

pub struct Maker;

impl gizmo::Maker for Maker {
    fn designs(&self) -> Vec<Design> {
        let from = InputDesign { id: "playlist".into(), label: "Summon from".into(), takes: Takes::Choice, kinds: Vec::new(), extensions: Vec::new(), empty: None, moves: false };
        vec![Design { id: ID.into(), label: "Tauon records".into(), icon: "file:records".into(), inputs: vec![from], output: false, run: None, menu: Vec::new() }]
    }

    fn ask(&mut self, _: gizmo::Ask) {}

    fn poll(&mut self) -> Option<gizmo::Say> {
        None
    }
}

fn name(of: &str) -> String {
    if of.trim().is_empty() { "Untitled".into() } else { of.trim().into() }
}

impl Files {
    /// Once per frame: the gizmos show how it is.
    pub(super) fn run_players(&mut self) {
        let count = self.objects.values().filter(|o| o.body.real() && o.player().is_some()).count();
        self.records.gizmos(count);
        if let Some(new) = self.records.take_art()
            && let Some(old) = std::mem::replace(&mut self.record_cover, new.map(|p| self.icons.add_picture(p)))
        {
            self.icons.drop_cover(&old);
        }
        if count == 0 {
            return;
        }
        let base = Player { shown: self.records.shown(), cover: self.record_cover.clone(), playlist: None };
        let lists = self.records.playlists();
        for o in self.objects.values_mut() {
            let Stuff::Gizmo(g) = &mut o.stuff else { continue };
            if g.player.is_none() {
                continue;
            }
            let from = &mut g.inputs[0];
            if from.choices.len() != lists.len() + 1 || !from.choices[1..].iter().zip(lists).all(|(c, l)| c.id == l.0 && c.label == name(&l.1)) {
                let all = Choice { id: ALL.into(), label: "All playlists".into() };
                from.choices = std::iter::once(all).chain(lists.iter().map(|(id, n)| Choice { id: id.clone(), label: name(n) })).collect();
            }
            // One that was closed in Tauon can't be chosen any more. Until they are known it stays.
            if from.chosen.is_none() || !lists.is_empty() && !from.choices.iter().any(|c| Some(&c.id) == from.chosen.as_ref()) {
                from.chosen = Some(ALL.into());
            }
            let playlist = from.chosen.as_ref().filter(|c| *c != ALL).map(|_| from.short());
            let new = Player { playlist, ..base.clone() };
            if let Some(p) = g.player.as_deref_mut().filter(|p| **p != new) {
                let resized = p.size() != new.size();
                *p = new;
                if resized {
                    o.reshape();
                }
            }
        }
    }

    /// One of its buttons. False: it is no such gizmo.
    pub(super) fn press_player_gizmo(&mut self, hand: usize, id: u32, i: usize) -> bool {
        let Some((g, player)) = self.gizmo(id).and_then(|g| Some((&*g, g.player.as_ref()?))) else { return false };
        let from = g.inputs[0].chosen.clone().filter(|c| c != ALL);
        let (link, stops) = (player.shown.link.clone(), player.stops());
        let Some(press) = Press::from_button(i) else { return true };
        match (press, &link) {
            (Press::Open, Link::Silent(Some(app))) => self.records.open = Some(app.clone()),
            (Press::Toggle, Link::Here(n)) => self.records.key(if n.playing { Key::Pause } else { Key::Play }),
            (Press::Back, Link::Here(_)) => self.records.key(Key::Back),
            (Press::Next, Link::Here(_)) => self.records.key(Key::Next),
            (Press::Seek(p), Link::Here(n)) => self.records.seek(n.length * f32::from(p) / 100.0),
            (Press::Summon(n), Link::Here(_)) => self.records.summon(n, from),
            (Press::Playlist, Link::Here(_)) if self.menu.as_ref().is_some_and(|(of, m)| *of == id && m.alone == Some(0)) => self.close_menu(),
            (Press::Playlist, Link::Here(_)) => {
                self.click_node(hand, id, Node::Input(0));
                return true;
            },
            (Press::Clear, Link::Here(_)) if stops => self.records.stop(),
            (Press::Clear, Link::Here(_)) => self.records.clear(),
            _ => {
                self.feel.push(Feel::Refuse(hand));
                return true;
            }
        }
        self.feel.push(Feel::Click(hand));
        true
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::Rig;
    use super::*;
    use glam::{Quat, Vec3};
    use serde_json::json;

    fn rig() -> Rig {
        let mut r = Rig::new();
        r.files.add_maker(Box::new(Maker));
        r
    }

    #[test]
    fn it_is_offered_with_its_own_setting_only() {
        let mut r = rig();
        r.files.experimental = true;
        assert!(!r.files.drawer().contains(ID));
        (r.files.experimental, r.files.tauon) = (false, true);
        assert!(r.files.drawer().contains(ID));
    }

    #[test]
    fn it_summons_and_records_go_through_the_hands_of_all_objects() {
        let fake = crate::records::tauon::fake::start(20);
        let mut r = rig();
        r.files.tauon = true;
        r.files.records.connect_to(&fake);
        let id = r.taken(ID, Vec3::new(0.0, 1.2, -1.0));
        let head = Some((Vec3::new(0.0, 1.6, 0.0), Quat::IDENTITY));
        let mut now = 100.0;
        let mut until = |r: &mut Rig, ready: &dyn Fn(&Files) -> bool| {
            let end = std::time::Instant::now() + std::time::Duration::from_secs(15);
            while !ready(&r.files) {
                assert!(std::time::Instant::now() < end, "it never came to that");
                now += 1.0 / 90.0;
                r.files.records.frame(now, 1.0 / 90.0, [None; 2], head, 0.0);
                r.run(&[], 1);
                std::thread::sleep(std::time::Duration::from_micros(500));
            }
        };
        until(&mut r, &|f| matches!(f.objects[&id].player().unwrap().shown.link, Link::Here(_)));
        until(&mut r, &|f| if let Stuff::Gizmo(g) = &f.objects[&id].stuff { g.inputs[0].choices.len() == 3 } else { false });
        // The list opens and closes with its button, and what is chosen there shows.
        r.files.press_player_gizmo(1, id, Press::Playlist.button());
        assert_eq!(r.files.menu.as_ref().and_then(|m| m.1.alone), Some(0));
        r.files.press_player_gizmo(1, id, Press::Playlist.button());
        assert!(r.files.menu.is_none());
        r.files.agent_call("set", &json!({ "id": id, "what": "playlist", "value": "22" }), head).unwrap();
        until(&mut r, &|f| f.objects[&id].player().unwrap().playlist.as_deref() == Some("Two"));
        assert!(r.files.objects[&id].body.ports().is_empty(), "it has no nodes");
        assert!(r.files.press_player_gizmo(1, id, Press::Summon(5).button()));
        until(&mut r, &|f| f.objects[&id].player().unwrap().shown.there == 5);
        // The agent asks for one by its name, with the tools it has for all gizmos.
        assert!(r.files.agent_call("set", &json!({ "id": id, "what": "album", "value": "" }), head).is_err());
        r.files.agent_call("set", &json!({ "id": id, "what": "album", "value": "Album 7 by Artist 7" }), head).unwrap();
        until(&mut r, &|f| f.records.answer().starts_with("found: Album 7"));
        let told = r.files.agent_call("describe", &json!({ "id": id }), head).unwrap();
        assert!(told.contains("found: Album 7") && told.contains("Summon a record"), "{told}");
        // A record is aimed at, gripped, and let go like anything else.
        let to = r.files.records.aim_point(5).unwrap();
        let from = to + Vec3::new(0.1, 0.0, 0.5);
        let at = (from, Quat::from_rotation_arc(Vec3::NEG_Z, (to - from).normalize()));
        assert!(r.files.point(1, at, 5.0).is_some_and(|p| (0.3..0.7).contains(&p.distance)));
        assert!(r.files.grip_down(1, Some(at)));
        assert!(r.files.holding(1) && r.files.owns_grip(1) && r.files.carries(1) && !r.files.holding(0));
        r.files.grip_up(1);
        assert!(!r.files.holding(1) && !r.files.owns_grip(1));
        assert!(r.files.press_player_gizmo(1, id, Press::Clear.button()));
        until(&mut r, &|f| f.objects[&id].player().unwrap().shown.there == 0);
    }
}
