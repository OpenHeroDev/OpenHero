//! The tactical style's orders: a pause, and a line of actions that are used
//! one after another. SWTOR has neither, so the style is opt-in.
//!
//! The line only decides *when* an action is asked for. Each one still ends
//! in the same `Intent::Use` a key press makes, so costs, cooldowns and
//! damage stay the game's own (`sim::tactical` judges the next action).

use crate::queue::Press;
use crate::{Aim, EntityId};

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
    /// How near its user has come to its target on the way there, in cm.
    nearest: Option<i64>,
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
            self.nearest = None;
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
            self.nearest = None;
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

    /// Notes how far the first action's target is, in cm. Coming nearer
    /// starts the action's wait again, so a long way there does not end it,
    /// and a wall in between does.
    pub fn on_the_way(&mut self, distance: i64) {
        if self.nearest.is_none_or(|n| distance + 50 <= n) {
            self.nearest = Some(distance);
            self.stuck_since = None;
        }
    }

    /// Forgets how long the first action has been held up.
    pub fn unstick(&mut self) {
        self.stuck_since = None;
    }
}

/// How many cards there are to choose from: attacks and powers over the
/// target, then healing, items and toggles in the corner of the screen.
pub const CARDS: usize = 5;

/// How many of them, the first ones, stand over the target.
pub const TARGET_CARDS: usize = 2;

/// What a key or button asks of the selector.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pick {
    /// The card to the right (+1) or the left (-1).
    Card(i8),
    /// The chosen card's next (+1) or previous (-1) entry.
    Cycle(i8),
    /// Line up what the chosen card shows.
    Use,
}

/// The ability selector: which card is chosen, and what each one shows. What
/// a card can show is the caller's, since it changes with the character.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Picker {
    pub card: usize,
    shown: [Option<Press>; CARDS],
}

impl Picker {
    /// The place in `list` that `card` shows: the entry it was turned to, or
    /// the first when that one is no longer there.
    pub fn at(&self, card: usize, list: &[Press]) -> usize {
        self.shown[card]
            .and_then(|p| list.iter().position(|q| *q == p))
            .unwrap_or(0)
    }

    /// What `card` was turned to, whether or not it is still there.
    pub fn shown(&self, card: usize) -> Option<Press> {
        self.shown[card]
    }

    /// Turns a card to `press`.
    pub fn turn_to(&mut self, card: usize, press: Press) {
        self.shown[card] = Some(press);
    }

    /// Turns a card by some entries, round past either end.
    pub fn cycle(&mut self, card: usize, list: &[Press], by: i8) {
        if list.is_empty() {
            return;
        }
        let to = self.at(card, list) as isize + by as isize;
        self.shown[card] = Some(list[to.rem_euclid(list.len() as isize) as usize]);
    }

    /// Chooses the next card that has something to show, round past the ends.
    pub fn step(&mut self, by: i8, filled: [bool; CARDS]) {
        for n in 1..=CARDS as isize {
            let to = (self.card as isize + by.signum() as isize * n).rem_euclid(CARDS as isize);
            if filled[to as usize] {
                self.card = to as usize;
                return;
            }
        }
    }
}

/// The enemy the character goes on attacking with the basic attack while
/// nothing is lined up, as in KOTOR.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AutoAttack {
    pub foe: EntityId,
    /// The fight has begun, so the end of it ends this too.
    pub fought: bool,
    /// The basic attack has reached the enemy since the last ability used and
    /// the player's last own step, so the character follows them.
    pub follows: bool,
    /// Where the character last came some way while following, and when.
    pub since: Option<([i32; 3], u64)>,
}

/// One player's tactical state.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Tactical {
    /// The sim is not stepped while this is set.
    pub paused: bool,
    pub orders: Orders,
    /// Whom the basic attack goes on against while the line is empty.
    pub auto: Option<AutoAttack>,
    /// The way the character walks by itself, to reach the first action's
    /// target.
    pub walk: Option<(f32, f32)>,
    pub picker: Picker,
    /// Keys and buttons for the selector, for the interface to act on.
    pub picks: Vec<Pick>,
    /// Bag items whose turn has come, for the interface to use.
    pub items: Vec<u32>,
}

impl Tactical {
    /// Back to running with nothing lined up (a new area, a defeat, another
    /// combat style). The selector keeps what it shows.
    pub fn reset(&mut self) {
        *self = Tactical {
            picker: std::mem::take(&mut self.picker),
            ..Default::default()
        };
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
                Press::Rotation | Press::Item(_) => 0,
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

    #[test]
    fn coming_nearer_starts_the_wait_again() {
        let mut q = line(&[1, 2]);
        q.on_the_way(2_000);
        assert_eq!(q.stuck_for(1_000), 0);
        q.on_the_way(1_980);
        assert_eq!(q.stuck_for(4_000), 3_000, "hardly nearer");
        q.on_the_way(1_900);
        assert_eq!(q.stuck_for(5_000), 0);
        q.remove(0);
        q.stuck_for(6_000);
        q.on_the_way(9_000);
        assert_eq!(q.stuck_for(7_000), 0, "the next has its own way");
    }

    #[test]
    fn a_card_turns_round_and_keeps_its_entry_when_the_list_changes() {
        let list = [1, 2, 3].map(|n| Press::Ability(AbilityId(n)));
        let mut p = Picker::default();
        assert_eq!(p.at(0, &list), 0);
        p.cycle(0, &list, -1);
        assert_eq!(p.at(0, &list), 2);
        p.cycle(0, &list, 1);
        p.cycle(0, &list, 1);
        assert_eq!(p.at(0, &list), 1);
        assert_eq!(p.at(0, &list[1..]), 0, "the same entry, one place up");
        assert_eq!(p.at(0, &list[2..]), 0, "gone: the first instead");
        assert_eq!(p.at(1, &list), 0, "the other cards stay");
        p.cycle(0, &[], 1);
    }

    #[test]
    fn choosing_a_card_passes_over_empty_ones() {
        let mut p = Picker::default();
        p.step(1, [true, false, true, false, false]);
        assert_eq!(p.card, 2);
        p.step(1, [true, false, true, false, false]);
        assert_eq!(p.card, 0);
        p.step(-1, [true, true, false, false, false]);
        assert_eq!(p.card, 1);
        p.step(1, [false; CARDS]);
        assert_eq!(p.card, 1);
    }

    #[test]
    fn a_reset_keeps_what_the_selector_shows() {
        let list = [Press::Item(4), Press::Item(9)];
        let mut t = Tactical::default();
        t.picker.cycle(2, &list, 1);
        t.paused = true;
        t.orders.push(order(1));
        t.auto = Some(AutoAttack {
            foe: EntityId(2),
            fought: true,
            follows: true,
            since: None,
        });
        t.reset();
        assert!(!t.paused && t.orders.is_empty() && t.auto.is_none());
        assert_eq!(t.picker.at(2, &list), 1);
    }
}
