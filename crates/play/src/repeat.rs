//! Hold to keep attacking (Dragon Age: Inquisition's right trigger, a held
//! mouse button): while the button is held, the basic attack is used again
//! each time the sim says it can be, with no need to re-press.

#[derive(Debug, Default, Clone, Copy)]
pub struct Repeater {
    held: bool,
    /// Presses that ask for the next swing of an attack already going.
    swings: u8,
    /// Until when a click made before the attack could start is remembered,
    /// in ms.
    click_until: Option<u64>,
}

/// How many presses are kept while a swing is still going. An attack has
/// three swings, so two can wait behind the first.
const SWINGS_KEPT: u8 = 2;

impl Repeater {
    pub fn press(&mut self) {
        self.held = true;
    }
    pub fn release(&mut self) {
        self.held = false;
    }
    /// Whether the attack button is currently held down.
    pub fn is_held(&self) -> bool {
        self.held
    }
    /// A press while an attack still has swings left. It asks for one more.
    pub fn press_for_swing(&mut self) {
        self.held = true;
        self.swings = (self.swings + 1).min(SWINGS_KEPT);
    }
    /// Call each tick that the next swing could land. True means the player
    /// asked for it, with a press or by holding the button.
    pub fn take_swing(&mut self) -> bool {
        if self.swings > 0 {
            self.swings -= 1;
            return true;
        }
        self.held
    }
    /// Forgets the presses that asked for swings of an attack that is over.
    pub fn drop_swings(&mut self) {
        self.swings = 0;
    }
    /// Remembers a click for `window` ms, so that an attack which cannot start
    /// yet starts when it can.
    pub fn remember_click(&mut self, now: u64, window: u64) {
        self.click_until = Some(now + window);
    }
    /// Forgets a remembered click: its attack began, or something else did.
    pub fn forget_click(&mut self) {
        self.click_until = None;
    }
    /// Whether the player asks for an attack at `now`, by holding the button
    /// or with a click that is still remembered.
    pub fn wants_attack(&self, now: u64) -> bool {
        self.held || self.click_until.is_some_and(|until| now <= until)
    }
    /// Call each tick with whether the attack could start now. True means
    /// issue its `Intent::Use` this tick.
    pub fn tick(&mut self, ready: bool) -> bool {
        self.held && ready
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_press_asks_for_one_swing_and_holding_asks_for_all() {
        let mut r = Repeater::default();
        r.press_for_swing();
        r.release();
        assert!(r.take_swing());
        assert!(!r.take_swing(), "one press, one swing");
        for _ in 0..5 {
            r.press_for_swing();
        }
        r.release();
        assert!(r.take_swing() && r.take_swing() && !r.take_swing());
        r.press();
        assert!(r.take_swing() && r.take_swing() && r.take_swing());
        r.press_for_swing();
        r.release();
        r.drop_swings();
        assert!(!r.take_swing());
    }

    #[test]
    fn a_click_is_remembered_for_its_window() {
        let mut r = Repeater::default();
        r.press();
        r.remember_click(1_000, 500);
        r.release();
        assert!(r.wants_attack(1_500));
        assert!(!r.wants_attack(1_501));
        r.forget_click();
        assert!(!r.wants_attack(1_100));
    }

    #[test]
    fn repeats_only_while_held_and_ready() {
        let mut r = Repeater::default();
        assert!(!r.tick(true));
        r.press();
        assert!(r.tick(true));
        assert!(!r.tick(false), "waits out the swing");
        assert!(r.tick(true));
        r.release();
        assert!(!r.tick(true));
    }
}
