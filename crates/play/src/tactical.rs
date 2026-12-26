//! The tactical style's orders: a pause, and a line of actions that are used
//! one after another. SWTOR has neither, so the style is opt-in.
//!
//! The line only decides *when* an action is asked for. Each one still ends
//! in the same `Intent::Use` a key press makes, so costs, cooldowns and
//! damage stay the game's own (`sim::tactical` judges the next action).

use crate::Aim;
use crate::queue::Press;

/// How many actions can wait at once.
pub const CAPACITY: usize = 6;

/// One waiting action, and what it was aimed at when it was lined up.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Order {
    pub press: Press,
    pub aim: Aim,
}

/// The waiting actions, first to last. The filled places always come first.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Orders {
    slots: [Option<Order>; CAPACITY],
    /// Since when the first action has been held up by something that may
    /// never end, in sim time.
    stuck_since: Option<u64>,
}

impl Orders {
    pub fn len(&self) -> usize {
        self.iter().count()
    }

    pub fn is_empty(&self) -> bool {
        self.slots[0].is_none()
    }

    pub fn is_full(&self) -> bool {
        self.slots[CAPACITY - 1].is_some()
    }

    pub fn iter(&self) -> impl Iterator<Item = Order> + '_ {
        self.slots.iter().flatten().copied()
    }

    pub fn first(&self) -> Option<Order> {
        self.slots[0]
    }

    /// Adds an action at the end. `false` when the line is full.
    pub fn push(&mut self, order: Order) -> bool {
        let Some(free) = self.slots.iter_mut().find(|s| s.is_none()) else {
            return false;
        };
        *free = Some(order);
        true
    }

    /// Takes out the action at `at`; those behind it move up.
    pub fn remove(&mut self, at: usize) -> Option<Order> {
        let taken = self.slots.get_mut(at)?.take()?;
        self.slots[at..].rotate_left(1);
        if at == 0 {
            self.stuck_since = None;
        }
        Some(taken)
    }

    /// Cancels the action lined up last.
    pub fn remove_last(&mut self) -> Option<Order> {
        self.remove(self.len().checked_sub(1)?)
    }

    /// Moves the action at `from` to `to`, keeping the others in order.
    /// `false`, and no change, when either place is empty.
    pub fn move_to(&mut self, from: usize, to: usize) -> bool {
        let len = self.len();
        if from >= len || to >= len {
            return false;
        }
        if from < to {
            self.slots[from..=to].rotate_left(1);
        } else {
            self.slots[to..=from].rotate_right(1);
        }
        if from != to && (from == 0 || to == 0) {
            self.stuck_since = None;
        }
        true
    }

    pub fn clear(&mut self) {
        *self = Orders::default();
    }

    /// Notes that the first action is held up at `now`, and says for how
    /// long it has been.
    pub fn stuck_for(&mut self, now: u64) -> u64 {
        now.saturating_sub(*self.stuck_since.get_or_insert(now))
    }
}

/// One player's tactical state.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Tactical {
    /// The sim is not stepped while this is set.
    pub paused: bool,
    pub orders: Orders,
}

impl Tactical {
    /// Back to running with nothing lined up (a new area, a defeat, another
    /// combat style).
    pub fn reset(&mut self) {
        *self = Tactical::default();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::AbilityId;

    fn order(n: u64) -> Order {
        Order {
            press: Press::Ability(AbilityId(n)),
            aim: Aim::None,
        }
    }

    fn line(ns: &[u64]) -> Orders {
        let mut q = Orders::default();
        for n in ns {
            assert!(q.push(order(*n)));
        }
        q
    }

    fn ids(q: &Orders) -> Vec<u64> {
        q.iter()
            .map(|o| match o.press {
                Press::Ability(a) => a.0,
                Press::Rotation => 0,
            })
            .collect()
    }

    #[test]
    fn a_full_line_takes_no_more() {
        let mut q = line(&[1, 2, 3, 4, 5, 6]);
        assert!(q.is_full());
        assert!(!q.push(order(7)));
        assert_eq!(ids(&q), [1, 2, 3, 4, 5, 6]);
    }

    #[test]
    fn cancelling_closes_the_gap() {
        let mut q = line(&[1, 2, 3]);
        assert_eq!(q.remove(1), Some(order(2)));
        assert_eq!(ids(&q), [1, 3]);
        assert_eq!(q.remove_last(), Some(order(3)));
        assert_eq!(q.remove(5), None);
        assert_eq!(q.remove(1), None);
        assert_eq!(ids(&q), [1]);
        q.clear();
        assert!(q.is_empty());
        assert_eq!(q.remove_last(), None);
    }

    #[test]
    fn moving_keeps_the_others_in_order() {
        let mut q = line(&[1, 2, 3, 4]);
        assert!(q.move_to(3, 0));
        assert_eq!(ids(&q), [4, 1, 2, 3]);
        assert!(q.move_to(0, 2));
        assert_eq!(ids(&q), [1, 2, 4, 3]);
        assert!(!q.move_to(0, 4), "nothing waits there");
        assert_eq!(ids(&q), [1, 2, 4, 3]);
    }

    #[test]
    fn a_new_first_action_starts_its_own_wait() {
        let mut q = line(&[1, 2, 3]);
        assert_eq!(q.stuck_for(1_000), 0);
        assert_eq!(q.stuck_for(3_000), 2_000);
        q.remove(2);
        assert_eq!(q.stuck_for(4_000), 3_000, "the first is still the first");
        q.move_to(1, 0);
        assert_eq!(q.stuck_for(5_000), 0);
        q.remove(0);
        assert_eq!(q.stuck_for(9_000), 0);
    }
}
