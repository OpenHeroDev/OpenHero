//! Where everything sits in the three windows, in design units. The numbers
//! are SWTOR's own: the places in its movies, and a screenshot of the vendor
//! window at 1.5 pixels to the unit.

use bevy::prelude::Vec2;
use input::options::WantedSize;

use super::super::size_bar::SizeRange;
use super::Win;

/// How far left of the middle of the screen the vendor window opens.
pub(super) const ASIDE: f32 = 460.0;

/// The Escape menu's buttons.
pub(super) const MENU_BUTTON: Vec2 = Vec2::new(238.0, 28.0);
pub(super) const MENU_PITCH: f32 = 35.0;
pub(super) const MENU_EDGE: f32 = 8.0;

/// The Abilities window's rows.
pub(super) const ABILITY_ROWS: usize = 11;
pub(super) const ABILITY_PITCH: f32 = 60.0;
pub(super) const ABILITY_TOP: f32 = 88.0;

/// The vendor window's rows, tabs and bottom strip.
pub(super) const VENDOR_ROWS: usize = 9;
pub(super) const VENDOR_PITCH: f32 = 57.0;
pub(super) const VENDOR_TOP: f32 = 42.0;
pub(super) const VENDOR_CARD: f32 = 562.0;
pub(super) const VENDOR_TABS: f32 = 566.0;
pub(super) const VENDOR_STRIP: f32 = 602.0;
pub(super) const VENDOR_MONEY: f32 = 636.0;

/// The inside of a window.
pub(super) fn design(win: Win) -> Vec2 {
    match win {
        Win::Escape => Vec2::new(
            MENU_BUTTON.x + 2.0 * MENU_EDGE,
            super::MENU.len() as f32 * MENU_PITCH + 2.0 * MENU_EDGE - (MENU_PITCH - MENU_BUTTON.y),
        ),
        Win::Abilities => Vec2::new(510.0, 760.0),
        Win::Vendor => Vec2::new(540.0, 664.0),
    }
}

/// The size of the frame around a window on a stage of `stage` pixels, and what
/// its size bar goes over. SWTOR draws its windows 1 to 1 on a stage 1200 high
/// and larger on a higher one. The size the player `wanted` counts on top of
/// that. The frame never leaves the stage.
pub(super) fn frame_size(win: Win, stage: Vec2, wanted: WantedSize) -> (Vec2, SizeRange) {
    let [left, top, right, bottom] = super::super::docks::insets(win.id());
    let border = Vec2::new(left + right, top + bottom);
    let design = design(win);
    let room = (stage - border - Vec2::splat(8.0)).max(Vec2::splat(64.0)) / design;
    let range = SizeRange::new(wanted, (stage.y / 1200.0).max(1.0), room.min_element(), 0.0);
    ((design * range.pixels() + border).round(), range)
}
