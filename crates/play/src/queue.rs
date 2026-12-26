//! The ability queue: a press that comes just before the global cooldown
//! (or a cast) ends is held and used the moment it can be, instead of being
//! refused. Without it, pressing a beat early does nothing and the player
//! has to press again; with it, mashing the rotation button flows.
//!
//! Only one press waits at a time, and a newer press replaces it. A press
//! earlier than the window is dropped as before, so nothing fires long
//! after the player has moved on.

/// What a held press stands for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Press {
    /// A specific ability.
    Ability(crate::AbilityId),
    /// The one-button rotation: decided when it fires, not when pressed,
    /// so it uses what is best by then.
    Rotation,
    /// A bag item, by the bag's own number for it. Only the tactical style's
    /// line holds one.
    Item(u32),
}

#[derive(Debug, Clone, Copy)]
pub struct Queue {
    /// How long before the GCD ends a press is still held, in ms.
    pub window: u64,
    held: Option<(Press, u64)>,
}

impl Default for Queue {
    fn default() -> Self {
        Queue {
            window: 500,
            held: None,
        }
    }
}

impl Queue {
    /// A press at `now`, while busy until `busy_until` (the GCD's or a
    /// cast's end; `now` or earlier if free). Returns the press to use right
    /// away, or `None` if it was held or dropped.
    pub fn press(&mut self, p: Press, now: u64, busy_until: u64) -> Option<Press> {
        if busy_until <= now {
            self.held = None;
            return Some(p);
        }
        if busy_until - now <= self.window {
            self.held = Some((p, busy_until));
        }
        None
    }

    /// Each tick: the held press, once free. Dropped if it has waited well
    /// past when it should have fired (the use was refused, say).
    pub fn ready(&mut self, now: u64, busy_until: u64) -> Option<Press> {
        let (p, due) = self.held?;
        if now > due + self.window {
            self.held = None;
            return None;
        }
        if busy_until <= now {
            self.held = None;
            return Some(p);
        }
        None
    }

    pub fn held(&self) -> Option<Press> {
        self.held.map(|(p, _)| p)
    }

    /// Returns the specific ability currently queued, if any.
    pub fn queued_ability(&self) -> Option<crate::AbilityId> {
        match self.held {
            Some((Press::Ability(id), _)) => Some(id),
            _ => None,
        }
    }

    /// Sets the queue window in milliseconds (SWTOR supports 0..=1000 ms).
    pub fn set_window(&mut self, ms: u64) {
        self.window = ms.min(1_000);
    }

    /// Clears any held press.
    pub fn clear(&mut self) {
        self.held = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::AbilityId;

    #[test]
    fn a_press_just_early_waits_for_the_gcd() {
        let mut q = Queue::default();
        let a = Press::Ability(AbilityId(1));
        // Free: used at once.
        assert_eq!(q.press(a, 1_000, 900), Some(a));
        // 300 ms before the GCD ends: held, then fired when it ends.
        assert_eq!(q.press(Press::Rotation, 1_200, 1_500), None);
        assert_eq!(q.ready(1_400, 1_500), None);
        assert_eq!(q.ready(1_500, 1_500), Some(Press::Rotation));
        assert_eq!(q.held(), None);
    }

    #[test]
    fn too_early_is_dropped_and_newer_replaces() {
        let mut q = Queue::default();
        assert_eq!(q.press(Press::Rotation, 0, 1_500), None);
        assert_eq!(q.held(), None, "1.5 s early is outside the window");
        q.press(Press::Ability(AbilityId(1)), 1_200, 1_500);
        q.press(Press::Ability(AbilityId(2)), 1_300, 1_500);
        assert_eq!(q.ready(1_500, 1_500), Some(Press::Ability(AbilityId(2))));
    }

    #[test]
    fn a_stale_press_expires() {
        let mut q = Queue::default();
        q.press(Press::Rotation, 1_200, 1_500);
        // Something kept us busy long past the window (a long cast started).
        assert_eq!(q.ready(2_100, 3_000), None);
        assert_eq!(q.held(), None);
    }
}
