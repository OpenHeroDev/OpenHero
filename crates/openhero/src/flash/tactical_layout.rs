//! Rearranges SWTOR's interface while the tactical style is on, after KOTOR:
//! the player's frame in a lower corner, the round minimap at the top left and
//! the menu bar at the top right. The target's frame and the first two
//! quickbars go away, since the ability selector covers them. The player's
//! own layout is not changed, and comes back with the other styles.
//!
//! The ability wheel holds what is on the first two quickbars, so those go
//! away in every style while the wheel is on.

use flash_hud::game::{OptionValue, ProfileOption};

use super::{Overlay, game_windows};

/// What the player chose for the style.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Wanted {
    /// Keep the first two quickbars up.
    pub quickbars: bool,
    /// The player's frame is on the right, as in KOTOR 2.
    pub swapped: bool,
}

/// What was asked for, and what the interface was last told.
#[derive(Debug, Default)]
pub(super) struct Layout {
    /// The tactical style's choices, while that style is on.
    pub wanted: Option<Wanted>,
    /// The ability wheel stands in for the first two quickbars.
    pub wheel: bool,
    told: Option<(Option<Wanted>, bool)>,
}

impl Layout {
    /// Whether the first two quickbars are away.
    pub(super) fn bars_away(&self) -> bool {
        self.told.is_some_and(|(_, away)| away)
    }

    /// The change to make now, if any. The Interface Editor needs the
    /// player's own layout, and abilities are dragged from the Abilities
    /// window to a quickbar.
    fn tick(&mut self, editing: bool, dragging: bool) -> Option<Vec<ProfileOption>> {
        let covered = self.wheel || self.wanted.is_some_and(|w| !w.quickbars);
        let away = covered && !dragging;
        let told = (!editing && (away || self.wanted.is_some())).then_some((self.wanted, away));
        if told == self.told {
            return None;
        }
        self.told = told;
        Some(told.map_or_else(Vec::new, |(w, away)| changes(w, away)))
    }
}

/// Tells the interface when something about the arrangement has changed.
pub(super) fn sync(o: &mut Overlay) {
    let dragging = game_windows::is_open(o, game_windows::Win::Abilities);
    let was_away = o.tactical_layout.bars_away();
    if let Some(changes) = o.tactical_layout.tick(o.layout_editor_open, dragging) {
        o.thread.set_layout_overrides(changes);
        if was_away && !o.tactical_layout.bars_away() {
            // A bar that was off may have missed a change: fill them again.
            o.sent.bar.clear();
        }
    }
}

/// How the interface counts a window's place (`docs/HUD.md`, "The profile,
/// read"): the corner of the screen its own same corner is measured from.
#[derive(Clone, Copy)]
enum Corner {
    TopLeft = 1,
    BottomLeft = 2,
    TopRight = 4,
    BottomRight = 5,
}

/// Windows' sizes in the interface's own units, on a 1920 by 1080 screen.
const FRAME: (f64, f64) = (444.0, 136.0);
const COMPANION: (f64, f64) = (395.0, 115.0);
const CAST_BAR: (f64, f64) = (262.0, 30.0);
/// One effect's icon, and the most rows of them left room for.
const EFFECT: f64 = 31.0;
const EFFECT_ROWS: f64 = 3.0;

const MARGIN: f64 = 16.0;
const GAP: f64 = 8.0;
/// The menu bar's height, which the mission tracker goes under.
const MENU_BAR: f64 = 44.0;
/// How far up the lower right corner is free: SWTOR's utility buttons are
/// under that. An estimate.
const OVER_BUTTONS: f64 = 64.0;

/// How far from the side the utility buttons' window goes over the cards. It
/// has 15 empty units at its right, which puts the last button over the cards'
/// own side.
const BUTTONS_SIDE: f64 = 9.0;

