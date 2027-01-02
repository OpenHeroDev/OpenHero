//! Where everything sits in the character sheet and the inventory window, in
//! design units: SWTOR's own window measured on screenshots, with 60 units
//! from one slot to the next.

use bevy::prelude::Vec2;
use input::options::WantedSize;

use super::super::size_bar::SizeRange;

/// The character sheet's tabs stand in the frame's own dark strip, which does
/// not grow with the window. These are HUD units. The first is the distance
/// from the top of the window's inside to the body.
pub(super) const STRIP: f32 = 53.0;
/// The upper edge of a tab, from the top of the window's inside. The tabs end
/// 45.5 units down, on the lower edge of the strip's dark inside. That edge is
/// 78.5 units from the top of the frame: the strip begins at 32, and its art is
/// dark for 46.5 units. The top of the window's inside is 33 units down.
pub(super) const TAB_TOP: f32 = 7.5;
/// The height of a tab, which is that of its art.
pub(super) const TAB: f32 = 38.0;
/// What the frame with the strip keeps on each side of the tabs and the body:
/// left, top, right, bottom. The visible edge of the frame's art is 15 units
/// from the left, 17 from the right and 37 from the bottom, so 5 units of blue
/// show on each of these sides.
pub(crate) const STRIP_INSETS: [f32; 4] = [20.0, 33.0, 22.0, 42.0];
/// The same for the frame with a title, which the inventory window has.
pub(crate) const TITLE_INSETS: [f32; 4] = [20.0, 62.0, 22.0, 42.0];
/// Where the last tab ends. The rest of the strip drags the window.
#[allow(dead_code)]
pub(super) const TABS_END: f32 = 921.0;

/// The window's body.
pub(super) const BODY: Vec2 = Vec2::new(1550.0, 790.0);
/// Where the panel on the right begins, and its width. The inventory window
/// is that panel alone.
pub(super) const SIDE_LEFT: f32 = 1040.0;
pub(super) const SIDE_WIDTH: f32 = 510.0;
/// The height of that panel's own tabs, which stand on the frame's blue.
pub(super) const SIDE_TABS: f32 = 29.0;
/// How far the chosen one of these tabs goes over the edge of the card below
/// it, so that the two become one.
pub(super) const SIDE_TAB_JOIN: f32 = 2.5;
/// The free space between the edge of a card and what is in it.
pub(super) const EDGE: f32 = 19.5;
/// The left and the right edge of what is in the panel on the right.
pub(super) const SIDE_FROM: f32 = SIDE_LEFT + EDGE;
pub(super) const SIDE_TO: f32 = SIDE_LEFT + SIDE_WIDTH - EDGE;
/// The upper edge of what is in that panel.
pub(super) const SIDE_TOP: f32 = SIDE_TABS + EDGE;
/// The middle of the row with the search box, the filters and the Sort By box.
pub(super) const TOOLS_MIDDLE: f32 = SIDE_TOP + 13.5;
/// The left edge of a scroll bar beside a list of rows, and where the rows end.
pub(super) const SIDE_BAR: f32 = SIDE_TO - 12.0;
pub(super) const ROWS_TO: f32 = SIDE_BAR - 10.5;
/// Where the text of a row begins, after its icon.
pub(super) const ROW_TEXT: f32 = SIDE_FROM + SLOT + 11.0;
/// The boxes with the bag's space and the credits: their upper edge, their
/// width and their height.
pub(super) const PILL_TOP: f32 = BODY.y - EDGE - PILL_HEIGHT;
pub(super) const PILL_WIDTH: f32 = 229.5;
pub(super) const PILL_HEIGHT: f32 = 30.0;

/// A slot's side and the distance from one slot to the next.
pub(super) const SLOT: f32 = 51.0;
pub(super) const PITCH: f32 = 60.0;

/// The middle of the gear column.
pub(super) const GEAR_MIDDLE: f32 = 845.0;
/// The middle of the column of numbers on the left.
pub(super) const STATS_MIDDLE: f32 = 148.0;

pub(super) const BAG_COLUMNS: usize = 8;
pub(super) const BAG_ORIGIN: Vec2 = Vec2::new(SIDE_FROM, 115.0);
/// Rows of the bag that fit over the pills at the bottom.
pub(super) const BAG_ROWS: usize = 10;
/// The same for the mission items, which have no row of buttons over them.
pub(super) const MISSION_ROWS: usize = 11;

