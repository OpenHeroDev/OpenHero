//! Places the five cast bars from the player's interface profile.
//!
//! The Interface Editor stays in Flash. `flash_hud` records every option it
//! gives the interface movie for these windows, and [`follow_profile`] applies
//! the same options here in the same order. A Bevy cast bar therefore follows
//! the shipped profile, a chosen or saved profile, the overrides of the
//! tactical combat style, and each edit in the Interface Editor as it is made.
//!
//! All positions are worked out in logical pixels, as the movie does it, and
//! nothing is rounded. [`HudScreen`] holds the rule that turns them into
//! pixels on the screen.

use bevy::ecs::system::SystemParam;
use bevy::prelude::*;
use flash_hud::{OptionValue, ProfileOption};

use super::WindowId;
use crate::flash::Overlay;

/// The windows this module places.
pub(crate) const CASTBARS: [WindowId; 5] = [
    WindowId::CompanionCastbar,
    WindowId::TargetCastbar,
    WindowId::TargetOfTargetCastbar,
    WindowId::FocusTargetCastbar,
    WindowId::PlayerCastbar,
];

/// The size of every cast bar window in SWTOR's interface units.
pub(crate) const CASTBAR_SIZE: (f64, f64) = (262.0, 30.0);

/// The profile's name for the options that belong to no window.
const GLOBAL_BUCKET: &str = "Global";

/// SWTOR's interface clamps a window's own scale to this range. It clamps no
/// other option of a cast bar.
const SCALE_RANGE: (f64, f64) = (0.25, 1.25);

/// The drawing order, from back to front. Each pair is a `GlobalZIndex` and a
/// `ZIndex`. Bevy orders the root nodes by the first number, and those with
/// the same first number by the second.
pub(crate) mod order {
    /// The nameplates. The Flash nameplates used the same place.
    pub(crate) const NAMEPLATES: (i32, i32) = (-3, 0);
    /// The floating combat text and the Interact key.
    pub(crate) const FLYING_TEXT: (i32, i32) = (-2, 0);
    /// The first of the four cast bars behind the Flash HUD. The others take
    /// the next three places.
    pub(crate) const CASTBARS: (i32, i32) = (-2, 1);
    /// The picture of the Flash HUD, with all of its windows.
    pub(crate) const FLASH_HUD: (i32, i32) = (-1, 0);
    /// The player's own cast bar. SWTOR keeps it above its other windows.
    /// OpenHero's own panels start at 0, so they still cover it.
    pub(crate) const PLAYER_CASTBAR: (i32, i32) = (-1, 1);
}

/// The place of a cast bar's root node in the drawing order. The four bars
/// behind the Flash HUD keep the order in which SWTOR loads them.
pub(crate) fn castbar_order(id: WindowId) -> (GlobalZIndex, ZIndex) {
    let (global, local) = match id {
        WindowId::PlayerCastbar => order::PLAYER_CASTBAR,
        _ => {
            let place = index(id).unwrap_or(0) as i32;
            (order::CASTBARS.0, order::CASTBARS.1 + place)
        }
    };
    (GlobalZIndex(global), ZIndex(local))
}

fn index(id: WindowId) -> Option<usize> {
    CASTBARS.iter().position(|w| *w == id)
}

/// The options of one cast bar window.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct WindowOptions {
    /// The point of the screen the window hangs from: 1 top left, 2 bottom
    /// left, 3 left, 4 top right, 5 bottom right, 6 right, 7 top centre,
    /// 8 bottom centre and 9 centre.
    pub(crate) anchor: i32,
    pub(crate) x: f64,
    pub(crate) y: f64,
    pub(crate) scale: f64,
    /// From 0 to 100.
    pub(crate) alpha: f64,
    pub(crate) enabled: bool,
    pub(crate) flip_horizontal: bool,
}

impl WindowOptions {
    /// What the interface movie gives the window before any profile arrives.
    /// The shipped profile replaces all of it, so these values are never seen
    /// in play.
    fn before_profile(id: WindowId) -> Self {
        Self {
            anchor: 8,
            x: 0.0,
            y: -250.0,
            scale: 1.0,
            alpha: 100.0,
            enabled: true,
            flip_horizontal: id == WindowId::PlayerCastbar,
        }
    }

