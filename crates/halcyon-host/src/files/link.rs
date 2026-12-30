//! A link object: the address of a web page, taken from a browser window. It is only in memory, and
//! goes to a window as text, or into a new tab of a browser.

use super::shown::plain;
use super::*;

/// Longest wait for a browser to open a new tab and take the link there, s.
pub(super) const TAB_S: f64 = 8.0;
const LONGEST_TITLE: usize = 300;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Link {
    pub address: String,
    /// Of the page, if it is known.
    pub title: Option<String>,
}

impl Link {
    pub fn new(address: String, title: Option<String>) -> Self {
        let title = title.map(|t| plain(&t.split_whitespace().collect::<Vec<_>>().join(" ")).chars().take(LONGEST_TITLE).collect()).filter(|t: &String| !t.is_empty());
        Self { address, title }
    }

    /// Without what every address begins with.
    fn short(&self) -> String {
        let rest = self.address.split_once("://").map_or(&self.address[..], |r| r.1);
        plain(rest.strip_prefix("www.").unwrap_or(rest).trim_end_matches('/'))
    }

    /// What it is called, and the line below that: the site always shows.
    pub fn lines(&self) -> (String, String) {
        let short = self.short();
        let (site, path) = short.split_at(short.find(['/', '?', '#']).unwrap_or(short.len()));
        match &self.title {
            Some(t) => (t.clone(), short),
            None => (site.into(), path.trim_start_matches('/').into()),
        }
    }
}

impl Files {
    /// A link comes out of a browser window at `from`, to the front of the user.
    pub fn new_link(&mut self, hand: usize, address: String, title: Option<String>, from: Vec3, head: Pose) -> u32 {
        // Not one in another.
        let free = |at: Vec3| self.objects.values().all(|o| {
            let there = if let State::Arriving { to } = o.body.state { to } else { o.body.pos };
            there.distance(at) > BESIDE_LINK
        });
        let spots = [0.0, 0.1, -0.1, 0.2, -0.2].map(|up| hands::front(head, 0.0) + Vec3::Y * up);
        let to = spots.into_iter().find(|at| free(*at)).unwrap_or(spots[0]);
        let id = self.bring(Stuff::Link(Link::new(address, title)), from, None);
        let body = &mut self.objects.get_mut(&id).unwrap().body;
        body.state = State::Arriving { to };
        body.rot = object::facing(to, head.0);
        self.feel.push(Feel::Click(hand));
        log::info!("[files] object {id} is a link");
        id
    }

    /// An address or a text that is to go on the clipboard, and the object it is of.
    pub fn take_copy(&mut self) -> Option<(u32, String)> {
        self.copies.take()
    }

    /// Whether that worked.
    pub fn copied(&mut self, id: u32, ok: bool) {
        let now = self.now;
        if let Some(o) = self.objects.get_mut(&id) {
            if !matches!(o.stuff, Stuff::Link(_)) {
                return self.text_copied(id, ok);
            }
            if ok { o.tell("Link copied", false, now, NOTE_S) } else { o.tell("It couldn't be copied. Log out and in once after an update", true, now, PROBLEM_S) }
        }
    }
}

/// Closer than this to another object, a new link goes to another height, m.
const BESIDE_LINK: f32 = 0.09;

#[cfg(test)]
mod tests {
    use super::super::tests::{HAND, Rig};
    use super::*;

    const ADDRESS: &str = "https://www.herbs.example/kitchen/thyme?from=tea";

    #[test]
    fn it_says_the_title_and_the_site() {
        let link = |a: &str, t: Option<&str>| Link::new(a.into(), t.map(Into::into)).lines();
        let both = |a: &str, b: &str| (a.to_string(), b.to_string());
        assert_eq!(link(ADDRESS, Some(" Thyme\n and tea ")), both("Thyme and tea", "herbs.example/kitchen/thyme?from=tea"));
        assert_eq!(link(ADDRESS, None), both("herbs.example", "kitchen/thyme?from=tea"));
        assert_eq!(link("http://herbs.example/", Some(" ")), both("herbs.example", ""));
        // Nothing in it turns the order of the letters around.
        assert!(!link("https://a.example/\u{202e}b", Some("c\u{202e}d")).0.contains('\u{202e}'));
    }

    #[test]
    fn it_comes_to_the_front_and_is_taken_like_other_objects() {
        let mut r = Rig::new();
        let head = (Vec3::new(0.0, 1.6, 0.0), Quat::IDENTITY);
        let from = Vec3::new(-0.9, 1.2, -1.5);
        let ids: Vec<u32> = (0..3).map(|_| r.files.new_link(1, ADDRESS.into(), None, from, head)).collect();
        assert_eq!(r.body(ids[0]).pos, from);
        r.run(&[], 120);
        for id in &ids {
            let b = r.body(*id);
            assert!(b.state == State::Resting && (0.6..0.9).contains(&b.pos.distance(head.0)), "{:?}", b.state);
            assert!(b.half.x > 2.5 * b.half.y && b.ports().is_empty(), "wide, and with no nodes");
        }
        assert!(r.body(ids[0]).pos.distance(r.body(ids[1]).pos) > 0.08 && r.body(ids[1]).pos.distance(r.body(ids[2]).pos) > 0.08);
        r.files.grip[1] = Some(ids[0]);
        assert!(r.files.grip_down(1, Some(HAND)) && r.files.dismiss(1));
        r.run(&[], 60);
        assert!(!r.files.objects.contains_key(&ids[0]), "put away without a question");
    }

    #[test]
    fn its_menu_copies_the_address() {
        let mut r = Rig::new();
        let id = r.files.new_link(1, ADDRESS.into(), Some("Thyme".into()), HAND.0, (Vec3::Y, Quat::IDENTITY));
        let items: Vec<String> = r.files.menu_items(id).into_iter().map(|i| i.label).collect();
        assert_eq!(items, ["Copy link", "Dismiss"]);
        assert_eq!(r.files.take_copy(), None);
        r.files.open_menu(1, id);
        r.files.menu_key(1, id, Key::Select);
        assert_eq!(r.files.take_copy(), Some((id, ADDRESS.into())));
        assert!(r.files.take_copy().is_none());
        for (ok, says) in [(true, "Link copied"), (false, "couldn't")] {
            r.files.copied(id, ok);
            assert!(r.note(id).unwrap().contains(says));
        }
    }
}