/// The equipment slots (1 to 15) of the GEAR tab, by their top left corners.
pub(super) const GEAR: [(u8, f32, f32); 15] = [
    (7, 790.0, 115.0),
    (8, 850.0, 115.0),
    (14, 820.0, 235.0),
    (4, 760.0, 295.0),
    (13, 820.0, 295.0),
    (12, 880.0, 295.0),
    (9, 760.0, 355.0),
    (11, 820.0, 355.0),
    (10, 880.0, 355.0),
    (1, 760.0, 475.0),
    (2, 820.0, 475.0),
    (3, 880.0, 475.0),
    (15, 760.0, 535.0),
    (5, 820.0, 535.0),
    (6, 880.0, 535.0),
];

/// The outfit slots (1 to 9) of the OUTFITTER tab.
pub(super) const OUTFIT: [(u8, f32, f32); 9] = [
    (8, 790.0, 115.0),
    (9, 850.0, 115.0),
    (1, 820.0, 275.0),
    (6, 760.0, 335.0),
    (7, 820.0, 335.0),
    (2, 880.0, 335.0),
    (5, 760.0, 395.0),
    (3, 820.0, 395.0),
    (4, 880.0, 395.0),
];

/// The part of the body the character stands in: left, top, width, height.
pub(super) const PREVIEW: [f32; 4] = [300.0, 0.0, 445.0, 720.0];

/// The ability tree's rows: the middle of the first and the distance between.
pub(super) const TREE_TOP: f32 = 75.0;
pub(super) const TREE_PITCH: f32 = 55.8;
/// The three choice columns and the column on the right, by their left edges.
pub(super) const TREE_CHOICES: [f32; 3] = [1209.5, 1269.5, 1329.5];
pub(super) const TREE_RIGHT: f32 = SIDE_TO - SLOT;
/// The middle of the brackets beside the levels.
pub(super) const TREE_BRACKET: f32 = 1073.0;
/// The upright part of the line that ties a choice to the ability it changes.
pub(super) const TREE_LINK: f32 = 1406.5;

/// The distance between the rows of a tree of `rows`: SWTOR's, or less when
/// there are more rows than fit.
pub(super) fn tree_pitch(rows: usize) -> f32 {
    TREE_PITCH.min((BODY.y - TREE_TOP - SLOT * 0.5 - 6.0) / rows.saturating_sub(1).max(1) as f32)
}

pub(super) const OUTFIT_ROWS: usize = 14;
pub(super) const ABILITY_ROWS: usize = 11;
/// The upper edge of the first icon. The last one ends above the card's edge.
pub(super) const ABILITIES_TOP: f32 = 119.5;
pub(super) const ROW_PITCH: f32 = 60.0;
pub(super) const CURRENCY_ROWS: usize = 9;
pub(super) const DETAIL_ROWS: usize = 14;

/// The height of a row of the Sort By list, as in SWTOR's dropdowns.
pub(super) const SORT_ROW: f32 = 30.0;

/// The left top corner of bag cell `at`, counted from 0.
pub(super) fn bag_cell(at: usize) -> Vec2 {
    grid_cell(BAG_ORIGIN.y, at)
}

/// The same for a grid that begins at the height `top`.
pub(super) fn grid_cell(top: f32, at: usize) -> Vec2 {
    Vec2::new(BAG_ORIGIN.x, top)
        + PITCH * Vec2::new((at % BAG_COLUMNS) as f32, (at / BAG_COLUMNS) as f32)
}

/// The body of a window, in design units.
pub(super) fn design(character: bool) -> Vec2 {
    if character {
        BODY
    } else {
        Vec2::new(SIDE_WIDTH, BODY.y)
    }
}

/// What the frame keeps on each side of a window's inside.
pub(super) fn insets(character: bool) -> [f32; 4] {
    if character {
        STRIP_INSETS
    } else {
        TITLE_INSETS
    }
}

