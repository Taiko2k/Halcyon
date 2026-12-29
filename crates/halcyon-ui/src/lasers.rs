//! Two lasers on one panel, which has one highlight: whose turn it is.

use halcyon_proto::{Hand, PointerKind};

/// The laser that last came to something new has the panel. One that rests doesn't take it back,
/// and nobody takes it while the other holds a button down. `K` tells what is under a laser.
#[derive(Clone, Copy, Debug)]
pub struct Lasers<K> {
    /// None: not on the panel, or what was there has gone.
    at: [Option<Option<K>>; 2],
    holder: Option<Hand>,
    presser: Option<Hand>,
}

impl<K> Default for Lasers<K> {
    fn default() -> Self {
        Self { at: [None, None], holder: None, presser: None }
    }
}

impl<K: Copy + PartialEq> Lasers<K> {
    /// Whether the panel should act on this. `hit`: what is there; `pressed`: something is held down.
    pub fn admit(&mut self, hand: Hand, kind: PointerKind, hit: Option<K>, pressed: bool) -> bool {
        let h = hand as usize;
        let busy = pressed && self.presser.is_some_and(|p| p != hand);
        match kind {
            PointerKind::Enter | PointerKind::Move => {
                let before = self.at[h].replace(hit);
                let new = hit.is_some() && (kind == PointerKind::Enter || before.is_some_and(|b| b != hit));
                let free = self.holder.is_none_or(|o| o == hand || (hit.is_some() && self.at[o as usize] == Some(None)));
                if busy || !(new || free) {
                    return false;
                }
                self.holder = Some(hand);
                true
            }
            PointerKind::Leave => {
                self.at[h] = None;
                let mine = self.holder.is_none_or(|o| o == hand);
                if mine {
                    self.holder = None;
                }
                mine
            }
            PointerKind::Down(_) if !busy => {
                self.at[h] = Some(hit);
                (self.holder, self.presser) = (Some(hand), Some(hand));
                true
            }
            PointerKind::Down(_) | PointerKind::Up(_) => !busy,
            _ => true,
        }
    }

    /// Nobody has the panel, as when it hides.
    pub fn free(&mut self) {
        self.holder = None;
    }

    /// `k` is gone: what comes in its place is nothing new.
    pub fn gone(&mut self, k: K) {
        for at in &mut self.at {
            if *at == Some(Some(k)) {
                *at = None;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use Hand::{Left, Right};
    use PointerKind::{Down, Enter, Leave, Move, Up};
    use halcyon_proto::Button::Primary;

    #[test]
    fn two_resting_lasers_do_not_take_turns() {
        let mut l = Lasers::default();
        assert!(l.admit(Left, Enter, Some(1), false));
        assert!(l.admit(Right, Enter, Some(2), false), "it came last");
        for _ in 0..5 {
            assert!(!l.admit(Left, Move, Some(1), false));
            assert!(l.admit(Right, Move, Some(2), false));
        }
        assert!(l.admit(Left, Move, Some(3), false), "it moved on to another");
        assert!(!l.admit(Right, Move, Some(2), false));
        // Rebuilt under both: no change of turns.
        l.gone(3);
        l.gone(2);
        assert!(!l.admit(Right, Move, Some(7), false));
        assert!(l.admit(Left, Move, Some(8), false));
        // On nothing, or gone, it leaves the other its turn.
        assert!(l.admit(Left, Move, None, false));
        assert!(l.admit(Right, Move, Some(7), false));
        assert!(!l.admit(Left, Move, None, false));
        assert!(!l.admit(Left, Leave, None, false) && l.admit(Right, Leave, None, false));
        assert!(l.admit(Left, Move, None, false));
    }

    #[test]
    fn a_press_is_not_interrupted() {
        let mut l = Lasers::default();
        assert!(l.admit(Left, Enter, Some(1), false) && l.admit(Left, Down(Primary), Some(1), false));
        for kind in [Enter, Move, Down(Primary), Up(Primary)] {
            assert!(!l.admit(Right, kind, Some(2), true), "{kind:?}");
        }
        assert!(l.admit(Left, Leave, None, true) && !l.admit(Right, Move, Some(3), true));
        assert!(l.admit(Left, Up(Primary), Some(1), true));
        assert!(l.admit(Right, Down(Primary), Some(2), false), "a press always takes it");
        assert!(!l.admit(Left, Move, Some(1), true));
    }
}