fn changes(w: Option<Wanted>, bars_away: bool) -> Vec<ProfileOption> {
    let mut out = Vec::new();
    let mut set = |bucket: &str, option: &str, value| {
        out.push(ProfileOption {
            bucket: bucket.into(),
            option: option.into(),
            value,
        });
    };
    let on = OptionValue::Bool;
    if bars_away {
        set("QuickBar1", "enabled", on(false));
        set("QuickBar2", "enabled", on(false));
    }
    // The rest belongs to the tactical style.
    let Some(w) = w else { return out };

    for bucket in [
        "TargetPortrait",
        "TargetCastbar",
        "TargetOfTarget",
        "TargetOfTargetCastbar",
        // The strip of actions stands here, and shows the same.
        "CombatState",
    ] {
        set(bucket, "enabled", on(false));
    }
    set("MiniMap", "enabled", on(true));

    let (corner, up) = if w.swapped {
        (Corner::BottomRight, OVER_BUTTONS)
    } else {
        (Corner::BottomLeft, MARGIN)
    };
    for tray in ["PlayerPositiveEffectTray", "PlayerNegativeEffectTray"] {
        // Away from the frame, towards the middle of the screen.
        set(tray, "TrayExpandsHorizontal", on(!w.swapped));
        set(tray, "TrayExpandsVertical", on(true));
    }

    // Each window's corner, and how far it is from the screen's sides.
    let beside = MARGIN + FRAME.0 + GAP;
    let companion = up + FRAME.1 + GAP;
    let places = [
        ("PlayerPortrait", corner, MARGIN, up),
        ("PlayerPositiveEffectTray", corner, beside, up),
        (
            "PlayerNegativeEffectTray",
            corner,
            beside,
            up + EFFECT * EFFECT_ROWS + GAP,
        ),
        ("Companion", corner, MARGIN, companion),
        (
            "CompanionCastbar",
            corner,
            MARGIN + (COMPANION.0 - CAST_BAR.0) * 0.5,
            companion + COMPANION.1 + GAP,
        ),
        ("MiniMap", Corner::TopLeft, GAP, GAP),
        ("MenuBar_v2", Corner::TopRight, GAP, 0.0),
        ("MissionTracker", Corner::TopRight, 1.0, MENU_BAR + GAP),
    ];
    // The selector's cards stand where the utility buttons are, so those go
    // over the cards. With the corners swapped they stay in their place.
    let buttons = (!w.swapped).then_some((
        "utilityBar",
        Corner::BottomRight,
        BUTTONS_SIDE,
        f64::from(super::tactical_picker::CORNER_REACH) + GAP,
    ));
    for (bucket, corner, x, y) in places.into_iter().chain(buttons) {
        // Counted rightwards and downwards.
        let x = match corner {
            Corner::TopLeft | Corner::BottomLeft => x,
            Corner::TopRight | Corner::BottomRight => -x,
        };
        let y = match corner {
            Corner::TopLeft | Corner::TopRight => y,
            Corner::BottomLeft | Corner::BottomRight => -y,
        };
        let number = OptionValue::Number;
        set(bucket, "anchorAlignment", number(f64::from(corner as u8)));
        set(bucket, "anchorXOffset", number(x));
        set(bucket, "anchorYOffset", number(y));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const PLAIN: Wanted = Wanted {
        quickbars: false,
        swapped: false,
    };

    fn value(of: &[ProfileOption], bucket: &str, option: &str) -> Option<OptionValue> {
        let mut found = of
            .iter()
            .filter(|o| o.bucket == bucket && o.option == option);
        let value = found.next().map(|o| o.value.clone());
        assert!(found.next().is_none(), "{bucket} {option} is set twice");
        value
    }

    #[test]
    fn the_layout_changes_with_the_style_and_comes_back_after_it() {
        let mut l = Layout::default();
        assert_eq!(l.tick(false, false), None, "another style");
        l.wanted = Some(PLAIN);
        assert!(!l.tick(false, false).unwrap().is_empty());
        assert!(l.bars_away());
        assert_eq!(l.tick(false, false), None, "told once");
        assert_eq!(l.tick(true, false), Some(vec![]), "the Interface Editor");
        assert!(!l.bars_away());
        assert!(l.tick(false, false).is_some());
        l.wanted = None;
        assert_eq!(l.tick(false, false), Some(vec![]));
    }

    #[test]
    fn the_quickbars_stay_for_the_option_and_for_dragging() {
        let off = Some(OptionValue::Bool(false));
        let mut l = Layout {
            wanted: Some(PLAIN),
            ..Default::default()
        };
        let told = l.tick(false, false).unwrap();
        assert_eq!(value(&told, "QuickBar1", "enabled"), off);
        assert_eq!(value(&told, "QuickBar2", "enabled"), off);
        assert_eq!(value(&told, "QuickBar3", "enabled"), None);
        let told = l.tick(false, true).unwrap();
        assert_eq!(value(&told, "QuickBar1", "enabled"), None);
        assert_eq!(value(&told, "TargetPortrait", "enabled"), off);
        l.wanted = Some(Wanted {
            quickbars: true,
            ..PLAIN
        });
        l.tick(false, false);
        assert!(!l.bars_away());
    }

    #[test]
    fn the_wheel_takes_the_quickbars_away_in_every_style() {
        let off = Some(OptionValue::Bool(false));
        let mut l = Layout {
            wheel: true,
            ..Default::default()
        };
        let told = l.tick(false, false).unwrap();
        assert_eq!(value(&told, "QuickBar1", "enabled"), off);
        assert_eq!(value(&told, "QuickBar2", "enabled"), off);
        assert_eq!(told.len(), 2, "nothing else moves");
        assert!(l.bars_away());
        // They are back for the Abilities window and the Interface Editor.
        assert_eq!(l.tick(false, true), Some(vec![]));
        assert!(!l.bars_away());
        assert!(l.tick(false, false).is_some());
        assert_eq!(l.tick(true, false), Some(vec![]));
        // The tactical style's own option does not keep them up.
        l.wanted = Some(Wanted {
            quickbars: true,
            ..PLAIN
        });
        assert!(l.tick(false, false).is_some());
        assert!(l.bars_away());
        l.wheel = false;
        assert!(l.tick(false, false).is_some());
        assert!(!l.bars_away());
    }

    #[test]
    fn the_utility_buttons_make_room_for_the_cards() {
        let up = |swapped| {
            let told = changes(Some(Wanted { swapped, ..PLAIN }), true);
            value(&told, "utilityBar", "anchorYOffset")
        };
        let Some(OptionValue::Number(y)) = up(false) else {
            panic!("not moved")
        };
        assert!(y < -f64::from(super::super::tactical_picker::CORNER_REACH));
        assert_eq!(up(true), None, "the cards are in the other corner");
    }

    #[test]
    fn the_players_frame_changes_corners() {
        let at = |swapped, option| {
            let told = changes(Some(Wanted { swapped, ..PLAIN }), true);
            match value(&told, "PlayerPortrait", option) {
                Some(OptionValue::Number(n)) => n,
                other => panic!("{other:?}"),
            }
        };
        assert_eq!(at(false, "anchorAlignment"), 2.0);
        assert_eq!(at(true, "anchorAlignment"), 5.0);
        assert!(at(false, "anchorXOffset") > 0.0 && at(true, "anchorXOffset") < 0.0);
        assert!(at(false, "anchorYOffset") < 0.0 && at(true, "anchorYOffset") < 0.0);
    }
}