    /// Takes one option. Returns `false` for an option this window does not
    /// have and for a value that cannot be read, and changes nothing then.
    fn set(&mut self, option: &str, value: &OptionValue) -> bool {
        let Some(number) = number(value) else {
            return false;
        };
        match option {
            "anchorAlignment" => self.anchor = number as i32,
            "anchorXOffset" => self.x = number,
            "anchorYOffset" => self.y = number,
            "scale" => self.scale = number.clamp(SCALE_RANGE.0, SCALE_RANGE.1),
            "alpha" => self.alpha = number,
            "enabled" => self.enabled = number != 0.0,
            "FlipHorizontal" => self.flip_horizontal = number != 0.0,
            _ => return false,
        }
        true
    }
}

/// An option's value as a number, where a switch is 0 or 1.
///
/// An empty value has two cases. A profile entry with neither a type nor a
/// value never reaches this point, because the profile reader leaves it out,
/// so the option keeps the value it had. A numeric entry whose value is empty
/// arrives as the number 0, and the movie uses that 0 as well. An empty or
/// unreadable text is not a number, so the option keeps the value it had.
fn number(value: &OptionValue) -> Option<f64> {
    match value {
        OptionValue::Bool(on) => Some(f64::from(u8::from(*on))),
        OptionValue::Number(n) => Some(*n),
        OptionValue::Text(text) => match text.trim() {
            "true" => Some(1.0),
            "false" => Some(0.0),
            other => other.parse().ok(),
        },
    }
    .filter(|n| n.is_finite())
}

/// The options of the five cast bars, as the interface movie has them now.
#[derive(Resource, Debug, Clone, PartialEq)]
pub(crate) struct FrameLayout {
    windows: [WindowOptions; 5],
    /// Whether any option of the window has arrived. Until then its place is
    /// not known, and it is not shown.
    received: [bool; 5],
    /// The profile's `GlobalScale`. OpenHero's HUD scale setting writes this
    /// same option, so it is not a second factor. The later writer wins.
    global_scale: f64,
}

impl Default for FrameLayout {
    fn default() -> Self {
        Self {
            windows: CASTBARS.map(WindowOptions::before_profile),
            received: [false; 5],
            global_scale: 1.0,
        }
    }
}

impl FrameLayout {
    /// The window's options, or `None` for a window that is not a cast bar.
    pub(crate) fn options(&self, id: WindowId) -> Option<&WindowOptions> {
        index(id).map(|i| &self.windows[i])
    }

    /// Applies one option change. Returns whether anything is different now.
    /// An option of another window, or one a cast bar does not have, changes
    /// nothing.
    pub(crate) fn apply(&mut self, change: &ProfileOption) -> bool {
        if change.bucket == GLOBAL_BUCKET {
            if change.option != "GlobalScale" {
                return false;
            }
            let Some(scale) = number(&change.value) else {
                return false;
            };
            return std::mem::replace(&mut self.global_scale, scale) != scale;
        }
        let Some(i) = CASTBARS.iter().position(|w| w.bucket() == change.bucket) else {
            return false;
        };
        let before = self.windows[i];
        if !self.windows[i].set(&change.option, &change.value) {
            return false;
        }
        let first = !std::mem::replace(&mut self.received[i], true);
        first || self.windows[i] != before
    }

