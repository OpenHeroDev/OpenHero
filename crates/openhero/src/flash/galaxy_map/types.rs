//! The plain data that the parts of the galaxy map hand to each other.
//!
//! [`MapData`] goes from the host (`galaxy_map_ui`) to the window.
//! [`MapAction`] goes back from the window to the host. [`DrawList`] goes from
//! the clips (`stage`) to the drawing code (`render`).

use std::sync::Arc;

use bevy::math::{Affine2, Rect, Vec2};

/// One region of the galaxy.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct RegionInfo {
    pub(crate) id: i64,
    pub(crate) name: String,
    /// The clip that draws it, such as `mc_regionHuttSpace`.
    pub(crate) clip: String,
    /// Where the map moves to when the region is clicked, and its scale there
    /// in percent.
    pub(crate) zoom_to: Vec2,
    pub(crate) zoom_percent: f32,
}

/// A tracked mission on a landing zone.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct MissionInfo {
    pub(crate) id: u32,
    pub(crate) title: String,
    /// The mission's category bits, as SWTOR stores them.
    pub(crate) kinds: u32,
    pub(crate) complete: bool,
}

/// A timed mission or world event on a landing zone.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct EventInfo {
    pub(crate) kind: u32,
    /// Which of its kind's icons it shows, from 1.
    pub(crate) icon: u32,
    pub(crate) title: String,
    pub(crate) description: String,
    pub(crate) seconds_left: u64,
}

/// A place to land.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct ZoneInfo {
    pub(crate) area: u64,
    pub(crate) name: String,
    pub(crate) at: Vec2,
    /// Where its label stands, 1 to 8. `None` shows no label.
    pub(crate) callout: Option<u8>,
    /// 1 a place, 2 a space battle, 3 a fleet.
    pub(crate) icon: u8,
    pub(crate) faction: u8,
    pub(crate) faction_name: String,
    pub(crate) description: String,
    pub(crate) min_level: u32,
    pub(crate) max_level: u32,
    /// Whether the character may travel here.
    pub(crate) open: bool,
    /// The whole line, such as "Distance: 1,652 Parsecs".
    pub(crate) distance: String,
    /// What the trip costs from where the player is now.
    pub(crate) cost: i64,
    /// The names of the group members here. The player's own name is first
    /// when the player is here.
    pub(crate) group: Vec<String>,
    pub(crate) missions: Vec<MissionInfo>,
    pub(crate) events: Vec<EventInfo>,
}

/// A planet, fleet, station or ship.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct PlaceInfo {
    pub(crate) area: u64,
    pub(crate) name: String,
    pub(crate) region: i64,
    pub(crate) region_name: String,
    pub(crate) at: Vec2,
    pub(crate) callout: Option<u8>,
    /// The picture's name in `/resources/gfx/galaxymap/`.
    pub(crate) image: String,
    /// The movie of its close view.
    pub(crate) movie: String,
    pub(crate) zones: Vec<ZoneInfo>,
}

/// Everything the window shows. The host makes a new one when something in it
/// changes while the map is open.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct MapData {
    pub(crate) regions: Vec<RegionInfo>,
    /// In the order the host lists them. Later places draw above earlier ones.
    pub(crate) places: Vec<PlaceInfo>,
    /// The landing zone the player is at, if it is on the map.
    pub(crate) here: Option<u64>,
    pub(crate) player: String,
    pub(crate) credits: i64,
    pub(crate) in_combat: bool,
    /// Whether the ship button offers to buy its perk instead of travelling.
    pub(crate) ship_upsell: bool,
    /// The frame of the ship button's icon for the player's class: `agent`,
    /// `bountyhunter`, `jedi`, `sith`, `smuggler` or `trooper`.
    pub(crate) ship: &'static str,
}

/// What the player did that the host has to carry out.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum MapAction {
    Close,
    /// Close the map and open or close the world map window.
    WorldMap,
    Travel(u64),
    Ship,
    /// Play one of the game's interface sounds.
    Sound(&'static str),
}

/// A point event from the mouse, in physical pixels of the window.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum MapInput {
    Move(Vec2),
    /// The left button.
    Press(Vec2),
    Release(Vec2),
    /// Notches, positive away from the player.
    Wheel(Vec2, f32),
    /// The pointer is over something above the map, or outside the window.
    Leave,
}

