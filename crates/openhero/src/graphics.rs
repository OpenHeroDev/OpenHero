//! Applies the Graphics page's renderer settings every frame: bloom, gamma,
//! the colour-blind filter, anti-aliasing, the texture anisotropy cap, the
//! prop view distance, and turning every shadow off.
//!
//! The shadow map size, cascades and distance are applied by
//! `scene_setup::sync_shadow_settings`, grass by `grass::stream`, and the
//! window settings by `viewer::display`.

use bevy::anti_alias::smaa::{Smaa, SmaaPreset};
use bevy::prelude::*;
use viewer::MainCamera;
use viewer::colorcube::{ColorblindMode, ColorblindSettings};
use viewer::swtor_bloom::PostProcessSettings;

use crate::Game;

/// Copies the settings into the resources, components and globals the
/// renderer reads. Each value is written only when it differs, so Bevy's
/// change detection stays quiet while nothing changes.
pub(crate) fn sync_graphics(
    mut commands: Commands,
    game: Res<Game>,
    mut post: ResMut<PostProcessSettings>,
    mut colorblind: ResMut<ColorblindSettings>,
    cameras: Query<(Entity, Option<&Smaa>), With<MainCamera>>,
) {
    let g = game.menu.gameplay.graphics;

    viewer::set_draw_distance_setting(g.view_distance_metres());
    viewer::set_anisotropy_cap(g.max_anisotropy());

    let wanted_post = PostProcessSettings {
        bloom: g.bloom,
        gamma: g.gamma(),
    };
    if *post != wanted_post {
        *post = wanted_post;
    }

    let mode = match g.colorblind {
        1 => ColorblindMode::Protanopia,
        2 => ColorblindMode::Deuteranopia,
        3 => ColorblindMode::Tritanopia,
        _ => ColorblindMode::Off,
    };
    if colorblind.mode != mode {
        colorblind.mode = mode;
    }

    let preset = match g.anti_aliasing {
        0 => None,
        1 => Some(SmaaPreset::Low),
        2 => Some(SmaaPreset::Medium),
        3 => Some(SmaaPreset::High),
        _ => Some(SmaaPreset::Ultra),
    };
    for (camera, smaa) in &cameras {
        match (preset, smaa) {
            (None, Some(_)) => {
                commands.entity(camera).remove::<Smaa>();
            }
            (Some(p), None) => {
                commands.entity(camera).insert(Smaa { preset: p });
            }
            (Some(p), Some(s)) if s.preset != p => {
                commands.entity(camera).insert(Smaa { preset: p });
            }
            _ => {}
        }
    }
}

/// Marks a light whose shadow map [`force_shadows_off`] turned off, so it
/// can be turned back on when shadows return.
#[derive(Component)]
pub(crate) struct ShadowsForcedOff;

/// With Shadow Quality set to Off, turns off the shadow map of every sun,
/// spot light and point light. It runs after the lighting systems each
/// frame, so it wins over them.
///
/// When shadows come back on, every light it turned off gets its shadow map
/// back. The lighting systems then turn off again the ones they do not want
/// on their next pass, and lights no system manages (such as the character
/// select sun) keep theirs.
pub(crate) fn force_shadows_off(
    mut commands: Commands,
    game: Res<Game>,
    mut directional: Query<(Entity, &mut DirectionalLight, Has<ShadowsForcedOff>)>,
    mut spots: Query<(Entity, &mut SpotLight, Has<ShadowsForcedOff>)>,
    mut points: Query<(Entity, &mut PointLight, Has<ShadowsForcedOff>)>,
) {
    let off = !game.menu.gameplay.graphics.shadows;
    let handle = |commands: &mut Commands, e: Entity, enabled: &mut bool, marked: bool| {
        if off && *enabled {
            *enabled = false;
            if !marked {
                commands.entity(e).try_insert(ShadowsForcedOff);
            }
        } else if !off && marked {
            *enabled = true;
            commands.entity(e).try_remove::<ShadowsForcedOff>();
        }
    };
    for (e, mut light, marked) in &mut directional {
        if (off && light.shadow_maps_enabled) || (!off && marked) {
            handle(&mut commands, e, &mut light.shadow_maps_enabled, marked);
        }
    }
    for (e, mut light, marked) in &mut spots {
        if (off && light.shadow_maps_enabled) || (!off && marked) {
            handle(&mut commands, e, &mut light.shadow_maps_enabled, marked);
        }
    }
    for (e, mut light, marked) in &mut points {
        if (off && light.shadow_maps_enabled) || (!off && marked) {
            handle(&mut commands, e, &mut light.shadow_maps_enabled, marked);
        }
    }
}
