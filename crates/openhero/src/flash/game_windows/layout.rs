//! Where everything sits in the three windows, in design units from the left
//! top corner of the frame's inside. The numbers are SWTOR's own: the places in
//! its movies, less the insets of the frame. A control's place is that of its
//! body, without the glow around it.

use bevy::prelude::Vec2;
use input::options::WantedSize;

use super::super::retail_ui::Part;
use super::super::size_bar::SizeRange;
use super::Win;

/// How far left of the middle of the screen the vendor window opens.
pub(super) const ASIDE: f32 = 460.0;

/// A place as x, y, width and height.
pub(super) type Place = (f32, f32, f32, f32);

/// The Escape menu's buttons. In SWTOR a button is as wide as the longest label
/// needs, and it follows the one above it without a gap.
pub(super) const MENU_BUTTON: Vec2 = Vec2::new(180.0, 22.0);
pub(super) const MENU_PITCH: f32 = 30.0;
/// The room around all buttons.
pub(super) const MENU_EDGE: Vec2 = Vec2::new(12.0, 12.0);

/// The height of a closed pulldown and of a row of its list.
pub(super) const PULLDOWN: f32 = 27.0;
pub(super) const PULLED_ROW: f32 = 30.0;

/// The Abilities window's search box, pulldown, rows and scroll bar.
pub(super) const SEARCH: Place = (21.0, 32.0, 198.0, 25.0);
pub(super) const CATEGORY: (f32, f32, f32) = (305.0, 30.0, 186.0);
pub(super) const ABILITY_ROWS: usize = 11;
pub(super) const ABILITY_PITCH: f32 = 60.0;
pub(super) const ABILITY_LEFT: f32 = 12.0;
pub(super) const ABILITY_TOP: f32 = 86.0;
pub(super) const ABILITY_ROW: Vec2 = Vec2::new(441.0, 58.0);
pub(super) const ABILITY_SCROLL: f32 = 475.0;

/// The vendor window's tabs, and under them its pulldowns.
pub(super) const VENDOR_TAB: Place = (10.0, 9.0, 158.0, 32.0);
pub(super) const VENDOR_TAB_PITCH: f32 = 160.0;
pub(super) const SALE_PULLDOWNS: [(f32, f32, f32); 3] = [
    (11.0, 45.0, 174.0),
    (187.0, 45.0, 174.0),
    (363.0, 45.0, 174.0),
];
pub(super) const OTHER_PULLDOWNS: [(f32, f32, f32); 2] =
    [(11.0, 45.0, 262.0), (275.0, 45.0, 262.0)];
/// The frame around its rows, and the scroll bar beside it.
pub(super) const VENDOR_FRAME: Place = (10.0, 76.0, 504.0, 520.0);
pub(super) const VENDOR_SCROLL: f32 = 516.0;
/// Its rows. Each one is a slot and a panel.
pub(super) const VENDOR_ROWS: usize = 9;
pub(super) const VENDOR_PITCH: f32 = 57.0;
pub(super) const VENDOR_TOP: f32 = 80.0;
pub(super) const VENDOR_PANEL: Vec2 = Vec2::new(432.0, 50.0);
/// The buttons under the rows, and the player's money.
pub(super) const VENDOR_STRIP: f32 = 601.0;
pub(super) const VENDOR_MONEY: Place = (404.0, 626.0, 145.0, 23.0);

/// Where the slot and the panel of a vendor's row begin. The page of bought
/// back items has the slot at the right.
pub(super) fn vendor_row(back: bool) -> (f32, f32) {
    if back { (454.0, 15.0) } else { (18.0, 75.0) }
}

/// The track and the thumb of the scroll bars.
pub(super) const SCROLL_BAR: (Part, Part) = (Part::ScrollTrack, Part::ScrollThumb);

/// The inside of a window.
pub(super) fn design(win: Win) -> Vec2 {
    match win {
        Win::Escape => {
            let pitches = (super::MENU.len() - 1) as f32 * MENU_PITCH;
            MENU_BUTTON + 2.0 * MENU_EDGE + Vec2::new(0.0, pitches)
        }
        Win::Abilities => Vec2::new(510.0, 760.0),
        Win::Vendor => Vec2::new(554.0, 650.0),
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
