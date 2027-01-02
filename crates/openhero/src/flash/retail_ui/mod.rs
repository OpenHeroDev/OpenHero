//! SWTOR's own controls for the windows that Bevy draws.
//!
//! A window spawns ordinary interface nodes and puts a [`RetailPart`] on them,
//! which names a piece of SWTOR's interface art. The systems here put the
//! picture behind the node. It is read from the player's game files while the
//! program runs. Without the game, and until the pictures are there, a node
//! keeps the plain colours that the window gave it. Its place and its size are
//! the same in both cases.
//!
//! [`widgets`] spawns whole controls, such as buttons and sliders.

mod dress;
mod parts;
mod sheet;
#[cfg(test)]
mod tests;
pub(crate) mod widgets;

use bevy::camera::visibility::VisibilitySystems;
use bevy::prelude::*;
use bevy::ui::UiSystems;
use bevy::window::RequestRedraw;

pub(crate) use dress::{
    ControlSound, RetailControl, RetailFollows, RetailLabel, RetailPart, RetailPiece, RetailScroll,
    RetailSlider,
};
pub(crate) use parts::{
    CAN_PAY, CANNOT_PAY, DISABLED, DISABLED_ROW, GLYPHS, HEADING, Header, Look, MONEY, Part,
    PointerState, Quality, SIZE_BODY, SIZE_HEADING, SIZE_SMALL, SIZE_TITLE, TEXT, TEXT_BRIGHT,
    TITLE_BLUE, VALUE, quality_colour,
};
pub(crate) use sheet::RetailSheets;
pub(crate) use widgets::Style;

use super::galaxy_map::render::MapRenderPlugin;

/// Gives nodes with a [`RetailPart`] their art. The game and the launcher both
/// add it, and a second time does nothing.
pub(crate) struct RetailUiPlugin;

impl Plugin for RetailUiPlugin {
    fn build(&self, app: &mut App) {
        if app.world().contains_resource::<RetailSheets>() {
            return;
        }
        if !app.is_plugin_added::<MapRenderPlugin>() {
            app.add_plugins(MapRenderPlugin);
        }
        add_systems(app);
    }

    fn is_unique(&self) -> bool {
        false
    }
}

/// Everything but the drawing of the sheets. The tests use it without a
/// graphics card.
fn add_systems(app: &mut App) {
    app.init_resource::<RetailSheets>()
        .init_resource::<dress::LostArt>()
        .add_message::<RequestRedraw>()
        .add_observer(dress::note_lost_art)
        .add_systems(
            PostUpdate,
            (
                sheet::want_early,
                sheet::make_sheets,
                dress::place_knobs,
                dress::follow,
                dress::dress,
                dress::run_fades,
                dress::clear_fallbacks,
                dress::colour_labels,
            )
                .chain()
                // The windows redraw in `Update`. Their new nodes get their art
                // before anything of them shows.
                .before(UiSystems::Prepare)
                // Bevy does not say when this runs. A picture that came after it
                // would lie behind everything else for one frame, and the window
                // would flicker.
                .before(UiSystems::Stack)
                .before(VisibilitySystems::VisibilityPropagate)
                .before(bevy::asset::AssetEventSystems),
        );
}