    /// Applies a full set of options in order, such as a whole profile. An
    /// option that the set leaves out keeps its value, because the movie does
    /// not reset anything when it loads a profile either. Returns whether
    /// anything is different now.
    pub(crate) fn apply_all<'a>(
        &mut self,
        changes: impl IntoIterator<Item = &'a ProfileOption>,
    ) -> bool {
        changes
            .into_iter()
            .fold(false, |changed, change| self.apply(change) || changed)
    }

    /// Where a cast bar is drawn on a screen of this size, or `None` for a
    /// window that is not a cast bar.
    pub(crate) fn place(&self, id: WindowId, screen: &HudScreen) -> Option<Placement> {
        let options = self.options(id)?;
        Some(place(CASTBAR_SIZE, screen.size(), self.global_scale, options))
    }

    /// Whether a cast bar may be shown now. The bar itself still shows only
    /// while its character casts, or while the end of a cast fades out.
    pub(crate) fn visible(&self, id: WindowId, state: &InterfaceState) -> bool {
        index(id).is_some_and(|i| self.received[i] && self.windows[i].enabled)
            && state.shows_castbars()
    }
}

/// The screen as the Flash HUD sees it.
///
/// The movie works in logical pixels. Its stage is the physical size divided
/// by the window's scale factor and rounded to whole pixels, and its picture
/// is drawn larger again by the scale factor. A logical position times the
/// scale factor is therefore the physical position.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct HudScreen {
    /// The size in physical pixels.
    pub(crate) physical: (u32, u32),
    /// The window's scale factor.
    pub(crate) scale_factor: f64,
}

impl HudScreen {
    /// The size and scale factor the Flash HUD was last given. It hears of a
    /// new window size a moment late, and the cast bars wait for it so that
    /// they do not move apart from the other windows.
    pub(crate) fn of(overlay: &Overlay) -> Self {
        Self {
            physical: overlay.size,
            scale_factor: overlay.scale_factor,
        }
    }

    /// The size in logical pixels.
    pub(crate) fn size(&self) -> (f64, f64) {
        let factor = if self.scale_factor.is_finite() && self.scale_factor > 0.0 {
            self.scale_factor
        } else {
            1.0
        };
        let logical = |physical: u32| (f64::from(physical) / factor).round().max(1.0);
        (logical(self.physical.0), logical(self.physical.1))
    }
}

/// Where a window is drawn, in logical pixels.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Placement {
    /// The window's top left corner.
    pub(crate) left: f64,
    pub(crate) top: f64,
    /// Logical pixels per interface unit.
    pub(crate) scale: f64,
    /// From 0 to 1.
    pub(crate) alpha: f32,
}

impl Placement {
    /// The top left corner and the scale as `Val::Px` needs them. Bevy
    /// multiplies every `Val::Px` by `UiScale` and by the window's scale
    /// factor. The Flash HUD does not use `UiScale`, so it is taken out here.
    ///
    /// The node also needs `LayoutConfig { use_rounding: false }`, because
    /// Bevy otherwise moves it to a whole physical pixel.
    pub(crate) fn node(&self, ui_scale: f32) -> (Vec2, f32) {
        let ui_scale = f64::from(ui_scale.max(f32::EPSILON));
        let corner = Vec2::new(
            (self.left / ui_scale) as f32,
            (self.top / ui_scale) as f32,
        );
        (corner, (self.scale / ui_scale) as f32)
    }
}

/// SWTOR's rule for placing a window of `size` interface units on a screen of
/// `screen` logical pixels.
///
/// The offset grows with the screen and the global scale, but not with the
/// window's own scale. The window is pushed back inside the screen at the end.
fn place(
    size: (f64, f64),
    screen: (f64, f64),
    global_scale: f64,
    options: &WindowOptions,
) -> Placement {
    let (width, height) = screen;
    let screen_scale = (width.min(1920.0) / 1920.0).min(height.min(1080.0) / 1080.0);
    let base = screen_scale * global_scale;
    let scale = base * options.scale;
    let free = (width - size.0 * scale, height - size.1 * scale);
    let offset = (options.x * base, options.y * base);
    // How much of the free room lies left of the window and above it.
    let share = match options.anchor {
        1 => Some((0.0, 0.0)),
        2 => Some((0.0, 1.0)),
        3 => Some((0.0, 0.5)),
        4 => Some((1.0, 0.0)),
        5 => Some((1.0, 1.0)),
        6 => Some((1.0, 0.5)),
        7 => Some((0.5, 0.0)),
        8 => Some((0.5, 1.0)),
        9 => Some((0.5, 0.5)),
        // The movie leaves a window with an unknown anchor in the top left
        // corner and ignores its offset. Its code 10 follows the mouse, which
        // no cast bar uses, so it is treated as unknown.
        _ => None,
    };
    let (left, top) = share.map_or((0.0, 0.0), |(x, y)| {
        (free.0 * x + offset.0, free.1 * y + offset.1)
    });
    Placement {
        // A window wider than the screen starts at the left edge.
        left: left.min(free.0).max(0.0),
        top: top.min(free.1).max(0.0),
        scale,
        alpha: (options.alpha / 100.0).clamp(0.0, 1.0) as f32,
    }
}

