//! Lightsaber blades made ready before they are first lit.
//!
//! The graphics driver compiles the program that draws a blade when the blade
//! is first drawn, and the blade is missing until that is done. It showed as
//! a late first blade in a fight. When a body with a weapon that has an effect
//! arrives, this draws each layer of that effect once a frame as a shape
//! without a size. Nothing shows, and the programs and the textures are ready
//! when the weapon is lit.

use std::collections::HashSet;

use bevy::camera::visibility::NoFrustumCulling;
use bevy::light::NotShadowCaster;
use bevy::prelude::*;
use viewer_bodies::driven::WeaponFxAnchor;

use super::blade::{SaberBladeMaterial, blank_blade};
use super::particle_sim::ready_layers;
use super::{FxTextureCache, SoftParticleMaterial};

/// Marks a shape that is drawn only to have its program ready.
#[derive(Component)]
pub struct ReadyShape;

/// The weapon effects that are ready.
#[derive(Resource, Default)]
pub struct ReadyBlades {
    /// Each effect's name, the weapon's colour, and whether its blade has a
    /// hue of its own.
    done: HashSet<(String, String, bool)>,
}

/// Makes the effect of one new weapon ready in a frame.
#[allow(clippy::too_many_arguments)]
pub fn ready_blades(
    mut commands: Commands,
    install: Option<Res<viewer::SharedInstall>>,
    mut state: ResMut<ReadyBlades>,
    anchors: Query<&WeaponFxAnchor>,
    shapes: Query<(), With<ReadyShape>>,
    mut cache: ResMut<FxTextureCache>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut images: ResMut<Assets<Image>>,
    mut flat: ResMut<Assets<SoftParticleMaterial>>,
    mut round: ResMut<Assets<SaberBladeMaterial>>,
    mut smears: ResMut<Assets<crate::saber_smear::SmearMaterial>>,
) {
    let Some(install) = install else {
        return;
    };
    // Leaving an area takes the shapes away.
    if shapes.is_empty() {
        state.done.clear();
    }
    let mut wanted = anchors.iter().flat_map(|a| {
        std::iter::once(&a.fx_spec)
            .chain(&a.tuning)
            .map(move |f| (a, f))
    });
    let Some((anchor, file)) = wanted.find(|(a, file)| {
        !state.done.iter().any(|(fx, colour, hued)| {
            fx == *file && *colour == a.weapon_color && *hued == a.hue_name.is_some()
        })
    }) else {
        return;
    };
    state.done.insert((
        file.clone(),
        anchor.weapon_color.clone(),
        anchor.hue_name.is_some(),
    ));
    let mut shape = commands.spawn_empty();
    // The first shape is there even for an effect without layers, so that the
    // effect is not read again in the next frame.
    let (mesh, look) = crate::saber_smear::blank();
    shape.insert((
        Mesh3d(meshes.add(mesh)),
        MeshMaterial3d(smears.add(look)),
        unseen(),
    ));
    let hues = viewer_bodies::fx::hue_table(&install.0);
    let hue = anchor.hue_name.as_deref().and_then(|name| hues.get(name));
    let Some(fx) = swtor_combat_data::fx::resolve_with_hue(
        &install.0,
        file,
        true,
        &viewer_bodies::weapon_on_params(false, anchor.hand),
        hue,
    ) else {
        return;
    };
    let layers = ready_layers(
        &fx,
        &anchor.weapon_color,
        &install,
        &mut cache,
        &mut images,
        &mut flat,
    );
    for (mesh, material) in layers {
        let as_round = flat.get(&material).and_then(SaberBladeMaterial::of);
        commands.spawn((Mesh3d(meshes.add(mesh)), MeshMaterial3d(material), unseen()));
        if let Some(material) = as_round {
            commands.spawn((
                Mesh3d(meshes.add(blank_blade())),
                MeshMaterial3d(round.add(material)),
                unseen(),
            ));
        }
    }
}

/// What every shape has besides its look.
fn unseen() -> impl Bundle {
    (
        ReadyShape,
        Name::new("ready lightsaber blade"),
        Transform::IDENTITY,
        Visibility::Visible,
        NotShadowCaster,
        NoFrustumCulling,
    )
}
