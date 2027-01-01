//! The interface's arrangement in each combat style.
//!
//! The player can choose an interface preset for each style, and the HUD
//! ([`flash_hud::StyleLayout`]) shows the one of the style being played. A
//! style without a choice uses the shared preset.
//!
//! The tactical style has two default presets, after KOTOR, for a player who
//! chose none for it: the player's frame in a lower corner, the round minimap
//! at the top left and the menu bar at the top right. The target's frame and
//! the first two quickbars go away, since the ability selector covers them. The
//! HUD lays them over the shared preset, which does not change. No other style
//! gets them.
//!
//! The ability wheel holds what is on the first two quickbars, so those go
//! away in every style while the wheel is on.

use flash_hud::StyleLayout;
use flash_hud::game::{OptionValue, ProfileOption};
use input::options::CombatStyle;

use super::{Overlay, game_windows};

/// What the tactical style's two default presets are called, by whether the
/// lower corners are swapped. SWTOR's Interface Editor lists the one in use,
/// and only in that style.
pub(super) const TACTICAL_DEFAULTS: [&str; 2] = ["Tactical Default", "Tactical Default Swapped"];

/// What the player chose for the tactical style's default presets.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Wanted {
    /// Keep the first two quickbars up.
    pub quickbars: bool,
    /// The player's frame is on the right, as in KOTOR 2.
    pub swapped: bool,
}

/// What the interface said of the preset it shows.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(super) struct Shown {
    /// It is one that the player chose for the style being played.
    pub own: bool,
    /// It has the first two quickbars switched off.
    pub main_bars_off: bool,
}

/// What the interface has to be told.
#[derive(Debug, Default, PartialEq)]
struct Told {
    overrides: Option<Vec<ProfileOption>>,
    style: Option<StyleLayout>,
}

/// What was asked for, and what the interface was last told.
#[derive(Debug, Default)]
pub(super) struct Layout {
    pub style: CombatStyle,
    /// The choices for the default presets, while the tactical style is on.
    pub wanted: Option<Wanted>,
    /// The ability wheel stands in for the first two quickbars.
    pub wheel: bool,
    pub shown: Shown,
    told_wheel: bool,
    /// The style, its choices and whether its default preset has the first two
    /// quickbars.
    told_style: Option<(CombatStyle, Option<Wanted>, bool)>,
    away: bool,
}

impl Layout {
    /// Whether the first two quickbars are away.
    pub(super) fn bars_away(&self) -> bool {
        self.away
    }

    /// The changes to make now. The Interface Editor needs the player's own
    /// layout, and abilities are dragged from the Abilities window to a
    /// quickbar. The HUD itself sees to it that the style's preset does not
    /// change while the editor is open.
    fn tick(&mut self, editing: bool, dragging: bool) -> Told {
        let mut told = Told::default();
        let wheel = self.wheel && !editing && !dragging;
        if wheel != self.told_wheel {
            self.told_wheel = wheel;
            told.overrides = Some(if wheel { bars_off() } else { Vec::new() });
        }
        let default_bars = self.wanted.is_none_or(|w| w.quickbars || dragging);
        let style = (self.style, self.wanted, default_bars);
        // The quickbars that the editor shows do not depend on which window is
        // open beside it.
        let wait = editing
            && self
                .told_style
                .is_some_and(|(s, w, _)| (s, w) == (self.style, self.wanted));
        if self.told_style != Some(style) && !wait {
            self.told_style = Some(style);
            told.style = Some(StyleLayout {
                key: self.style.key(),
                default_name: self
                    .wanted
                    .map_or("", |w| TACTICAL_DEFAULTS[usize::from(w.swapped)])
                    .to_string(),
                layout: self
                    .wanted
                    .map_or_else(Vec::new, |w| changes(w, !default_bars)),
            });
        }
        let preset_has_none = if self.shown.own {
            self.wanted.is_some() && self.shown.main_bars_off
        } else {
            !default_bars
        };
        self.away = !editing && (wheel || preset_has_none);
        told
    }
}

/// Takes over which style is played and what its arrangement depends on, and
/// tells the interface.
pub(super) fn follow(o: &mut Overlay, g: &viewer::Game) {
    o.tactical_layout.style = g.style;
    o.tactical_layout.wanted = (g.style == CombatStyle::Tactical).then_some(Wanted {
        quickbars: g.menu.gameplay.tactical_quickbars,
        swapped: g.menu.gameplay.tactical_swap_corners,
    });
    // Without a key for the wheel on the device in use, the quickbars are the only place that
    // shows the abilities.
    let device = match g.frame.last_device {
        input::Device::Gamepad => input::options::PAD,
        input::Device::KeyboardMouse => input::options::KEYBOARD,
    };
    let profile = g.mapper.profiles.get(device);
    o.tactical_layout.wheel = g.menu.gameplay.ability_wheel
        && profile.is_some_and(|p| p.has_action(input::Action::AbilityWheel));
    sync(o);
}

/// Tells the interface when something about the arrangement has changed.
pub(super) fn sync(o: &mut Overlay) {
    let dragging = game_windows::is_open(o, game_windows::Win::Abilities);
    let was_away = o.tactical_layout.bars_away();
    let told = o.tactical_layout.tick(o.layout_editor_open, dragging);
    if let Some(overrides) = told.overrides {
        o.thread.set_layout_overrides(overrides);
    }
    if let Some(style) = told.style {
        o.thread.set_style(style);
    }
    if was_away && !o.tactical_layout.bars_away() {
        // A bar that was off may have missed a change: fill them again.
        o.sent.bar.clear();
    }
}