/// What the interface shows now, as far as it hides the cast bars.
///
/// The galaxy map is not listed, because SWTOR keeps the cast bars on it.
/// Whether a character is there to cast is not listed either, because a bar
/// without a cast shows nothing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) struct InterfaceState {
    /// The player has the HUD on.
    pub(crate) hud_shown: bool,
    /// A conversation, a comlink call or its cutscene is open.
    pub(crate) conversation: bool,
    /// The character creator, the area picker or the loading screen covers
    /// the game.
    pub(crate) covered: bool,
    /// The character select screen is open.
    pub(crate) character_select: bool,
}

impl InterfaceState {
    /// Whether the interface is in a state that shows cast bars.
    pub(crate) fn shows_castbars(&self) -> bool {
        self.hud_shown && !self.conversation && !self.covered && !self.character_select
    }
}

/// Where each part of [`InterfaceState`] is read from. The conditions for a
/// covered HUD are those of `docks::step_aside`, which hides the Flash HUD.
#[derive(SystemParam)]
pub(crate) struct InterfaceSources<'w, 's> {
    overlay: Option<Res<'w, Overlay>>,
    game: Option<Res<'w, crate::Game>>,
    cutscene: Option<Res<'w, viewer::CutsceneState>>,
    creator: Option<Res<'w, crate::creator::CreatorScreen>>,
    picker: Option<Res<'w, viewer::chooser::Picker>>,
    picking: Option<Res<'w, crate::Picking>>,
    loading: Query<'w, 's, (), With<crate::LoadingScreen>>,
}

impl InterfaceSources<'_, '_> {
    pub(crate) fn state(&self) -> InterfaceState {
        let Some(overlay) = self.overlay.as_deref() else {
            return InterfaceState::default();
        };
        // The area picker can also be a window inside the HUD, and the HUD
        // then stays.
        let picker_covers = self.picker.is_some()
            && !overlay
                .windows
                .is_open(crate::flash::custom_menus::TRAVEL_ID);
        let covered = self.creator.is_some()
            || crate::ccs::active()
            || picker_covers
            || self.picking.is_some()
            || !self.loading.is_empty();
        let preferences_open = self.game.as_ref().is_some_and(|g| g.flash_prefs_open);
        InterfaceState {
            hud_shown: overlay.shown,
            conversation: overlay.last_dialog_active
                || self.cutscene.as_ref().is_some_and(|c| c.active),
            covered: covered && !preferences_open,
            character_select: crate::charselect::active(),
        }
    }
}