/// Flash's colour transform. `mul` is a factor and `add` is in 0 to 1. Both
/// apply to straight, not premultiplied, sRGB values.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct ColourChange {
    pub(crate) mul: [f32; 4],
    pub(crate) add: [f32; 4],
}

impl ColourChange {
    pub(crate) const NONE: Self = Self {
        mul: [1.0; 4],
        add: [0.0; 4],
    };

    /// This change on a clip inside a clip that has the change `outer`.
    pub(crate) fn inside(self, outer: Self) -> Self {
        let mut out = self;
        for i in 0..4 {
            out.mul[i] = self.mul[i] * outer.mul[i];
            out.add[i] = self.add[i] * outer.mul[i] + outer.add[i];
        }
        out
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub(crate) enum Blend {
    #[default]
    Normal,
    Add,
    Multiply,
    Darken,
    Lighten,
}

/// A filter of a clip. Lengths are in the clip's stage pixels before the
/// window's scale, as Flash keeps them.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Filter {
    Blur {
        blur: Vec2,
        passes: u8,
    },
    /// Flash's drop shadow, and its glow when `distance` is 0.
    Shadow {
        colour: [f32; 4],
        blur: Vec2,
        angle: f32,
        distance: f32,
        strength: f32,
        passes: u8,
    },
    /// Rows of five: red, green, blue, alpha and a constant in 0 to 255.
    Colours([f32; 20]),
}

/// A shape of the loaded movies, for [`super::movie::Library::mesh`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(crate) struct ShapeId(pub(crate) u32);

/// Pixels that the drawing code puts on the graphics card once, keyed by
/// `key`. They are straight, not premultiplied, sRGB.
#[derive(Debug)]
pub(crate) struct Pixels {
    /// Unique to these pixels while the program runs.
    pub(crate) key: u64,
    pub(crate) width: u32,
    pub(crate) height: u32,
    pub(crate) rgba: Vec<u8>,
}

/// One step of drawing, from the back to the front.
#[derive(Debug, Clone)]
pub(crate) enum DrawOp {
    Shape {
        shape: ShapeId,
        /// From the shape's own pixels to physical pixels of the window.
        at: Affine2,
        colour: ColourChange,
        blend: Blend,
    },
    /// A picture or a piece of drawn text.
    Pixels {
        pixels: Arc<Pixels>,
        /// From the unit square to physical pixels of the window.
        at: Affine2,
        colour: ColourChange,
        blend: Blend,
    },
    /// What follows is drawn on an empty layer of its own, up to the matching
    /// [`DrawOp::EndLayer`].
    BeginLayer {
        area: Rect,
    },
    /// The layer gets its filters in order, then the colour change, then is
    /// blended with what is below it. `scale` is physical pixels for each of
    /// the filters' pixels.
    EndLayer {
        filters: Vec<Filter>,
        scale: Vec2,
        colour: ColourChange,
        blend: Blend,
    },
    /// What follows shows only inside this box, up to [`DrawOp::EndCut`]. The
    /// box is exact, unlike the area of a layer. It does not go inside layers
    /// or another cut.
    BeginCut {
        area: Rect,
    },
    EndCut,
    /// What follows shapes a mask and shows no colour.
    BeginMask,
    /// What follows shows only inside the mask.
    UseMask,
    EndMask,
}

/// One picture of the whole window.
#[derive(Debug, Clone, Default)]
pub(crate) struct DrawList {
    pub(crate) ops: Vec<DrawOp>,
    /// Changes whenever the list would draw something else.
    pub(crate) revision: u64,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_outer_colour_change_applies_after_the_inner_one() {
        let inner = ColourChange {
            mul: [0.5; 4],
            add: [0.2; 4],
        };
        let outer = ColourChange {
            mul: [0.5; 4],
            add: [0.1; 4],
        };
        let both = inner.inside(outer);
        // 0.8 becomes 0.6 inside and 0.4 outside.
        assert!((0.8 * both.mul[0] + both.add[0] - 0.4).abs() < 1e-6);
    }
}
