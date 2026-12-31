//! Prepares the shaders of an area's unseen pieces behind the loading screen.
//!
//! The loading screen goes once the renderer has drawn complete frames, and
//! those cover only what the camera sees. A character or a room behind the
//! camera would get its shaders when the player turns round, and be invisible
//! until they are compiled. This asks for them earlier.
//!
//! The loading screen waits for every pipeline that is compiling, so it waits
//! for these too. `viewer::piece_ready` stops asking after a short time, and
//! the loading screen's own time limit holds in any case.

use bevy::prelude::*;
use viewer::piece_ready::WarmUp;

use crate::area_stream::RevealArea;
use crate::uploads::StagedUploads;

pub struct PieceLoadingPlugin;

impl Plugin for PieceLoadingPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(Update, prepare_unseen_pieces);
    }
}

/// On from the moment the area's meshes and textures are with the renderer
/// until the loading screen goes.
fn prepare_unseen_pieces(
    reveal: Option<Res<RevealArea>>,
    staged: Option<Res<StagedUploads>>,
    mut warm: ResMut<WarmUp>,
) {
    let on = reveal.is_some() && staged.is_none_or(|staged| staged.is_empty());
    warm.set_if_neq(WarmUp { on });
}
