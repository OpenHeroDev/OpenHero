//! Combat FX runtime: executes resolved `_FxSpec` node graphs (`.fxspec` + `.prt`).
//!
//! Each cast spawns an [`FxInstance`] running the node-graph event state machine
//! (groups, dummies, particle emitters, models, ground and character projectors,
//! point/spot lights, lightning beams, trails, and 3D-attenuated sound events).

mod action_fx;
mod appearance;
mod attach;
mod graph;
mod lightning;
mod materials;
mod particle_sim;
mod particle_trail;
mod particles;
mod place;
mod projectors_lights;
mod registry;
mod script;
mod spawn_nodes;
mod step;

pub use action_fx::{
    ActionFxQueue, ActionFxTrigger, ActionTelegraphKind, push_action_fx_events, step_action_fx,
};
pub use attach::{ABOVE_NAMEPLATE, NAMEPLATE_HEIGHT};
pub use graph::{
    FxId, FxInstance, FxStopNow, actor_fx_id, mirror_body_ids, spawn_actor_fx, spawn_actor_fx_at,
    spawn_fx, spawn_room_fx, spawn_weapon_fx, spawn_world_fx, step_fx_instances, stop_world_fx,
};
pub use appearance::{
    FxAppearances, caster_action_finished, caster_action_playing, caster_action_started,
    end_appearances, watch_activations,
};
pub use lightning::sync_stealth_and_interact_vfx;
pub use materials::{
    FxDecalOverlay, FxDecalShell, FxProjectorLayer1Scroll, FxTextureCache,
    IgnoreExternalProjectors, ProjectorDecalExt, ProjectorDecalMaterial, ProjectorDecalUniform,
    FxProjectorFresnel, ProjectorSurfaceMask, SoftParticleExt, SoftParticleMaterial,
    SoftParticleUniform, bloom_hdr_weight, pack_bloom_material_params, step_decal_shells,
    step_projector_fresnel,
};
pub use particles::{FxBeam, FxNode, FxPointLight, FxTimedMesh};
pub use registry::{
    AbilityProjectileMeta, ActiveShake, AttenuatedSoundEvent, FxAreaWind, FxCameraShake, FxCue,
    FxCues, FxLookStops, FxSoundQueue, FxStops, HitPart, ability_launches_projectile, ability_projectile_meta, apply_camera_shake, push_body_notes,
    set_ability_scripts,
};
pub use script::{FxScripts, step_scripts};
pub use step::step_fx;
pub use particle_sim::{FxParticleSystem, step_particle_systems};

/// Returns the cached `fxhuecolors.tbl` hue table loaded from `install`.
pub fn hue_table(install: &tor_vfs::Install) -> &'static swtor_world::fx_hue::FxHueTable {
    static TABLE: std::sync::OnceLock<swtor_world::fx_hue::FxHueTable> = std::sync::OnceLock::new();
    TABLE.get_or_init(|| swtor_world::fx_hue::FxHueTable::load(install))
}

/// The camera the scene is drawn for: the one marked [`viewer::MainCamera`]
/// when there is one (portraits and previews film with 3D cameras of their
/// own, and the first of them is not the player's view), else the first.
pub(crate) fn view_camera<T>(cameras: impl IntoIterator<Item = (T, bool)>) -> Option<T> {
    let mut first = None;
    for (camera, main) in cameras {
        if main {
            return Some(camera);
        }
        first.get_or_insert(camera);
    }
    first
}

// Internal cross-submodule re-exports (not part of the public crate API).
use attach::*;
use graph::{FxEvent, spawn_cue_effect};
use lightning::spawn_lightning_node;
use materials::{client_hue_stops, curve_to_four_hue_stops};
use projectors_lights::{spawn_light_node, spawn_projector_node};
use registry::{
    CAST_COUNTER, ability_scripts,
    take_body_notes,
};
use spawn_nodes::{spawn_dummy_node, spawn_emitter_node, spawn_model_node};

#[cfg(test)]
mod view_camera_tests {
    use super::view_camera;

    #[test]
    fn the_players_camera_wins_over_portrait_cameras() {
        assert_eq!(
            view_camera([("portrait", false), ("main", true), ("other", false)]),
            Some("main")
        );
        // An app with no camera marked as the player's still has one.
        assert_eq!(
            view_camera([("only", false), ("second", false)]),
            Some("only")
        );
        assert_eq!(view_camera(Vec::<(&str, bool)>::new()), None);
    }
}