/// Applies the options the interface movie was given since the last frame.
pub(crate) fn follow_profile(overlay: Option<Res<Overlay>>, mut layout: ResMut<FrameLayout>) {
    let Some(overlay) = overlay else {
        return;
    };
    let changes = overlay.thread.take_layout_changes();
    if changes.is_empty() {
        return;
    }
    // The resource counts as changed only when an option really differs.
    if layout.bypass_change_detection().apply_all(&changes) {
        layout.set_changed();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SCREENS: [(u32, u32); 4] = [(1280, 720), (1920, 1080), (2560, 1440), (3840, 2160)];

    fn option(bucket: &str, option: &str, value: OptionValue) -> ProfileOption {
        ProfileOption {
            bucket: bucket.into(),
            option: option.into(),
            value,
        }
    }

    fn number_option(bucket: &str, name: &str, value: f64) -> ProfileOption {
        option(bucket, name, OptionValue::Number(value))
    }

    fn screen(physical: (u32, u32)) -> HudScreen {
        HudScreen {
            physical,
            scale_factor: 1.0,
        }
    }

    /// Anchor, x, y, scale, enabled and flip of each bar in the shipped
    /// profile, in the order of [`CASTBARS`].
    const SHIPPED: [(f64, f64, f64, f64, bool, bool); 5] = [
        (2.0, 99.392789, -134.971537, 1.0, true, false),
        (8.0, 500.0, -180.0, 1.0, true, false),
        (8.0, 620.0, -130.0, 0.6, false, true),
        (7.0, 173.0, 145.0, 0.9, true, false),
        (8.0, 0.0, -270.0, 1.0, true, true),
    ];

    fn shipped() -> FrameLayout {
        let mut layout = FrameLayout::default();
        for (id, (anchor, x, y, scale, enabled, flip)) in CASTBARS.into_iter().zip(SHIPPED) {
            let bucket = id.bucket();
            layout.apply_all(&[
                number_option(bucket, "anchorAlignment", anchor),
                number_option(bucket, "anchorXOffset", x),
                number_option(bucket, "anchorYOffset", y),
                number_option(bucket, "scale", scale),
                number_option(bucket, "alpha", 100.0),
                option(bucket, "enabled", OptionValue::Bool(enabled)),
                option(bucket, "FlipHorizontal", OptionValue::Bool(flip)),
            ]);
        }
        layout
    }

    #[track_caller]
    fn assert_at(placed: Placement, want: (f64, f64)) {
        assert!(
            (placed.left - want.0).abs() < 0.001 && (placed.top - want.1).abs() < 0.001,
            "placed at {}, {} instead of {want:?}",
            placed.left,
            placed.top,
        );
    }

    const PLAYING: InterfaceState = InterfaceState {
        hud_shown: true,
        conversation: false,
        covered: false,
        character_select: false,
    };

    #[test]
    fn the_shipped_profile_lands_where_swtor_puts_it() {
        // Each row is one bar. Each pair of columns is one screen, first at
        // global scale 1 and then at 0.75. The numbers were worked out
        // separately from SWTOR's placement rule.
        #[rustfmt::skip]
        let want: [[(f64, f64); 8]; 5] = [
            [(66.262, 610.019), (49.696, 637.514), (99.393, 915.028), (74.545, 956.271), (99.393, 1275.028), (74.545, 1316.271), (99.393, 1995.028), (74.545, 2036.271)],
            [(886.000, 580.000), (824.500, 615.000), (1329.000, 870.000), (1236.750, 922.500), (1649.000, 1230.000), (1556.750, 1282.500), (2289.000, 1950.000), (2196.750, 2002.500)],
            [(1000.933, 621.333), (910.700, 646.000), (1501.400, 932.000), (1366.050, 969.000), (1821.400, 1292.000), (1686.050, 1329.000), (2461.400, 2012.000), (2326.050, 2049.000)],
            [(676.733, 96.667), (667.550, 72.500), (1015.100, 145.000), (1001.325, 108.750), (1335.100, 145.000), (1321.325, 108.750), (1975.100, 145.000), (1961.325, 108.750)],
            [(552.667, 520.000), (574.500, 570.000), (829.000, 780.000), (861.750, 855.000), (1149.000, 1140.000), (1181.750, 1215.000), (1789.000, 1860.000), (1821.750, 1935.000)],
        ];
        let mut layout = shipped();
        for (half, global) in [1.0, 0.75].into_iter().enumerate() {
            layout.apply(&number_option("Global", "GlobalScale", global));
            for (id, row) in CASTBARS.into_iter().zip(want) {
                for (i, size) in SCREENS.into_iter().enumerate() {
                    let placed = layout.place(id, &screen(size)).unwrap();
                    assert_at(placed, row[i * 2 + half]);
                }
            }
        }
    }

    #[test]
    fn the_drawn_scale_joins_the_screen_global_and_own_scale() {
        let mut layout = shipped();
        layout.apply(&number_option("Global", "GlobalScale", 0.75));
        let focus = |size| {
            layout
                .place(WindowId::FocusTargetCastbar, &screen(size))
                .unwrap()
                .scale
        };
        assert!((focus((1280, 720)) - 0.45).abs() < 1e-9);
        // The screen's share never goes above 1.
        assert!((focus((3840, 2160)) - 0.675).abs() < 1e-9);
    }

    #[test]
    fn a_scaled_window_uses_logical_pixels() {
        let layout = shipped();
        let scaled = HudScreen {
            physical: (3840, 2160),
            scale_factor: 2.0,
        };
        assert_eq!(scaled.size(), (1920.0, 1080.0));
        let placed = layout.place(WindowId::PlayerCastbar, &scaled).unwrap();
        assert_at(placed, (829.0, 780.0));
        // Bevy multiplies by `UiScale` again.
        let (corner, scale) = placed.node(1.5);
        assert!((corner.x * 1.5 - 829.0).abs() < 0.001);
        assert!((corner.y * 1.5 - 780.0).abs() < 0.001);
        assert!((scale * 1.5 - 1.0).abs() < 1e-6);
    }

    #[test]
    fn a_window_stays_inside_the_screen() {
        let mut layout = shipped();
        let bucket = "PlayerCastbar";
        layout.apply_all(&[
            number_option(bucket, "anchorXOffset", 5000.0),
            number_option(bucket, "anchorYOffset", 5000.0),
        ]);
        let id = WindowId::PlayerCastbar;
        assert_at(
            layout.place(id, &screen((1920, 1080))).unwrap(),
            (1658.0, 1050.0),
        );
        layout.apply_all(&[
            number_option(bucket, "anchorXOffset", -5000.0),
            number_option(bucket, "anchorYOffset", -5000.0),
        ]);
        assert_at(layout.place(id, &screen((1920, 1080))).unwrap(), (0.0, 0.0));
        // A bar that is wider than the screen starts at the left edge.
        layout.apply(&number_option("Global", "GlobalScale", 40.0));
        assert_eq!(layout.place(id, &screen((1920, 1080))).unwrap().left, 0.0);
    }

    #[test]
    fn every_anchor_lines_up_its_own_point() {
        let mut layout = shipped();
        let bucket = "PlayerCastbar";
        layout.apply_all(&[
            number_option(bucket, "anchorXOffset", 0.0),
            number_option(bucket, "anchorYOffset", 0.0),
        ]);
        let want = [
            (1.0, (0.0, 0.0)),
            (2.0, (0.0, 1050.0)),
            (3.0, (0.0, 525.0)),
            (4.0, (1658.0, 0.0)),
            (5.0, (1658.0, 1050.0)),
            (6.0, (1658.0, 525.0)),
            (7.0, (829.0, 0.0)),
            (8.0, (829.0, 1050.0)),
            (9.0, (829.0, 525.0)),
            (0.0, (0.0, 0.0)),
            (42.0, (0.0, 0.0)),
        ];
        for (anchor, at) in want {
            layout.apply(&number_option(bucket, "anchorAlignment", anchor));
            let placed = layout.place(WindowId::PlayerCastbar, &screen((1920, 1080)));
            assert_at(placed.unwrap(), at);
        }
    }

    #[test]
    fn unknown_and_empty_options_change_nothing() {
        let mut layout = shipped();
        let before = layout.clone();
        let unchanged = [
            number_option("PlayerCastbar", "TrayMaxColumns", 3.0),
            number_option("PlayerPortrait", "scale", 0.5),
            number_option("Global", "LayoutEditorGridX", 16.0),
            option("PlayerCastbar", "scale", OptionValue::Text(String::new())),
            option("PlayerCastbar", "alpha", OptionValue::Text("?".into())),
            number_option("PlayerCastbar", "anchorXOffset", f64::NAN),
            option("Global", "GlobalScale", OptionValue::Text(String::new())),
        ];
        for change in &unchanged {
            assert!(!layout.apply(change), "{change:?} changed the layout");
        }
        assert_eq!(layout, before);
        // The same value again is no change either.
        assert!(!layout.apply(&number_option("PlayerCastbar", "anchorYOffset", -270.0)));
        assert!(layout.apply(&number_option("PlayerCastbar", "anchorYOffset", -271.0)));
    }

    #[test]
    fn only_the_scale_is_clamped() {
        let mut layout = shipped();
        let set = |layout: &mut FrameLayout, name: &str, value: f64| {
            layout.apply(&number_option("PlayerCastbar", name, value));
            *layout.options(WindowId::PlayerCastbar).unwrap()
        };
        assert_eq!(set(&mut layout, "scale", 9.0).scale, 1.25);
        // A numeric entry with an empty value arrives as 0.
        assert_eq!(set(&mut layout, "scale", 0.0).scale, 0.25);
        assert_eq!(set(&mut layout, "alpha", 5.0).alpha, 5.0);
        assert_eq!(
            set(&mut layout, "anchorXOffset", -9999.0).x,
            -9999.0
        );
    }

    #[test]
    fn the_tactical_overrides_move_the_companion_bar_and_end_again() {
        let id = WindowId::CompanionCastbar;
        let bucket = id.bucket();
        let anchored = |anchor: f64, x: f64, y: f64| {
            [
                number_option(bucket, "anchorAlignment", anchor),
                number_option(bucket, "anchorXOffset", x),
                number_option(bucket, "anchorYOffset", y),
            ]
        };
        let full_hd = screen((1920, 1080));
        let mut layout = shipped();
        layout.apply_all(&anchored(2.0, 82.5, -283.0));
        layout.apply(&option("TargetCastbar", "enabled", OptionValue::Bool(false)));
        assert_at(layout.place(id, &full_hd).unwrap(), (82.5, 767.0));
        assert!(!layout.visible(WindowId::TargetCastbar, &PLAYING));

        // The same with the quickbars and the frames swapped.
        layout.apply_all(&anchored(5.0, -82.5, -331.0));
        assert_at(layout.place(id, &full_hd).unwrap(), (1575.5, 719.0));

        layout.apply_all(&anchored(2.0, 99.392789, -134.971537));
        layout.apply(&option("TargetCastbar", "enabled", OptionValue::Bool(true)));
        assert_eq!(layout, shipped());
    }

    #[test]
    fn a_bar_waits_for_its_profile() {
        let mut layout = FrameLayout::default();
        assert!(!layout.visible(WindowId::PlayerCastbar, &PLAYING));
        // Even a value the bar had already makes its place known.
        assert!(layout.apply(&number_option("PlayerCastbar", "scale", 1.0)));
        assert!(layout.visible(WindowId::PlayerCastbar, &PLAYING));
        assert!(!layout.visible(WindowId::FocusTargetCastbar, &PLAYING));
    }

    #[test]
    fn the_interface_state_hides_every_bar() {
        let layout = shipped();
        let id = WindowId::PlayerCastbar;
        assert!(layout.visible(id, &PLAYING));
        assert!(!layout.visible(WindowId::TargetOfTargetCastbar, &PLAYING));
        let hiding = [
            InterfaceState { hud_shown: false, ..PLAYING },
            InterfaceState { conversation: true, ..PLAYING },
            InterfaceState { covered: true, ..PLAYING },
            InterfaceState { character_select: true, ..PLAYING },
        ];
        for state in hiding {
            assert!(!layout.visible(id, &state), "{state:?} shows the bar");
        }
    }

    #[test]
    fn the_drawing_order_goes_from_the_plates_to_the_players_bar() {
        let place = |id| {
            let (global, local) = castbar_order(id);
            (global.0, local.0)
        };
        let mut all = vec![order::NAMEPLATES, order::FLYING_TEXT];
        all.extend(CASTBARS[..4].iter().map(|id| place(*id)));
        all.push(order::FLASH_HUD);
        all.push(place(WindowId::PlayerCastbar));
        // OpenHero's own panels.
        all.push((0, 0));
        assert!(all.windows(2).all(|pair| pair[0] < pair[1]), "{all:?}");
    }
}