/// The size of the frame around a window on a stage of `stage` pixels, and what
/// its size bar goes over. SWTOR draws its windows 1 to 1 on a stage 1200 high
/// and larger on a higher one. The size the player `wanted` counts on top of
/// that. The frame never leaves the stage.
pub(super) fn frame_size(character: bool, stage: Vec2, wanted: WantedSize) -> (Vec2, SizeRange) {
    let [left, top, right, bottom] = insets(character);
    let strip = if character { STRIP } else { 0.0 };
    let border = Vec2::new(left + right, top + strip + bottom);
    let design = design(character);
    let room = (stage - border - Vec2::splat(8.0)).max(Vec2::splat(64.0)) / design;
    let range = SizeRange::new(wanted, (stage.y / 1200.0).max(1.0), room.min_element(), 0.0);
    ((design * range.pixels() + border).round(), range)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slots_keep_the_grid_and_stay_inside_their_part() {
        for slots in [&GEAR[..], &OUTFIT[..]] {
            for (i, (_, x, y)) in slots.iter().enumerate() {
                assert!(*x > PREVIEW[0] + PREVIEW[2] && x + SLOT < SIDE_LEFT);
                for (_, u, v) in &slots[i + 1..] {
                    assert!((x - u).abs() >= PITCH || (y - v).abs() >= PITCH);
                }
            }
        }
        let mut gear: Vec<u8> = GEAR.iter().map(|g| g.0).collect();
        gear.sort_unstable();
        assert_eq!(gear, (1..=15).collect::<Vec<u8>>());
        let last = bag_cell(BAG_COLUMNS * BAG_ROWS - 1) + Vec2::splat(SLOT);
        assert!(last.x < BODY.x && last.y < PILL_TOP, "{last}");
        let last = grid_cell(SIDE_TOP, BAG_COLUMNS * MISSION_ROWS - 1) + Vec2::splat(SLOT);
        assert!(last.y < PILL_TOP, "{last}");
        for rows in 1..=14 {
            let pitch = tree_pitch(rows);
            assert!(pitch > SLOT && pitch <= TREE_PITCH, "{rows} rows");
        }
        assert_eq!(tree_pitch(13), TREE_PITCH);
    }

    /// SWTOR's window on a 2892x1597 screenshot, shown at 2576x1423: the
    /// body starts at (53, 118) there and a unit is 1.604 pixels.
    #[test]
    fn the_grid_matches_the_reference_screenshots() {
        let unit = |x: f32, y: f32| Vec2::new((x - 53.0) / 1.604, (y - 118.0) / 1.604);
        let near = |a: Vec2, x: f32, y: f32| {
            let b = unit(x, y);
            assert!((a - b).abs().max_element() < 2.0, "{a} is not {b}");
        };
        let gear = |slot: u8| {
            let g = GEAR.iter().find(|g| g.0 == slot).unwrap();
            Vec2::new(g.1, g.2)
        };
        near(gear(7), 1319.0, 302.0);
        near(gear(14), 1368.0, 494.0);
        near(gear(10), 1463.0, 686.0);
        near(gear(15), 1272.0, 976.0);
        near(bag_cell(0), 1752.0, 303.0);
        near(bag_cell(15), 2426.0, 399.0);
        near(Vec2::new(TREE_RIGHT, TREE_TOP - SLOT / 2.0), 2426.0, 198.0);
        near(
            Vec2::new(TREE_CHOICES[0], TREE_TOP + 12.0 * TREE_PITCH - SLOT / 2.0),
            1993.0,
            1272.0,
        );
    }

    #[test]
    fn what_is_in_the_right_panel_keeps_the_same_distance_from_each_edge() {
        let (left, right) = (SIDE_LEFT, SIDE_LEFT + SIDE_WIDTH);
        let grid_end = bag_cell(BAG_COLUMNS - 1).x + SLOT;
        for end in [
            grid_end,
            SIDE_FROM + 2.0 * PILL_WIDTH + 12.0,
            SIDE_BAR + 12.0,
            TREE_RIGHT + SLOT,
        ] {
            assert!((right - end - EDGE).abs() < 0.01, "{end}");
        }
        assert_eq!(bag_cell(0).x - left, EDGE);
        assert_eq!(BODY.y - PILL_TOP - PILL_HEIGHT, EDGE);
        let last = ABILITIES_TOP + ROW_PITCH * (ABILITY_ROWS - 1) as f32 + SLOT;
        assert_eq!(BODY.y - last, EDGE);
    }

    #[test]
    fn the_frame_fits_every_stage() {
        for (w, h) in [
            (1280.0, 720.0),
            (1920.0, 1080.0),
            (2560.0, 1440.0),
            (3840.0, 2160.0),
        ] {
            for character in [true, false] {
                let stage = Vec2::new(w, h);
                for scale in [0.5, 1.0, 1.5, 2.0] {
                    let (size, _) = frame_size(character, stage, scale.into());
                    assert!(size.x <= w && size.y <= h, "{size} on {stage}");
                }
            }
        }
    }
}
