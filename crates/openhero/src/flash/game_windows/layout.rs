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
/// The room around all buttons, measured from the dark inside of the frame. In
/// SWTOR it is 5.6 at the sides, 6.5 at the top and 6.8 at the bottom.
pub(super) const MENU_EDGE: Vec2 = Vec2::new(5.5, 6.5);

/// The height of a closed pulldown and of a row of its list.
pub(super) const PULLDOWN: f32 = 27.0;
pub(super) const PULLED_ROW: f32 = 30.0;

/// The Abilities window's search box, pulldown, rows and scroll bar.
pub(super) const SEARCH: Place = (21.0, 31.0, 198.0, 25.0);
pub(super) const CATEGORY: (f32, f32, f32) = (305.0, 30.0, 186.0);
pub(super) const ABILITY_ROWS: usize = 11;
pub(super) const ABILITY_PITCH: f32 = 60.0;
pub(super) const ABILITY_LEFT: f32 = 12.0;
pub(super) const ABILITY_TOP: f32 = 86.0;
pub(super) const ABILITY_ROW: Vec2 = Vec2::new(441.0, 58.0);
pub(super) const ABILITY_SCROLL: f32 = 475.0;
/// Where an ability's icon begins in its row. Its left edge is under that of the
/// search box, as in SWTOR.
pub(super) const ABILITY_ICON: Vec2 = Vec2::new(9.5, 3.5);

/// The vendor window's tabs. Their lower edge is the upper edge of the frame.
/// The margin around everything in the window is 10.
pub(super) const VENDOR_TAB: Place = (16.0, 10.0, 158.0, 32.0);
pub(super) const VENDOR_TAB_PITCH: f32 = 160.0;
/// The frame around a page, with the pulldowns, the rows and the scroll bar in
/// it. The gap between its edge and what is in it is 8 on every side.
pub(super) const VENDOR_FRAME: Place = (10.0, 42.0, 534.0, 557.0);
pub(super) const SALE_PULLDOWNS: [(f32, f32, f32); 3] = [
    (18.0, 50.0, 167.0),
    (193.5, 50.0, 167.0),
    (369.0, 50.0, 167.0),
];
pub(super) const OTHER_PULLDOWNS: [(f32, f32, f32); 2] =
    [(18.0, 50.0, 255.0), (281.0, 50.0, 255.0)];
/// Its rows. Each one is a slot and a panel, which begin 3 under the top of the
/// row.
pub(super) const VENDOR_ROWS: usize = 9;
pub(super) const VENDOR_PITCH: f32 = 57.0;
pub(super) const VENDOR_TOP: f32 = 82.0;
pub(super) const VENDOR_PANEL: Vec2 = Vec2::new(437.0, 50.0);
/// The left edge of the scroll bar. It is as high as the rows together.
pub(super) const VENDOR_SCROLL: f32 = 520.0;
/// The buttons under the frame, and the player's money.
pub(super) const VENDOR_STRIP: f32 = 609.0;
pub(super) const VENDOR_BUTTON: f32 = 112.0;
pub(super) const VENDOR_MONEY: Place = (399.0, 639.0, 145.0, 23.0);

/// Where the slot and the panel of a vendor's row begin. The page of bought
/// back items has the slot at the right.
pub(super) fn vendor_row(back: bool) -> (f32, f32) {
    if back { (462.0, 18.0) } else { (18.0, 75.0) }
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
        Win::Abilities => Vec2::new(510.0, 768.0),
        Win::Vendor => Vec2::new(554.0, 672.0),
    }
}

/// What the art of the frame covers beyond its insets at the left, at the top,
/// at the right and at the bottom, in logical pixels. The art does not grow with
/// the window's content, so the design cannot hold these lengths.
fn rim(win: Win) -> [f32; 4] {
    match win {
        Win::Escape => [8.0, 5.0, 7.0, 4.5],
        // The dark panel of this window covers the whole inside. It goes a little
        // further than the insets, so that the same strip of blue is around it.
        Win::Abilities => [0.0, 0.0, -6.0, -6.0],
        Win::Vendor => [5.0, 3.0, 6.0, 20.0],
    }
}

/// The dark inside of the frame, in parts of the stage. `place` is the inside
/// that the insets leave.
pub(super) fn inside(win: Win, place: [f32; 4], stage: Vec2) -> [f32; 4] {
    let [left, top, right, bottom] = rim(win);
    let [x0, y0, x1, y1] = place;
    [
        x0 + left / stage.x,
        y0 + top / stage.y,
        x1 - right / stage.x,
        y1 - bottom / stage.y,
    ]
}

/// The size of the frame around a window on a stage of `stage` pixels, and what
/// its size bar goes over. SWTOR draws its windows 1 to 1 on a stage 1200 high
/// and larger on a higher one. The size the player `wanted` counts on top of
/// that. The frame never leaves the stage.
pub(super) fn frame_size(win: Win, stage: Vec2, wanted: WantedSize) -> (Vec2, SizeRange) {
    let [left, top, right, bottom] = super::super::docks::insets(win.id());
    let border = Vec2::new(left + right, top + bottom);
    let [x0, y0, x1, y1] = rim(win);
    let border = border + Vec2::new(x0 + x1, y0 + y1);
    let design = design(win);
    let room = (stage - border - Vec2::splat(8.0)).max(Vec2::splat(64.0)) / design;
    let range = SizeRange::new(wanted, (stage.y / 1200.0).max(1.0), room.min_element(), 0.0);
    ((design * range.pixels() + border).round(), range)
}