fn bars_off() -> Vec<ProfileOption> {
    ["QuickBar1", "QuickBar2"]
        .map(|bar| ProfileOption {
            bucket: bar.into(),
            option: "enabled".into(),
            value: OptionValue::Bool(false),
        })
        .into()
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

/// What the tactical style's default preset changes on the shared one.
fn changes(w: Wanted, bars_away: bool) -> Vec<ProfileOption> {
    let mut out = if bars_away { bars_off() } else { Vec::new() };
    let mut set = |bucket: &str, option: &str, value| {
        out.push(ProfileOption {
            bucket: bucket.into(),
            option: option.into(),
            value,
        });
    };
    let on = OptionValue::Bool;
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

    fn tactical(wanted: Wanted) -> Layout {
        Layout {
            style: CombatStyle::Tactical,
            wanted: Some(wanted),
            ..Default::default()
        }
    }

    #[test]
    fn only_the_tactical_style_has_default_presets() {
        let mut l = Layout::default();
        for style in [CombatStyle::Classic, CombatStyle::Action] {
            l.style = style;
            let told = l.tick(false, false);
            let layout = told.style.expect("another style");
            assert_eq!(layout.key, style.name().to_lowercase());
            assert!(layout.layout.is_empty() && layout.default_name.is_empty());
            assert_eq!(told.overrides, None);
            assert_eq!(l.tick(false, false), Told::default(), "told once");
            assert!(!l.bars_away());
        }
        l.style = CombatStyle::Tactical;
        let mut names = Vec::new();
        for swapped in [false, true] {
            l.wanted = Some(Wanted { swapped, ..PLAIN });
            let layout = l.tick(false, false).style.expect("another preset");
            assert_eq!(layout.key, "tactical");
            assert!(!layout.layout.is_empty());
            assert!(l.bars_away());
            names.push(layout.default_name);
        }
        assert_eq!(names, TACTICAL_DEFAULTS);
        l.style = CombatStyle::Classic;
        l.wanted = None;
        let layout = l.tick(false, false).style.expect("another style");
        assert!(layout.layout.is_empty());
        assert!(!l.bars_away());
    }

    #[test]
    fn the_quickbars_stay_for_the_option_and_for_dragging() {
        let off = Some(OptionValue::Bool(false));
        let mut l = tactical(PLAIN);
        let told = l.tick(false, false).style.unwrap().layout;
        assert_eq!(value(&told, "QuickBar1", "enabled"), off);
        assert_eq!(value(&told, "QuickBar2", "enabled"), off);
        assert_eq!(value(&told, "QuickBar3", "enabled"), None);
        let told = l.tick(false, true).style.unwrap().layout;
        assert_eq!(value(&told, "QuickBar1", "enabled"), None);
        assert_eq!(value(&told, "TargetPortrait", "enabled"), off);
        assert!(!l.bars_away());
        l.wanted = Some(Wanted {
            quickbars: true,
            ..PLAIN
        });
        l.tick(false, false);
        assert!(!l.bars_away());
    }

    #[test]
    fn the_editor_has_all_bars_and_a_style_is_told_while_it_is_open() {
        let mut l = tactical(PLAIN);
        l.tick(false, false);
        assert!(l.bars_away());
        assert_eq!(l.tick(true, false), Told::default());
        assert!(!l.bars_away());
        assert_eq!(l.tick(true, true), Told::default(), "the Abilities window");
        // The HUD changes to it once the editor is closed.
        l.style = CombatStyle::Classic;
        l.wanted = None;
        assert_eq!(l.tick(true, false).style.unwrap().key, "classic");
    }

    #[test]
    fn a_preset_of_the_players_says_itself_which_quickbars_it_has() {
        let mut l = tactical(PLAIN);
        l.shown = Shown {
            own: true,
            main_bars_off: false,
        };
        l.tick(false, false);
        assert!(!l.bars_away());
        l.shown.main_bars_off = true;
        l.tick(false, false);
        assert!(l.bars_away());
        // The other styles go on as before.
        l.style = CombatStyle::Classic;
        l.wanted = None;
        l.tick(false, false);
        assert!(!l.bars_away());
    }

    #[test]
    fn the_wheel_takes_the_quickbars_away_in_every_style() {
        let mut l = Layout {
            wheel: true,
            ..Default::default()
        };
        assert_eq!(l.tick(false, false).overrides, Some(bars_off()));
        assert!(l.bars_away());
        // They are back for the Abilities window and the Interface Editor.
        assert_eq!(l.tick(false, true).overrides, Some(vec![]));
        assert!(!l.bars_away());
        assert!(l.tick(false, false).overrides.is_some());
        assert_eq!(l.tick(true, false).overrides, Some(vec![]));
        // The tactical style's own option does not keep them up.
        l.style = CombatStyle::Tactical;
        l.wanted = Some(Wanted {
            quickbars: true,
            ..PLAIN
        });
        assert!(l.tick(false, false).overrides.is_some());
        assert!(l.bars_away());
        l.wheel = false;
        assert!(l.tick(false, false).overrides.is_some());
        assert!(!l.bars_away());
    }

    #[test]
    fn the_utility_buttons_make_room_for_the_cards() {
        let up = |swapped| {
            let told = changes(Wanted { swapped, ..PLAIN }, true);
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
            let told = changes(Wanted { swapped, ..PLAIN }, true);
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
