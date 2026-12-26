//! Puts SWTOR's quickbars away while the ability selector is up: its cards
//! hold everything on them. The number keys go on working.

use std::time::{Duration, Instant};

use super::{Overlay, game_windows};

/// How long the selector must be gone before the quickbars come back, so they
/// do not flash up between two targets.
const LINGER: Duration = Duration::from_millis(750);

/// Whether the quickbars are away, and since when they need not be.
#[derive(Debug, Default)]
pub(super) struct Bars {
    hidden: bool,
    free_since: Option<Instant>,
}

impl Bars {
    /// The change to make now, if any: `true` hides them.
    fn tick(&mut self, replaced: bool, needed: bool, now: Instant) -> Option<bool> {
        let hide = if needed {
            false
        } else if replaced {
            self.free_since = None;
            true
        } else {
            let since = *self.free_since.get_or_insert(now);
            self.hidden && now.saturating_duration_since(since) < LINGER
        };
        (std::mem::replace(&mut self.hidden, hide) != hide).then_some(hide)
    }
}

/// Hides or shows the quickbars when that is due. An ability is dragged from
/// the Abilities window to a quickbar, and the Interface Editor moves them,
/// so both bring them back.
pub(super) fn sync(o: &mut Overlay) {
    let needed = o.layout_editor_open || game_windows::is_open(o, game_windows::Win::Abilities);
    let replaced = o.tactical_picker.is_some();
    if let Some(hide) = o.tactical_bars.tick(replaced, needed, Instant::now()) {
        o.thread.set_quickbars_hidden(hide);
        if !hide {
            // A bar that was off may have missed a change: fill them again.
            o.sent.bar.clear();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_bars_go_with_the_selector_and_come_back_after_it() {
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        let mut b = Bars::default();
        assert_eq!(b.tick(false, false, at(0)), None);
        assert_eq!(b.tick(true, false, at(10)), Some(true));
        assert_eq!(b.tick(false, false, at(20)), None);
        assert_eq!(b.tick(true, false, at(600)), None, "the next target");
        assert_eq!(b.tick(false, false, at(700)), None);
        assert_eq!(b.tick(false, false, at(1_400)), None);
        assert_eq!(b.tick(false, false, at(1_450)), Some(false));
        assert_eq!(b.tick(false, false, at(9_000)), None);
    }

    #[test]
    fn a_window_that_needs_the_bars_brings_them_back_at_once() {
        let now = Instant::now();
        let mut b = Bars::default();
        assert_eq!(b.tick(true, false, now), Some(true));
        assert_eq!(b.tick(true, true, now), Some(false));
        assert_eq!(b.tick(true, false, now), Some(true));
    }
}
