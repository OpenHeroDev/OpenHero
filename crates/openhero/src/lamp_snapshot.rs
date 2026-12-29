//! Writes down how the lamps light the place where the player stands.
//!
//! The control socket's `lamp_snapshot` command asks for it. The file
//! `lamps.json` then holds the camera, the room, and every lit lamp with its
//! light, its shadow map and the boxes of the objects drawn into that map.

use std::path::PathBuf;

use bevy::camera::primitives::Aabb;
use bevy::camera::visibility::VisibleMeshEntities;
use bevy::pbr::{SpotLightShadowMap, SpotLightShadowProjection};
use bevy::prelude::*;
use serde_json::{Value, json};
use viewer::MainCamera;
use viewer::swtor_lights::SwtorLocalLightSource;
use viewer_lighting::{AreaLighting, RoomLamp, RoomTransition};

/// Asks for one snapshot in this folder. It is removed when the file is
/// written.
#[derive(Resource)]
pub(crate) struct LampSnapshotRequest(pub(crate) PathBuf);

/// The lamps are written after their shadow casters are known.
pub(crate) fn plugin(app: &mut App) {
    app.add_systems(
        Last,
        write_lamp_snapshot.run_if(resource_exists::<LampSnapshotRequest>),
    );
}

type Lamps<'w, 's> = Query<
    'w,
    's,
    (
        Entity,
        &'static GlobalTransform,
        &'static RoomLamp,
        &'static SwtorLocalLightSource,
        &'static ViewVisibility,
        Option<&'static SpotLight>,
        Option<&'static SpotLightShadowProjection>,
        Option<&'static VisibleMeshEntities>,
    ),
>;

fn write_lamp_snapshot(
    mut commands: Commands,
    request: Res<LampSnapshotRequest>,
    camera: Query<(&GlobalTransform, &Projection), With<MainCamera>>,
    lamps: Lamps,
    boxes: Query<(&Aabb, &GlobalTransform)>,
    suns: Query<&DirectionalLight>,
    map: Option<Res<bevy::light::DirectionalLightShadowMap>>,
    lamp_map: Option<Res<SpotLightShadowMap>>,
    (area, transition): (Option<Res<AreaLighting>>, Option<Res<RoomTransition>>),
) {
    let folder = request.0.clone();
    commands.remove_resource::<LampSnapshotRequest>();
    let room = transition
        .and_then(|now| now.active_zone)
        .and_then(|zone| Some(area.as_deref()?.zones.get(zone)?.zone.room.clone()));
    let camera = camera.single().ok().map(|(place, projection)| {
        json!({
            "position": place.translation().to_array(),
            "rotation": place.rotation().to_array(),
            "field_of_view": match projection {
                Projection::Perspective(view) => Some(view.fov),
                _ => None,
            },
        })
    });
    let lit: Vec<Value> = lamps
        .iter()
        .filter(|(_, _, lamp, ..)| lamp.fade > 0.0)
        .map(|(entity, place, lamp, source, seen, spot, view, casters)| {
            let shadow_map = spot.map(|spot| {
                json!({
                    "in_view": seen.get(),
                    "half_angle": spot.outer_angle,
                    "near": spot.shadow_map_near_z,
                    // The matrices are lists of 16 numbers, column by column.
                    "projection": view.map(|view| json!({
                        "world_from_view": view.world_from_view.to_cols_array(),
                        "clip_from_view": view.clip_from_view.to_cols_array(),
                        "orthographic": view.orthographic,
                        "constant_bias": view.constant_bias,
                        "large": view.large,
                    })),
                    "casters": casters.map(|list| caster_boxes(&list.entities, &boxes)),
                })
            });
            json!({
                "entity": entity.to_bits(),
                "room": lamp.room,
                "restricted_to_room": lamp.restrict_to_room,
                "casts_in_the_game": lamp.casts_shadows,
                "fade": lamp.fade,
                "target_fade": lamp.target_fade,
                "position": place.translation().to_array(),
                "type": source.light_type,
                "flags": source.flags,
                "colour": source.color,
                "strength": source.intensity,
                "half_box": source.half_extents.to_array(),
                "direction": source.dir.to_array(),
                "right": source.proj_right.to_array(),
                "up": source.proj_up.to_array(),
                "ramp": source.ramp_v,
                "falloff": source.falloff_v,
                "shadow_angle": source.shadow_angle,
                "shadow_map": shadow_map,
            })
        })
        .collect();
    let snapshot = json!({
        "room": room,
        "camera": camera,
        "shadow_map_pixels": map.map(|map| map.size),
        "lamp_shadow_map_pixels": lamp_map.map(|map| map.size),
        "suns_with_shadows": suns.iter().filter(|sun| sun.shadow_maps_enabled).count(),
        "lamps": lit,
    });
    let file = folder.join("lamps.json");
    let written = std::fs::create_dir_all(&folder)
        .and_then(|()| std::fs::write(&file, format!("{snapshot:#}")));
    match written {
        Ok(()) => info!("lamp snapshot: {} lamps in {}", lit.len(), file.display()),
        Err(error) => warn!("lamp snapshot: cannot write {}: {error}", file.display()),
    }
}

/// The centre and the half size in metres of each caster's box in the world.
fn caster_boxes(casters: &[Entity], boxes: &Query<(&Aabb, &GlobalTransform)>) -> Vec<Value> {
    casters
        .iter()
        .map(|&caster| {
            let Ok((aabb, place)) = boxes.get(caster) else {
                return json!({ "entity": caster.to_bits() });
            };
            let turn = place.affine().matrix3;
            let half = turn.abs() * aabb.half_extents;
            json!({
                "entity": caster.to_bits(),
                "centre": place.affine().transform_point3a(aabb.center).to_array(),
                "half": half.to_array(),
            })
        })
        .collect()
}
