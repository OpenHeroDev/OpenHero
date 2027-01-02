//! Where everything sits in the character sheet and the inventory window, in
//! design units: SWTOR's own window measured on screenshots, with 60 units
//! from one slot to the next.

use bevy::prelude::Vec2;
use input::options::WantedSize;

use super::super::size_bar::SizeRange;

/// The character sheet's tabs stand in the frame's own dark strip, which does
/// not grow with the window. These are HUD units: from the top of the tabs to
/// the body, and the height of a tab.
pub(super) const STRIP: f32 = 53.0;
pub(super) const TAB: f32 = 36.0;
/// What the frame with the strip keeps on each side of the tabs and the body:
/// left, top, right, bottom.
pub(crate) const STRIP_INSETS: [f32; 4] = [20.0, 33.0, 22.0, 43.0];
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

/// A slot's side and the distance from one slot to the next.
pub(super) const SLOT: f32 = 51.0;
pub(super) const PITCH: f32 = 60.0;

/// The middle of the gear column.
pub(super) const GEAR_MIDDLE: f32 = 845.0;
/// The middle of the column of numbers on the left.
pub(super) const STATS_MIDDLE: f32 = 148.0;

pub(super) const BAG_COLUMNS: usize = 8;
pub(super) const BAG_ORIGIN: Vec2 = Vec2::new(1059.0, 115.0);
/// Rows of the bag that fit over the pills at the bottom.
pub(super) const BAG_ROWS: usize = 10;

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
pub(super) const TREE_RIGHT: f32 = 1479.0;

/// The distance between the rows of a tree of `rows`: SWTOR's, or less when
/// there are more rows than fit.
pub(super) fn tree_pitch(rows: usize) -> f32 {
    TREE_PITCH.min((BODY.y - TREE_TOP - SLOT * 0.5 - 6.0) / rows.saturating_sub(1).max(1) as f32)
}

pub(super) const OUTFIT_ROWS: usize = 14;
pub(super) const ABILITY_ROWS: usize = 10;
pub(super) const CURRENCY_ROWS: usize = 9;
pub(super) const DETAIL_ROWS: usize = 14;

/// The height of a row of the Sort By list, as in SWTOR's dropdowns.
pub(super) const SORT_ROW: f32 = 30.0;

/// The left top corner of bag cell `at`, counted from 0.
pub(super) fn bag_cell(at: usize) -> Vec2 {
    BAG_ORIGIN + PITCH * Vec2::new((at % BAG_COLUMNS) as f32, (at / BAG_COLUMNS) as f32)
}

/// The body of a window, in design units.
pub(super) fn design(character: bool) -> Vec2 {
    if character {
        BODY
    } else {
        Vec2::new(SIDE_WIDTH, BODY.y)
    }
}

/// The size of the frame around a window on a stage of `stage` pixels, and what
/// its size bar goes over. SWTOR draws its windows 1 to 1 on a stage 1200 high
/// and larger on a higher one. The size the player `wanted` counts on top of
/// that. The frame never leaves the stage.
pub(super) fn frame_size(character: bool, stage: Vec2, wanted: WantedSize) -> (Vec2, SizeRange) {
    use super::{CHARACTER_ID, INVENTORY_ID};
    let id = if character {
        CHARACTER_ID
    } else {
        INVENTORY_ID
    };
    let [left, top, right, bottom] = super::super::docks::insets(id);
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
        assert!(last.x < BODY.x && last.y < 736.0, "{last}");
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
