//! Room lighting for the OpenHero program: how a room's lighting profile
//! becomes Bevy lights, and how those lights follow the player.
//!
//! An area's lighting is read before its scene is built, into
//! [`AreaLighting`]. Each room keeps its own set of lights, worked out by
//! [`room_light`]. While the program runs, [`update_room_lighting`] finds the
//! room the camera is in and eases the ambient fill, the directional lights,
//! bloom, fog, the cubemap and the colour grading toward that room's values.
//! The placed lamps whose shadows show the most get shadow maps, and the sky
//! scene follows the camera.
//!
//! The program tells this crate where to judge the room from by writing
//! [`LightFocus`] each frame, so this crate does not need the program's game
//! state. The light levels come from `data/tuning/lighting.txt` and change
//! while the program runs.

pub mod shadow_casters;

use bevy::camera::primitives::Frustum;
use bevy::light::cluster::{ClusterConfig, ClusterFarZMode};
use bevy::light::{DirectionalLightShadowMap, SimulationLightSystems};
use bevy::math::primitives::{HalfSpace, ViewFrustum};
use bevy::pbr::{SpotLightShadowLayers, SpotLightShadowMap, SpotLightShadowProjection};
use bevy::prelude::*;
use swtor_world::regions::{EnviroRegions, SceneAir};
use viewer::MainCamera;
use viewer::tune::{Lighting, Tunable, Tuned};

/// Where the room lighting is judged from this frame, in Bevy space, and
/// whether a change of room should snap at once rather than ease. A camera
/// cut in a cutscene snaps; walking between rooms eases. `None` leaves the
/// lights as they are.
#[derive(Resource, Default)]
pub struct LightFocus(pub Option<(Vec3, bool)>);

/// The room whose lighting is up, where the program knows it by name: the
/// focus then only picks the lamps about it. `None` judges the room from the
/// focus.
#[derive(Resource, Default)]
pub struct LightRoom(pub Option<String>);

/// The render layer of things that only cast shadows. The area moves a prop
/// there when the camera cannot see it. The main camera does not draw this
/// layer, and every light that casts shadows does.
pub const SHADOW_ONLY_RENDER_LAYER: usize = 14;

/// The number of lamp shadows that means no limit. Every casting lamp within
/// reach then has a shadow, as in the game.
pub const EVERY_LAMP: usize = usize::MAX;

/// Overrides the maximum number of lamps that cast shadows at once.
/// [`EVERY_LAMP`] is no limit, and 0 turns lamp shadows off.
///
/// The graphics preset system updates this resource when the player changes
/// the shadow quality option.
#[derive(Resource, Default, Clone, Copy, Debug, PartialEq, Eq)]
pub struct LampShadowLimit(pub Option<usize>);

/// Shadow quality tier used by shaders (`0` = Low, `1` = Medium, `2` = High).
#[derive(Resource, Clone, Copy, Debug, PartialEq, Eq)]
pub struct ShadowQualityTier(pub u32);

impl Default for ShadowQualityTier {
    fn default() -> Self {
        Self(1)
    }
}

/// Whether the sun's shadows have evenly blurred edges. SWTOR's own filter
/// moves its samples by a pattern on the screen, which leaves grain.
#[derive(Resource, Clone, Copy, Debug, PartialEq, Eq)]
pub struct SmoothShadowEdges(pub bool);

impl Default for SmoothShadowEdges {
    fn default() -> Self {
        Self(true)
    }
}

/// Overrides room lighting with a neutral three-point studio rig while the
/// character creator is open.
#[derive(Resource, Default)]
pub struct StudioLighting {
    pub active: bool,
    pub facing: f32,
    /// Character-screen lighting: one directional key light and an ambient
    /// light, with no fill or rim. Holds the camera's forward direction, with
    /// the key coming from in front of the character, to the camera's left
    /// and above.
    pub css: Option<Vec3>,
}

/// Maximum sine of the vertical elevation angle (`sin(40 deg) = 0.64278`) used
/// for character primary light direction out of cutscenes, preventing steep
/// overhead room lights from casting harsh downward facial shadows.
pub const CHARACTER_LIGHT_MAX_SIN_ELEVATION: f32 = 0.64278;

/// Cinematic shadow override flags and screen-space PCF dither multiplier
/// (`shadowDitherCinematicMutiplier`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CinematicShadowFlags {
    pub force_off: bool,
    pub force_defaults: bool,
    pub force_ambient_off: bool,
    pub force_use_directional_off: bool,
    pub force_in_game_lighting: bool,
    pub dither_cinematic_multiplier: f32,
}

impl Default for CinematicShadowFlags {
    fn default() -> Self {
        Self {
            force_off: false,
            force_defaults: false,
            force_ambient_off: false,
            force_use_directional_off: false,
            force_in_game_lighting: false,
            dither_cinematic_multiplier: 0.35,
        }
    }
}

/// Camera-relative cinematic lighting rig active during conversations and
/// cutscenes, matching SWTOR's character lighting state.
#[derive(Resource, Clone, Copy, Debug, PartialEq)]
pub struct CinematicLighting {
    pub active: bool,
    /// Camera-relative horizontal angle for cutscene `lightDirModifier` (`-30.0`).
    pub cine_light_horizontal_deg: f32,
    /// Camera-relative vertical angle for cutscene `lightDirModifier` (`40.0`).
    pub cine_light_vertical_deg: f32,
    /// Horizontal offset in degrees for `cssKeyLightDirection` (`50.0`).
    pub key_horizontal_deg: f32,
    /// Vertical elevation in degrees for `cssKeyLightDirection` (`45.0`).
    pub key_vertical_deg: f32,
    /// `cssKeyLightColor` RGB (defaults to `[0.0, 0.0, 0.0]` in conversations;
    /// non-zero only when explicitly overridden, e.g. on Character Select).
    pub key_color: [f32; 3],
    /// Base room ramp multiplier written to `cssAmbientColor.w` (default `1.0`).
    pub directional_intensity: f32,
    /// Ambient fill horizontal offset in degrees (default `-30.0`).
    pub ambient_horizontal_deg: f32,
    /// Ambient fill vertical offset in degrees (default `-15.0`).
    pub ambient_vertical_deg: f32,
    /// Ambient fill RGB color (default `[0.19, 0.19, 0.22]`).
    pub ambient_color: [f32; 3],
    /// Shadow override mode during cutscenes. Defaults to `RoomDefault` so
    /// outdoor daytime cutscenes keep directional shadows.
    pub shadow_override: viewer::uber::SwtorShadowOverride,
    /// Cinematic shadow override flags and `shadowDitherCinematicMutiplier`.
    pub shadow_flags: CinematicShadowFlags,
}

impl Default for CinematicLighting {
    fn default() -> Self {
        Self {
            active: false,
            cine_light_horizontal_deg: -30.0,
            cine_light_vertical_deg: 40.0,
            key_horizontal_deg: 50.0,
            key_vertical_deg: 45.0,
            key_color: [0.0, 0.0, 0.0],
            directional_intensity: 1.0,
            ambient_horizontal_deg: -30.0,
            ambient_vertical_deg: -15.0,
            ambient_color: [0.19, 0.19, 0.22],
            shadow_override: viewer::uber::SwtorShadowOverride::RoomDefault,
            shadow_flags: CinematicShadowFlags::default(),
        }
    }
}

/// Per-shot cinematic light override (`SetCinematicLightData`).
///
/// When `enabled` is true, overrides the default cutscene camera-relative fill
/// and key parameters inside [`sync_swtor_ramp`] with full `f32` precision
/// (including `key_intensity > 1.0`) and an optional per-shot shadow override.
#[derive(Resource, Clone, Copy, Debug, PartialEq)]
pub struct CinematicLightData {
    pub enabled: bool,
    /// Unit direction pointing toward the per-shot key light in Bevy world space.
    pub key_direction: Vec3,
    /// Display RGB color of the per-shot key light.
    pub key_color: [f32; 3],
    /// Base directional intensity multiplier (`cssAmbientColor.w`, supports `> 1.0`).
    pub key_intensity: f32,
    /// Display RGB color of the per-shot ambient fill.
    pub ambient_color: [f32; 3],
    /// Shadow override mode for this shot (`RoomDefault` preserves outdoor shadows).
    pub shadow_override: viewer::uber::SwtorShadowOverride,
    /// Per-shot cinematic shadow override flags and dither multiplier.
    pub shadow_flags: CinematicShadowFlags,
}

impl Default for CinematicLightData {
    fn default() -> Self {
        Self {
            enabled: false,
            key_direction: Vec3::new(0.4, 0.7, 0.5).normalize(),
            key_color: [1.0, 0.96, 0.90],
            key_intensity: 1.0,
            ambient_color: [0.19, 0.19, 0.22],
            shadow_override: viewer::uber::SwtorShadowOverride::RoomDefault,
            shadow_flags: CinematicShadowFlags::default(),
        }
    }
}

/// Builds the CSS warm key light and cool ambient fill parameters for Character
/// Select and the standalone character creator (`studio.active == true`).
pub fn studio_cinematic_params(studio: &StudioLighting) -> viewer::uber::SwtorCinematicLightParams {
    if let Some(forward) = studio.css {
        let back = -forward.normalize_or(Vec3::NEG_Z);
        let right = forward.cross(Vec3::Y).normalize_or(Vec3::X);
        let key_dir = (back * 0.70 - right * 0.45 + Vec3::Y * 0.55).normalize_or(Vec3::Y);
        let amb_dir = (back * 0.55 + right * 0.60 - Vec3::Y * 0.20).normalize_or(Vec3::Y);
        viewer::uber::SwtorCinematicLightParams {
            enabled: true,
            key_dir: key_dir.to_array(),
            // Warm key tint matching `Color::srgb(1.0, 0.95, 0.88)` in `update_room_lighting`.
            key_color: [0.85, 0.8075, 0.748],
            ambient_dir: amb_dir.to_array(),
            // Cool blue ambient fill matching `Color::srgb(0.62, 0.72, 0.95)`.
            ambient_color: [0.186, 0.216, 0.285],
            base_weight: 0.55,
            char_light_dir: key_dir.to_array(),
            use_char_light_dir: true,
            shadow_override: viewer::uber::SwtorShadowOverride::RoomDefault,
            shadow_dither_mult: 0.35,
            ..Default::default()
        }
    } else {
        let turn = Quat::from_rotation_y(-studio.facing + std::f32::consts::PI);
        let key_dir = (turn * Vec3::new(0.45, 0.55, 0.70)).normalize_or(Vec3::Y);
        let amb_dir = (turn * Vec3::new(-0.55, -0.15, 0.60)).normalize_or(Vec3::Y);
        viewer::uber::SwtorCinematicLightParams {
            enabled: true,
            key_dir: key_dir.to_array(),
            // Warm neutral studio key (`Color::srgb(1.0, 0.96, 0.92)`).
            key_color: [0.75, 0.72, 0.69],
            ambient_dir: amb_dir.to_array(),
            // Cool neutral studio ambient (`Color::srgb(0.84, 0.87, 0.94)`).
            ambient_color: [0.21, 0.2175, 0.235],
            base_weight: 0.55,
            char_light_dir: key_dir.to_array(),
            use_char_light_dir: true,
            shadow_override: viewer::uber::SwtorShadowOverride::RoomDefault,
            shadow_dither_mult: 0.35,
            ..Default::default()
        }
    }
}

/// Clamps a character's primary light direction to at most 40 degrees vertical
/// elevation (`sin(40 deg) = 0.64278`) while preserving azimuth.
pub fn clamp_character_light_elevation(dir: Vec3) -> Vec3 {
    let d = dir.normalize_or(Vec3::Y);
    if d.y.abs() <= CHARACTER_LIGHT_MAX_SIN_ELEVATION {
        return d;
    }
    let clamped_y = CHARACTER_LIGHT_MAX_SIN_ELEVATION * d.y.signum();
    let horiz_target = (1.0 - clamped_y * clamped_y).max(0.0).sqrt();
    let xz = Vec2::new(d.x, d.z);
    let xz_len = xz.length();
    let (nx, nz) = if xz_len > 1e-4 {
        (xz.x / xz_len * horiz_target, xz.y / xz_len * horiz_target)
    } else {
        (horiz_target, 0.0)
    };
    Vec3::new(nx, clamped_y, nz).normalize_or(Vec3::Y)
}

/// Computes the world-space unit vector pointing toward a camera-relative
/// cinematic light at `(horizontal_deg, vertical_deg)`. When `flip_side` is
/// true (`dot(cam_right, room_light_dir) > 0`), mirrors the horizontal angle
/// so the cinematic fill aligns with the room's dominant light side.
pub fn cinematic_light_direction(
    cam_tf: &GlobalTransform,
    horizontal_deg: f32,
    vertical_deg: f32,
    flip_side: bool,
) -> Vec3 {
    let back = -cam_tf.forward().as_vec3();
    let right = cam_tf.right().as_vec3();
    let up = cam_tf.up().as_vec3();
    let signed_h = if flip_side {
        -horizontal_deg
    } else {
        horizontal_deg
    };
    let h = signed_h.to_radians();
    let v = vertical_deg.to_radians();
    let horiz = back * h.cos() - right * h.sin();
    (horiz * v.cos() + up * v.sin()).normalize_or(Vec3::Y)
}

/// Maps each placed collider `source_idx` in [`viewer::state::Walk`] collision
/// to its owning room name (lowercased), enabling downward floor-owner room
/// detection for players, NPCs, and cutscene cameras.
#[derive(Resource, Default, Clone, Debug)]
pub struct FloorRooms {
    pub by_collider: Vec<String>,
}

/// Casts a downward vertical ray from slightly above `pos` against world
/// collision and returns the owning room name (lowercased) of the first solid
/// placed floor surface underfoot, if any.
///
/// Terrain hits return `None` because heightmap tiles span outdoor areas rather
/// than a single indoor room.
pub fn floor_room_at<'a>(
    walk: Option<&viewer::state::Walk>,
    floor_rooms: Option<&'a FloorRooms>,
    pos: Vec3,
) -> Option<&'a str> {
    let walk = walk?;
    let floor_rooms = floor_rooms?;
    if floor_rooms.by_collider.is_empty() || walk.collision.is_empty() {
        return None;
    }
    let from = viewer::state::bevy_to_area(Vec3::new(pos.x, pos.y + 0.5, pos.z));
    let to = viewer::state::bevy_to_area(Vec3::new(pos.x, pos.y - 25.0, pos.z));
    let hit = walk.collision.segment_hit(from, to)?;
    let swtor_world::collision::Surface::Placed(bvh_idx) = hit.surface else {
        return None;
    };
    let source_idx = walk.collision.placed_source_index(bvh_idx)?;
    floor_rooms
        .by_collider
        .get(source_idx)
        .map(String::as_str)
        .filter(|room| !room.is_empty())
}

/// How far from a stage a scene's camera still counts as filming on it, in
/// metres. The exterior shot of the Esseles stands 31 m above its stage.
const STAGE_REACH_M: f32 = 60.0;

/// The zone of the stage that a scene's camera films on, for a camera that no
/// floor and no room box tells anything about.
///
/// A soundstage in space can hold no more than its stage and a floor far below
/// it, so its box does not reach the camera. The answer is `None` when the
/// camera is in some room's box. The area-wide zone does not count as a room.
fn stage_zone_at(
    zones: &[LoadedZone],
    stages: &[swtor_story::cutscene::PlacedStage],
    pos: Vec3,
) -> Option<usize> {
    let in_a_room = zones.iter().any(|z| {
        !z.zone.room.eq_ignore_ascii_case("area") && z.zone.distance(pos.to_array()) <= 0.0
    });
    if in_a_room {
        return None;
    }
    let (stage, _) = stages
        .iter()
        .map(|stage| (stage, Vec3::from_array(stage.position).distance(pos)))
        .filter(|(_, away)| *away <= STAGE_REACH_M)
        .min_by(|a, b| a.1.total_cmp(&b.1))?;
    zones
        .iter()
        .position(|z| z.zone.room.eq_ignore_ascii_case(&stage.room))
}

/// How far down the surface under a camera is looked for, in metres.
const GROUND_REACH_M: f32 = 1000.0;
/// How far up a ceiling is looked for, in metres.
const CEILING_REACH_M: f32 = 300.0;

/// Whether `pos` is out of doors, judged by the surfaces under and over it.
///
/// A room's box is only the extent of its models. The box of a sunken tomb
/// stair reaches above the open ground around it, so a box alone cannot tell
/// a camera over that ground from one on the stair. The point is outdoors
/// when both of these are true:
///
/// - The surface below it is terrain, or belongs to an outdoor room or to the
///   whole area.
/// - No indoor room has a surface above it. Over an outdoor room's own
///   floor, any surface above also counts as a roof. A ship's hull is such a
///   floor under rooms that have none of their own.
///
/// It is false when there is no surface below, or when the surface belongs
/// to an indoor room.
pub fn open_ground_at(
    walk: Option<&viewer::state::Walk>,
    floor_rooms: Option<&FloorRooms>,
    outdoor_rooms: &std::collections::HashSet<String>,
    pos: Vec3,
) -> bool {
    use swtor_world::collision::Surface;
    enum Owner {
        /// Terrain, or a model of the whole area.
        Ground,
        Outdoor,
        Indoor,
    }
    let Some(walk) = walk.filter(|w| !w.collision.is_empty()) else {
        return false;
    };
    let owner = |surface: Surface| match surface {
        Surface::Terrain => Owner::Ground,
        Surface::Placed(index) => {
            let room = walk
                .collision
                .placed_source_index(index)
                .and_then(|source| floor_rooms?.by_collider.get(source));
            match room {
                Some(room) if swtor_world::lighting::is_global_room(room) => Owner::Ground,
                Some(room) if outdoor_rooms.contains(room) => Owner::Outdoor,
                _ => Owner::Indoor,
            }
        }
        Surface::Fixed | Surface::Moving(_) => Owner::Indoor,
    };
    let meet = |from: f32, to: f32| {
        walk.collision
            .segment_hit(
                viewer::state::bevy_to_area(pos + Vec3::Y * from),
                viewer::state::bevy_to_area(pos + Vec3::Y * to),
            )
            .map(|hit| owner(hit.surface))
    };
    let below = match meet(0.5, -GROUND_REACH_M) {
        None | Some(Owner::Indoor) => return false,
        Some(below) => below,
    };
    match meet(0.5, CEILING_REACH_M) {
        None => true,
        Some(Owner::Indoor) => false,
        Some(_) => matches!(below, Owner::Ground),
    }
}

/// The lighting systems that follow the camera. They run in the lighting
/// stage, after the world stage has moved the camera and the player.
#[derive(SystemSet, Debug, Clone, PartialEq, Eq, Hash)]
pub struct LightingSet;

/// Adds the room lighting systems. The program still spawns the first
/// lights in its own setup, from [`room_light`] and the tuned values.
pub struct LightingPlugin;

impl Plugin for LightingPlugin {
    fn build(&self, app: &mut App) {
        app.add_plugins(shadow_casters::plugin)
            .init_resource::<LightFocus>()
            .init_resource::<LightRoom>()
            .init_resource::<FloorRooms>()
            .init_resource::<LampShadowLimit>()
            .init_resource::<LitLampLimit>()
            .init_resource::<ShadowQualityTier>()
            .init_resource::<SmoothShadowEdges>()
            .init_resource::<StudioLighting>()
            .init_resource::<CinematicLighting>()
            .init_resource::<CinematicLightData>()
            .init_resource::<SwtorLocalLightsUploadState>()
            .init_resource::<RegionBlend>()
            .add_systems(
                Update,
                (
                    retune_lights,
                    track_enviro_region,
                    update_room_lighting,
                    sync_swtor_ramp,
                    shadow_near_lamps,
                    sync_swtor_local_lights,
                    upload_swtor_local_lights.run_if(swtor_local_lights_pending_upload),
                    sync_skyscene,
                )
                    .chain()
                    .in_set(LightingSet),
            )
            .configure_sets(Update, LightingSet.in_set(viewer::Stage::Lighting))
            .add_systems(
                Update,
                (report_environment, settle_environment_map)
                    .in_set(viewer::Stage::Lighting)
                    .after(LightingSet),
            )
            .add_systems(
                PostUpdate,
                fit_lamp_frusta
                    .after(SimulationLightSystems::UpdateLightFrusta)
                    .before(SimulationLightSystems::CheckLightVisibility),
            );
        if let Some(render_app) = app.get_sub_app_mut(bevy::render::RenderApp) {
            render_app
                .init_resource::<SwtorShadowHintSlots>()
                .init_resource::<SwtorShadowHintCache>()
                .add_systems(
                    bevy::render::ExtractSchedule,
                    extract_swtor_shadow_hint_slots,
                )
                .add_systems(
                    bevy::render::Render,
                    patch_swtor_local_light_shadow_hints
                        .in_set(bevy::render::RenderSystems::PrepareResources)
                        .after(bevy::pbr::prepare_lights),
                );
        }
    }
}

/// A scheme's fog in the full-precision form [`viewer::uber::SwtorLightingUniform`] holds.
fn uniform_fog(air: &SceneAir) -> viewer::uber::SwtorFogParams {
    viewer::uber::SwtorFogParams {
        enabled: (air.max > 0.005 || air.min > 0.005) && air.ramp > 0.01,
        is_two_color: air.two_colour,
        near: air.near,
        far: air.far,
        sky: air.sky,
        sky_boost: air.sky_boost.max(0.0),
        start_m: (air.start * 10.0).max(1.0),
        ramp_m: (air.ramp * 10.0).max(1.0),
        min: air.min.clamp(0.0, 1.0),
        max: air.max.clamp(0.0, 1.0),
        colors_start_m: (air.colours_start * 10.0).max(0.0),
        colors_end_m: (air.colours_end * 10.0).max(0.0),
    }
}

/// A scheme's fog held to the ranges row 3 of a ramp image can store.
fn ramp_fog(air: &SceneAir) -> viewer::uber::SwtorFogParams {
    let fog = uniform_fog(air);
    viewer::uber::SwtorFogParams {
        sky_boost: fog.sky_boost.min(2.0),
        start_m: fog.start_m.min(512.0),
        ramp_m: fog.ramp_m.min(1024.0),
        colors_start_m: fog.colors_start_m.min(512.0),
        colors_end_m: fog.colors_end_m.clamp(1.0, 1024.0),
        ..fog
    }
}

/// Replaces the fog and bloom of a room's lighting values with `air`'s.
fn apply_air(uniform: &mut viewer::uber::SwtorLightingUniform, air: &SceneAir) {
    let made = viewer::uber::SwtorLightingUniform::from_room(
        [1.0; 3],
        1.0,
        0.0,
        0.0,
        uniform_fog(air),
        viewer::uber::SwtorRoomLightParams::default(),
        true,
    );
    let use_room_dir = uniform.flags_and_sky_boost.x;
    uniform.flags_and_sky_boost = made.flags_and_sky_boost;
    uniform.flags_and_sky_boost.x = use_room_dir;
    uniform.fog_near_min = made.fog_near_min;
    uniform.fog_far_max = made.fog_far_max;
    uniform.fog_sky = made.fog_sky;
    uniform.fog_distances = made.fog_distances;
    uniform.apply_bloom(air.emissive_bloom, air.bloom_cutoff, air.specular_bloom);
}

/// Replaces the fog texels in row 3 of a ramp image with `air`'s. The
/// shadow quality and room direction bytes that share the last fog texel are
/// kept, and so is the room number between the two.
fn write_ramp_air(pixels: &mut [u8], air: &SceneAir) {
    const WIDTH: usize = viewer::uber::RAMP_WIDTH;
    let fog_texels = (3 * WIDTH + 2) * 4..(3 * WIDTH + 6) * 4 + 2;
    let mut made = [0u8; WIDTH * viewer::uber::RAMP_HEIGHT * 4];
    if pixels.len() != made.len() {
        return;
    }
    viewer::uber::pack_world_row3(
        &mut made,
        [1.0; 3],
        1.0,
        0.0,
        0.0,
        ramp_fog(air),
        viewer::uber::SwtorRoomLightParams::default(),
        true,
    );
    pixels[fog_texels.clone()].copy_from_slice(&made[fog_texels]);
}

/// The environment regions of the loaded area.
#[derive(Resource, Default)]
pub struct AreaRegions(pub EnviroRegions);

/// The environment region the camera is in and how much of it applies.
#[derive(Resource, Default, Debug, PartialEq)]
pub struct RegionBlend {
    /// Which of the area's regions is active.
    region: Option<usize>,
    /// The share in steps of [`RegionBlend::STEPS`], so a still camera
    /// changes nothing.
    step: u16,
    air: Option<SceneAir>,
    /// The sky fog colour and the share of the sky it covers.
    sky_tint: [f32; 4],
}

impl RegionBlend {
    const STEPS: f32 = 256.0;

    /// Which values apply, or `None` when the room schemes stand alone.
    fn key(&self) -> Option<(usize, u16)> {
        self.region
            .filter(|_| self.step > 0)
            .map(|region| (region, self.step))
    }

    /// A room scheme's fog and bloom with the active region mixed in.
    pub fn over(&self, lighting: &swtor_world::lighting::Lighting) -> SceneAir {
        let air = SceneAir::of(lighting);
        match &self.air {
            Some(region) => air.toward(region, f32::from(self.step) / Self::STEPS),
            None => air,
        }
    }
}

/// Finds the environment region the camera is in. The studio views have
/// lighting of their own, so no region applies there.
pub fn track_enviro_region(
    regions: Option<Res<AreaRegions>>,
    area_lighting: Option<Res<AreaLighting>>,
    studio: Option<Res<StudioLighting>>,
    camera: Query<&GlobalTransform, With<MainCamera>>,
    mut blend: ResMut<RegionBlend>,
    mut search: Local<swtor_world::regions::RegionSearch>,
) {
    let regions = regions
        .as_deref()
        .filter(|r| !r.0.regions.is_empty() && area_lighting.is_some())
        .filter(|_| !studio.is_some_and(|s| s.active));
    let next = match (regions, camera.single()) {
        (Some(regions), Ok(camera)) => {
            let eye = camera.translation().to_array();
            let region = regions.0.at(eye, blend.region, &mut search);
            match region.and_then(|index| regions.0.regions.get(index)) {
                Some(found) => {
                    let step = (found.share(eye) * RegionBlend::STEPS).round();
                    let [red, green, blue] = found.air.sky;
                    let cover = found.sky_fog_share * step / RegionBlend::STEPS;
                    RegionBlend {
                        region,
                        step: step as u16,
                        air: Some(found.air),
                        sky_tint: [red, green, blue, cover],
                    }
                }
                None => RegionBlend::default(),
            }
        }
        _ => RegionBlend::default(),
    };
    blend.set_if_neq(next);
}

/// Builds the floating-point [`viewer::uber::SwtorLightingUniform`] for a
/// single room's lighting profile, retaining full `f32` precision for fog,
/// room directional light, shadow flags, and character light elevation clamping.
pub fn build_zone_lighting_uniform(
    lighting: &swtor_world::lighting::Lighting,
) -> viewer::uber::SwtorLightingUniform {
    // The game hands its shaders `rimlight_intensity * 1.15` as the rim
    // light target and `skyspec_intensity` as the sky reflection scale, with
    // no other factor.
    let rim = (lighting.rim * 1.15).max(0.0);
    let sky_refl = lighting.skyspec_intensity.max(0.0);
    // The game sets the world's diffuse light colour to plain white for a
    // ramp-lit room; the ramp texture alone sets the brightness. For a
    // three-point room the strength still scales the light, which has not
    // been checked against the game.
    let intensity = if lighting.three_point() {
        lighting.intensity.clamp(0.5, 4.0)
    } else {
        1.0
    };
    let fog = uniform_fog(&SceneAir::of(lighting));
    let (light_dir, sample_shadows) = primary_light_dir_and_shadows(lighting);
    let mut uniform = viewer::uber::SwtorLightingUniform::from_room(
        [1.0, 1.0, 1.0],
        intensity,
        rim,
        sky_refl,
        fog,
        viewer::uber::SwtorRoomLightParams {
            light_dir: light_dir.to_array(),
            use_room_dir: true,
            sample_shadows,
        },
        true,
    );
    // Out-of-cutscene character light elevation clamp (40 degrees) for NPCs
    // bound directly to this room's lighting buffer.
    uniform.apply_cinematic(viewer::uber::SwtorCinematicLightParams {
        char_light_dir: clamp_character_light_elevation(light_dir).to_array(),
        use_char_light_dir: true,
        ..Default::default()
    });
    uniform.apply_cloud(cloud_params_for(&lighting.scrolling, None));
    uniform.apply_bloom(
        lighting.emissive_bloom,
        lighting.bloom_cutoff,
        lighting.specular_bloom,
    );
    uniform
}

/// The cloud-shadow settings of one scheme, with its current scroll
/// offsets and their speeds. A scheme with no running scroll yet uses zero
/// offsets and stands still.
pub fn cloud_params_for(
    scrolling: &swtor_world::lighting::ScrollingLight,
    scroll: Option<&swtor_world::lighting::CloudScroll>,
) -> viewer::uber::SwtorCloudParams {
    let (offset, speed) = scroll.map_or(([0.0; 4], [0.0; 4]), |c| (c.offset, c.speed));
    viewer::uber::SwtorCloudParams {
        enabled: scrolling.enabled,
        offset_u: offset[0],
        offset_v: offset[1],
        mask_offset_u: offset[2],
        mask_offset_v: offset[3],
        speed,
        tile_rate: scrolling.tile_rate,
        mask_tile_rate: scrolling.mask_tile_rate,
        contrast: scrolling.final_contrast,
        brightness: scrolling.final_brightness,
    }
}

/// Packs a single room's 2D ramp samples into the 64x4 RGBA8 ramp curve buffer
/// consumed by `swtor_lighting.wgsl`. Only a `textured` room is shaded by the
/// samples of the ramp it names. The game makes the ramp of every other room
/// from the room's colours.
pub fn build_zone_ramp_pixels(
    lighting: &swtor_world::lighting::Lighting,
    shadow_samples: Option<&[[f32; 3]]>,
    lit_samples: Option<&[[f32; 3]]>,
) -> Vec<u8> {
    let mut pixels = if lighting.takes_ramp() {
        viewer::uber::build_ramp_curve_pixels(
            shadow_samples,
            lit_samples,
            lighting.front,
            lighting.side,
            lighting.back,
        )
    } else {
        viewer::uber::build_three_colour_ramp_pixels(lighting.front, lighting.side, lighting.back)
    };
    // The world shaders read their room parameters, diffuse tint and fog from
    // row 3 of this ramp, so it is packed with the same values and scaling the
    // git branch used. Characters read the full-precision copies in
    // `SwtorLightingUniform` instead.
    let rim = (lighting.rim * 0.65).clamp(0.0, 2.0);
    let sky_refl = (lighting.skyspec_intensity * 0.45).clamp(0.0, 2.0);
    let intensity = lighting.intensity.clamp(0.5, 2.0);
    let fog = ramp_fog(&SceneAir::of(lighting));
    let (light_dir, sample_shadows) = primary_light_dir_and_shadows(lighting);
    viewer::uber::pack_world_row3(
        &mut pixels,
        [1.0, 1.0, 1.0],
        intensity,
        rim,
        sky_refl,
        fog,
        viewer::uber::SwtorRoomLightParams {
            light_dir: light_dir.to_array(),
            use_room_dir: true,
            sample_shadows,
        },
        true,
    );
    pixels
}

/// The room whose scheme lights the surfaces that belong to no room: the
/// first one with a sun, or else the area as a whole.
///
/// A room without a scheme of its own, such as one that only holds sounds, is
/// lit by the area's scheme. It never stands for the area. The zone that
/// spans the whole area does, when there is one.
fn outdoor_zone(area_lighting: &AreaLighting) -> Option<&LoadedZone> {
    let zones = &area_lighting.zones;
    let whole_area = zones
        .iter()
        .find(|zone| zone.zone.room.eq_ignore_ascii_case("area"));
    match zones
        .iter()
        .find(|zone| has_outdoor_sun(&zone.zone.lighting))
    {
        Some(sunlit) if sunlit.zone.lighting.is_area_scheme() => whole_area.or(Some(sunlit)),
        Some(sunlit) => Some(sunlit),
        None => whole_area,
    }
}

/// The scheme that lights the surfaces that belong to no room.
fn outdoor_scheme(area_lighting: &AreaLighting) -> &swtor_world::lighting::Lighting {
    outdoor_zone(area_lighting).map_or(&area_lighting.lighting, |zone| &zone.zone.lighting)
}

/// The number the shaders know a lighting zone by. Zero stands for no room.
fn room_number_at(zone: usize) -> u32 {
    (zone as u32 + 1).min(viewer::swtor_lights::MAX_ROOM_NUMBER)
}

/// Writes a room's number into its lighting values and into its ramp, which
/// world surfaces read. The shaders compare it with
/// the room a lamp is restricted to.
fn set_room_number(
    uniform: &mut viewer::uber::SwtorLightingUniform,
    pixels: &mut [u8],
    number: u32,
) {
    uniform.diffuse_tint.w = 1.0 + number as f32;
    let texel = (3 * viewer::uber::RAMP_WIDTH + 8) * 4;
    if let Some(bytes) = pixels.get_mut(texel..texel + 2) {
        bytes.copy_from_slice(&(number as u16).to_le_bytes());
    }
}

/// Builds per-room 64x4 ramp textures and floating-point [`SwtorLightingUniform`]
/// buffers for every lighting zone in `area_lighting`, plus the outdoor fallback
/// used by terrain, grass, water, and outdoor props.
pub fn build_room_ramps(
    area_lighting: &AreaLighting,
    images: &mut Assets<Image>,
) -> viewer::uber::SwtorRoomRamps {
    let default_cloud = images.add(viewer::uber::default_cloud_image());
    let mut by_room = std::collections::HashMap::with_capacity(area_lighting.zones.len());
    let mut by_room_uniform = std::collections::HashMap::with_capacity(area_lighting.zones.len());
    for (index, zone) in area_lighting.zones.iter().enumerate() {
        let mut pixels = build_zone_ramp_pixels(
            &zone.zone.lighting,
            zone.ramp_shadow.as_deref(),
            zone.ramp.as_deref(),
        );
        let mut uniform = build_zone_lighting_uniform(&zone.zone.lighting);
        set_room_number(&mut uniform, &mut pixels, room_number_at(index));
        let handle = viewer::uber::SwtorRoomHandle {
            ramp: images.add(viewer::uber::make_ramp_image(pixels)),
            lighting: images.add(uniform.to_image()),
            cloud_texture: zone
                .cloud_texture
                .clone()
                .unwrap_or_else(|| default_cloud.clone()),
            cloud_mask_texture: zone
                .cloud_mask_texture
                .clone()
                .unwrap_or_else(|| default_cloud.clone()),
        };
        let key = zone.zone.room.to_ascii_lowercase();
        by_room.insert(key.clone(), handle);
        by_room_uniform.insert(key, uniform);
    }
    // Surfaces without a room of their own use the outdoor scheme. They get
    // their own images, because they carry no room number and so take the
    // light of every lamp in reach.
    let zone = outdoor_zone(area_lighting);
    let (shadow_samples, lit_samples, cloud, cloud_mask) = match zone {
        Some(zone) => (
            zone.ramp_shadow.as_deref(),
            zone.ramp.as_deref(),
            &zone.cloud_texture,
            &zone.cloud_mask_texture,
        ),
        None => (
            area_lighting.ramp_shadow.as_deref(),
            area_lighting.ramp.as_deref(),
            &area_lighting.cloud_texture,
            &area_lighting.cloud_mask_texture,
        ),
    };
    let scheme = outdoor_scheme(area_lighting);
    let pixels = build_zone_ramp_pixels(scheme, shadow_samples, lit_samples);
    let outdoor_uniform = build_zone_lighting_uniform(scheme);
    let outdoor = viewer::uber::SwtorRoomHandle {
        ramp: images.add(viewer::uber::make_ramp_image(pixels)),
        lighting: images.add(outdoor_uniform.to_image()),
        cloud_texture: cloud.clone().unwrap_or_else(|| default_cloud.clone()),
        cloud_mask_texture: cloud_mask.clone().unwrap_or(default_cloud),
    };
    viewer::uber::SwtorRoomRamps {
        outdoor,
        by_room,
        outdoor_uniform,
        by_room_uniform,
    }
}

/// Resolves the per-room [`viewer::uber::SwtorRoomHandle`] for an NPC entity
/// from an optional room name hint or its Bevy world position, falling back to
/// `room_ramps.outdoor` when no room zone matches.
pub fn resolve_npc_room_handle(
    room_hint: Option<&str>,
    world_pos: Vec3,
    area_lighting: Option<&AreaLighting>,
    room_ramps: &viewer::uber::SwtorRoomRamps,
) -> viewer::uber::SwtorRoomHandle {
    if let Some(room) = room_hint
        && !room.is_empty()
        && room_ramps.by_room.contains_key(&room.to_ascii_lowercase())
    {
        return room_ramps.for_room(room);
    }
    if let Some(al) = area_lighting
        && let Some(idx) = swtor_world::lighting::zone_at_iter(
            al.zones.iter().map(|z| &z.zone),
            world_pos.to_array(),
        )
        && let Some(zone) = al.zones.get(idx)
    {
        return room_ramps.for_room(&zone.zone.room);
    }
    room_ramps.outdoor.clone()
}

/// The lighting of the room a placed object stands in, such as a console or a
/// chest. `room_hint` is the room whose file places it, when that is known.
///
/// An object is often placed by a room that only holds spawners and is lit by
/// the area's scheme because it names none. Such a room says nothing about
/// the light where the object stands, so a room with a scheme of its own
/// whose bounds hold the object comes first. Without one, the answer is
/// [`resolve_npc_room_handle`]'s.
pub fn resolve_placeable_room_handle(
    room_hint: Option<&str>,
    world_pos: Vec3,
    area_lighting: Option<&AreaLighting>,
    room_ramps: &viewer::uber::SwtorRoomRamps,
) -> viewer::uber::SwtorRoomHandle {
    /// How far outside a room's bounds an object on its floor or wall can
    /// be, in metres. The bounds go by where the room's models stand.
    const EDGE: f32 = 0.5;
    if let Some(area) = area_lighting {
        let own: Vec<&swtor_world::lighting::RoomZone> = area
            .zones
            .iter()
            .map(|zone| &zone.zone)
            .filter(|zone| !zone.lighting.is_area_scheme())
            .collect();
        if let Some(room) = room_hint
            && let Some(zone) = own.iter().find(|zone| zone.room.eq_ignore_ascii_case(room))
        {
            return room_ramps.for_room(&zone.room);
        }
        let point = world_pos.to_array();
        let around: Vec<&swtor_world::lighting::RoomZone> = own
            .into_iter()
            .filter(|zone| zone.distance(point) <= EDGE)
            .collect();
        if let Some(index) = swtor_world::lighting::zone_at_iter(around.iter().copied(), point) {
            return room_ramps.for_room(&around[index].room);
        }
    }
    resolve_npc_room_handle(room_hint, world_pos, area_lighting, room_ramps)
}

/// Resolves the active CSS/cinematic lighting parameters from studio mode,
/// per-shot [`CinematicLightData`] overrides, [`CinematicLighting`], camera
/// transform, and the active room's primary light direction.
pub fn resolve_cinematic_params(
    studio: Option<&StudioLighting>,
    cine_override: Option<&CinematicLightData>,
    cinematic: Option<&CinematicLighting>,
    cam_tf: Option<&GlobalTransform>,
    active_room_light_dir: Vec3,
) -> viewer::uber::SwtorCinematicLightParams {
    if let Some(studio) = studio
        && studio.active
    {
        return studio_cinematic_params(studio);
    }
    if let Some(ov) = cine_override
        && ov.enabled
    {
        let key_dir = ov.key_direction.normalize_or(Vec3::Y);
        let amb_dir = if let Some(tf) = cam_tf {
            let flip = tf.right().as_vec3().dot(key_dir) > 0.0;
            cinematic_light_direction(tf, -30.0, -15.0, flip)
        } else {
            Vec3::new(-key_dir.x, -0.25, -key_dir.z).normalize_or(Vec3::Y)
        };
        let effective_shadow = if ov.shadow_flags.force_off {
            viewer::uber::SwtorShadowOverride::ForceOff
        } else if ov.shadow_flags.force_defaults {
            viewer::uber::SwtorShadowOverride::RoomDefault
        } else {
            ov.shadow_override
        };
        return viewer::uber::SwtorCinematicLightParams {
            enabled: !ov.shadow_flags.force_in_game_lighting,
            key_dir: key_dir.to_array(),
            key_color: ov.key_color,
            ambient_dir: amb_dir.to_array(),
            ambient_color: ov.ambient_color,
            base_weight: ov.key_intensity.max(0.0),
            char_light_dir: key_dir.to_array(),
            use_char_light_dir: !ov.shadow_flags.force_use_directional_off,
            shadow_override: effective_shadow,
            force_ambient_off: ov.shadow_flags.force_ambient_off,
            force_use_directional_off: ov.shadow_flags.force_use_directional_off,
            force_in_game_lighting: ov.shadow_flags.force_in_game_lighting,
            shadow_dither_mult: ov.shadow_flags.dither_cinematic_multiplier,
            ..Default::default()
        };
    }
    if let Some(cine) = cinematic
        && cine.active
        && let Some(cam_tf) = cam_tf
    {
        let flip_side = cam_tf.right().as_vec3().dot(active_room_light_dir) > 0.0;
        let char_light_dir = cinematic_light_direction(
            cam_tf,
            cine.cine_light_horizontal_deg,
            cine.cine_light_vertical_deg,
            false,
        );
        let key_dir = cinematic_light_direction(
            cam_tf,
            cine.key_horizontal_deg,
            cine.key_vertical_deg,
            flip_side,
        );
        let amb_dir = cinematic_light_direction(
            cam_tf,
            cine.ambient_horizontal_deg,
            cine.ambient_vertical_deg,
            flip_side,
        );
        let effective_shadow = if cine.shadow_flags.force_off {
            viewer::uber::SwtorShadowOverride::ForceOff
        } else if cine.shadow_flags.force_defaults {
            viewer::uber::SwtorShadowOverride::RoomDefault
        } else {
            cine.shadow_override
        };
        return viewer::uber::SwtorCinematicLightParams {
            enabled: !cine.shadow_flags.force_in_game_lighting,
            key_dir: key_dir.to_array(),
            key_color: cine.key_color,
            ambient_dir: amb_dir.to_array(),
            ambient_color: cine.ambient_color,
            base_weight: cine.directional_intensity.max(0.0),
            char_light_dir: char_light_dir.to_array(),
            use_char_light_dir: !cine.shadow_flags.force_use_directional_off,
            shadow_override: effective_shadow,
            force_ambient_off: cine.shadow_flags.force_ambient_off,
            force_use_directional_off: cine.shadow_flags.force_use_directional_off,
            force_in_game_lighting: cine.shadow_flags.force_in_game_lighting,
            shadow_dither_mult: cine.shadow_flags.dither_cinematic_multiplier,
            ..Default::default()
        };
    }
    viewer::uber::SwtorCinematicLightParams {
        char_light_dir: clamp_character_light_elevation(active_room_light_dir).to_array(),
        use_char_light_dir: true,
        ..Default::default()
    }
}

#[derive(Default)]
pub struct RampSyncState {
    last_state: Option<(bool, Option<usize>)>,
    target_pixels: Vec<u8>,
    target_uniform: viewer::uber::SwtorLightingUniform,
    settled: bool,
    last_cine_params: Option<viewer::uber::SwtorCinematicLightParams>,
    /// The running cloud scroll of each scheme with scrolling clouds, by
    /// lower-case room name. The area-wide scheme uses the empty name.
    clouds: std::collections::HashMap<String, swtor_world::lighting::CloudScroll>,
    /// The schemes of the area whose clouds scroll. `None` until they are
    /// looked up, which happens again when the area's lighting changes.
    cloud_schemes: Option<Vec<CloudScheme>>,
    /// Pre-indexed `lowercase_room_name -> zone_idx` rebuilt on area load.
    room_zone_index: std::collections::HashMap<String, usize>,
    /// What each room's lighting buffer was last given, so a room whose
    /// clouds do not scroll is not sent to the GPU again every frame.
    room_written:
        std::collections::HashMap<bevy::asset::AssetId<Image>, viewer::uber::SwtorLightingUniform>,
    last_outdoor_written: Option<viewer::uber::SwtorLightingUniform>,
    last_final_written: Option<viewer::uber::SwtorLightingUniform>,
    last_shadow_tier: Option<u32>,
    /// The environment region share the images were last written with.
    last_region: Option<(usize, u16)>,
}

/// One scheme with scrolling clouds.
#[derive(Debug, PartialEq)]
struct CloudScheme {
    /// Its key in [`RampSyncState::clouds`].
    key: String,
    /// The place of its room in [`AreaLighting::zones`]. `None` is the
    /// area-wide scheme.
    zone: Option<usize>,
}

/// The schemes of an area whose clouds scroll. Each room name is in the list
/// once, so a room listed twice is stepped once.
fn cloud_schemes(area: &AreaLighting) -> Vec<CloudScheme> {
    let mut found: Vec<CloudScheme> = Vec::new();
    if area.lighting.scrolling.enabled {
        found.push(CloudScheme {
            key: String::new(),
            zone: None,
        });
    }
    for (index, zone) in area.zones.iter().enumerate() {
        if !zone.zone.lighting.scrolling.enabled {
            continue;
        }
        let key = zone.zone.room.to_ascii_lowercase();
        if !found.iter().any(|known| known.key == key) {
            found.push(CloudScheme {
                key,
                zone: Some(index),
            });
        }
    }
    found
}

/// Writes the `Vec4` fields of `u` directly into `image.data` in-place,
/// avoiding a per-update `Vec<u8>` allocation.
fn write_lighting_uniform_in_place(u: &viewer::uber::SwtorLightingUniform, image: &mut Image) {
    let texels = u.texels();
    let data = image.data.get_or_insert_default();
    data.resize(texels.len() * 16, 0);
    for (i, v) in texels.iter().enumerate() {
        let off = i * 16;
        let a = v.to_array();
        data[off..off + 4].copy_from_slice(&a[0].to_le_bytes());
        data[off + 4..off + 8].copy_from_slice(&a[1].to_le_bytes());
        data[off + 8..off + 12].copy_from_slice(&a[2].to_le_bytes());
        data[off + 12..off + 16].copy_from_slice(&a[3].to_le_bytes());
    }
}

/// The byte that `swtor_shadow_tier` in `swtor_lighting.wgsl` turns back into
/// the shadow tier. Tiers 3 to 5 are tiers 0 to 2 with smooth shadow edges. A
/// new ramp holds 0, so 0 has to be Medium.
fn shadow_quality_row3_byte(tier: u32) -> u8 {
    let code = match tier {
        0 => 1,
        2 => 2,
        3 => 4,
        4 => 3,
        5 => 5,
        _ => 0,
    };
    code * 51
}

/// Keeps the shared [`viewer::uber::SwtorRampTexture`] and floating-point
/// [`viewer::uber::SwtorLightingUniform`] smoothly blended toward the active
/// room's `EnviroScheme` ramp (or studio lighting while the character creator
/// or Character Select is open) for the player character and dynamic entities.
#[allow(clippy::too_many_arguments)]
pub fn sync_swtor_ramp(
    time: Res<Time>,
    studio: Option<Res<StudioLighting>>,
    cinematic: Option<Res<CinematicLighting>>,
    cine_override: Option<Res<CinematicLightData>>,
    (shadow_tier, smooth_edges): (
        Option<Res<ShadowQualityTier>>,
        Option<Res<SmoothShadowEdges>>,
    ),
    camera: Query<&GlobalTransform, With<MainCamera>>,
    area_lighting: Option<Res<AreaLighting>>,
    transition: Option<Res<RoomTransition>>,
    ramp_tex: Option<Res<viewer::uber::SwtorRampTexture>>,
    room_ramps: Option<Res<viewer::uber::SwtorRoomRamps>>,
    region: Option<Res<RegionBlend>>,
    mut images: ResMut<Assets<Image>>,
    mut sync_state: Local<RampSyncState>,
) {
    let Some(ramp_tex) = ramp_tex else {
        return;
    };
    let in_studio = studio.as_deref().is_some_and(|s| s.active);
    let active_zone = transition.as_deref().and_then(|t| t.active_zone);
    let area_changed = area_lighting.as_ref().is_some_and(|al| al.is_changed());
    let ramps_changed = room_ramps.as_ref().is_some_and(|r| r.is_changed());
    let smooth = smooth_edges.is_some_and(|s| s.0);
    let tier = shadow_tier.as_deref().map_or(1, |t| t.0.min(2)) + if smooth { 3 } else { 0 };
    let tier_changed = sync_state.last_shadow_tier != Some(tier);
    // Sync the shadow quality tier byte in row 3, texel 6, blue of every
    // per-room ramp image only when the tier, room ramps, or area changes.
    if (tier_changed || ramps_changed || area_changed)
        && let Some(ramps) = room_ramps.as_deref()
    {
        let idx = (3 * viewer::uber::RAMP_WIDTH + 6) * 4 + 2;
        let byte = shadow_quality_row3_byte(tier);
        let handles = ramps
            .by_room
            .values()
            .map(|h| &h.ramp)
            .chain(std::iter::once(&ramps.outdoor.ramp));
        for handle in handles {
            let stale = images
                .get(handle)
                .and_then(|img| img.data.as_ref())
                .and_then(|data| data.get(idx))
                .is_some_and(|&current| current != byte);
            if stale
                && let Some(mut img) = images.get_mut(handle)
                && let Some(data) = img.data.as_mut()
            {
                data[idx] = byte;
            }
        }
    }
    if !in_studio && area_lighting.is_none() {
        sync_state.last_state = None;
        sync_state.room_zone_index.clear();
        sync_state.cloud_schemes = None;
        sync_state.settled = true;
        return;
    }
    let state = (in_studio, active_zone);
    // The game switches to the next room's scheme at once, with no blend, so
    // any change of room (or of studio lighting) replaces the ramp and the
    // lighting buffer in one frame.
    let snap = area_changed || sync_state.last_state != Some(state);
    let active_scrolling = if in_studio {
        None
    } else {
        area_lighting.as_deref().map(|al| {
            active_zone
                .and_then(|idx| al.zones.get(idx))
                .map(|z| {
                    (
                        &z.zone.lighting.scrolling,
                        &z.cloud_texture,
                        &z.cloud_mask_texture,
                    )
                })
                .unwrap_or((
                    &al.lighting.scrolling,
                    &al.cloud_texture,
                    &al.cloud_mask_texture,
                ))
        })
    };
    // Step the cloud scroll of every scheme that has scrolling clouds, once
    // a frame. A scheme starts its scroll from the clock time on the first
    // frame it is seen, as the game does when a scheme becomes active.
    if area_changed || area_lighting.is_none() {
        sync_state.clouds.clear();
        sync_state.cloud_schemes = None;
        sync_state.room_zone_index.clear();
        sync_state.room_written.clear();
        sync_state.last_outdoor_written = None;
        sync_state.last_final_written = None;
    }
    if sync_state.room_zone_index.is_empty()
        && let Some(al) = area_lighting.as_deref()
    {
        sync_state.room_zone_index.reserve(al.zones.len());
        for (idx, z) in al.zones.iter().enumerate() {
            sync_state
                .room_zone_index
                .entry(z.zone.room.to_ascii_lowercase())
                .or_insert(idx);
        }
    }
    let mut any_scrolling = false;
    // The shaders move the clouds by this clock. A picture of numbers is only
    // written again when its clouds would be in the wrong place, for example
    // because their speed has changed or because the clock has started again.
    let clock = time.elapsed_secs_wrapped();
    if let Some(al) = area_lighting.as_deref() {
        let now = time.elapsed_secs_f64();
        let dt = time.delta_secs_f64();
        let RampSyncState {
            cloud_schemes: schemes,
            clouds,
            ..
        } = &mut *sync_state;
        for scheme in schemes.get_or_insert_with(|| cloud_schemes(al)) {
            let lighting = scheme
                .zone
                .and_then(|index| al.zones.get(index))
                .map_or(&al.lighting, |zone| &zone.zone.lighting);
            any_scrolling = true;
            if !clouds.contains_key(&scheme.key) {
                clouds.insert(scheme.key.clone(), Default::default());
            }
            if let Some(scroll) = clouds.get_mut(&scheme.key) {
                scroll.advance(&lighting.scrolling, now, dt);
            }
        }
    }
    // The area-wide scheme has the empty name.
    let active_room = active_zone
        .filter(|_| !in_studio)
        .and_then(|idx| area_lighting.as_deref()?.zones.get(idx))
        .map_or("", |z| z.zone.room.as_str());

    if area_changed || sync_state.last_state != Some(state) {
        if in_studio {
            let mut studio_pixels = viewer::uber::build_ramp_curve_pixels(
                None,
                None,
                [1.0, 0.96, 0.92],
                [0.48, 0.50, 0.54],
                [0.24, 0.27, 0.33],
            );
            viewer::uber::pack_world_row3(
                &mut studio_pixels,
                [1.0, 1.0, 1.0],
                1.0,
                0.55,
                0.30,
                viewer::uber::SwtorFogParams::default(),
                viewer::uber::SwtorRoomLightParams::default(),
                false,
            );
            sync_state.target_pixels = studio_pixels;
            sync_state.target_uniform = viewer::uber::SwtorLightingUniform::from_room(
                [1.0, 1.0, 1.0],
                1.0,
                0.45,
                0.25,
                viewer::uber::SwtorFogParams::default(),
                viewer::uber::SwtorRoomLightParams::default(),
                true,
            );
        } else {
            let Some(area_lighting) = area_lighting.as_deref() else {
                return;
            };
            let (lighting, shadow_samples, lit_samples, cloud_h, mask_h) = if let Some(idx) =
                active_zone
                && let Some(zone) = area_lighting.zones.get(idx)
            {
                (
                    &zone.zone.lighting,
                    zone.ramp_shadow.as_deref(),
                    zone.ramp.as_deref(),
                    zone.cloud_texture.as_ref(),
                    zone.cloud_mask_texture.as_ref(),
                )
            } else {
                (
                    &area_lighting.lighting,
                    area_lighting.ramp_shadow.as_deref(),
                    area_lighting.ramp.as_deref(),
                    area_lighting.cloud_texture.as_ref(),
                    area_lighting.cloud_mask_texture.as_ref(),
                )
            };
            sync_state.target_pixels =
                build_zone_ramp_pixels(lighting, shadow_samples, lit_samples);
            sync_state.target_uniform = build_zone_lighting_uniform(lighting);
            // Every character and moving thing shares these values, in whatever
            // room it stands, so they carry no room number. With the player's
            // number, people in the next room would lose their own lamps.
            // Copy the active room's cloud and cloud-mask textures into the
            // shared `SwtorRampTexture` images used by player/dynamic meshes.
            let cloud_src = cloud_h
                .and_then(|h| images.get(h))
                .cloned()
                .unwrap_or_else(viewer::uber::default_cloud_image);
            if let Some(mut dst) = images.get_mut(&ramp_tex.cloud_texture) {
                *dst = cloud_src;
            }
            let mask_src = mask_h
                .and_then(|h| images.get(h))
                .cloned()
                .unwrap_or_else(viewer::uber::default_cloud_image);
            if let Some(mut dst) = images.get_mut(&ramp_tex.cloud_mask_texture) {
                *dst = mask_src;
            }
        }
        sync_state.last_state = Some(state);
        sync_state.settled = false;
    }

    let active_room_light_dir = area_lighting
        .as_deref()
        .map(|al| {
            let lighting = active_zone
                .and_then(|idx| al.zones.get(idx))
                .map(|z| &z.zone.lighting)
                .unwrap_or(&al.lighting);
            primary_light_dir_and_shadows(lighting).0
        })
        .unwrap_or(Vec3::Y);
    let cam_tf = camera.single().ok();
    let cine_params = resolve_cinematic_params(
        studio.as_deref(),
        cine_override.as_deref(),
        cinematic.as_deref(),
        cam_tf,
        active_room_light_dir,
    );

    let cine_changed = sync_state.last_cine_params != Some(cine_params);
    let blend = region
        .as_deref()
        .filter(|b| !in_studio && b.key().is_some());
    let region_key = blend.and_then(RegionBlend::key);
    let region_changed = sync_state.last_region != region_key;
    if sync_state.target_pixels.is_empty()
        || (sync_state.settled
            && !cine_changed
            && !any_scrolling
            && !tier_changed
            && !ramps_changed
            && !region_changed)
    {
        return;
    }
    sync_state.last_cine_params = Some(cine_params);
    sync_state.last_shadow_tier = Some(tier);
    sync_state.last_region = region_key;

    // World surfaces read their fog from row 3 of their room's ramp, so an
    // environment region is mixed into every room's ramp. A new set of ramps
    // starts without it.
    if (region_changed || (region_key.is_some() && (ramps_changed || area_changed)))
        && let Some(ramps) = room_ramps.as_deref()
        && let Some(al) = area_lighting.as_deref()
    {
        let rooms = ramps.by_room.iter().filter_map(|(room, handle)| {
            let zone = al.zones.get(*sync_state.room_zone_index.get(room)?)?;
            Some((&handle.ramp, &zone.zone.lighting))
        });
        for (handle, lighting) in rooms.chain([(&ramps.outdoor.ramp, outdoor_scheme(al))]) {
            let air = blend.map_or_else(|| SceneAir::of(lighting), |b| b.over(lighting));
            if let Some(mut image) = images.get_mut(handle)
                && let Some(data) = image.data.as_mut()
            {
                write_ramp_air(data, &air);
            }
        }
    }

    // Sync active cutscene/CSS lighting and scrolling cloud offsets into
    // per-room buffers so world geometry and NPCs bound to their owning room's
    // ramp receive live scrolling cloud shadows and cutscene fill.
    if (cine_changed || any_scrolling || tier_changed || ramps_changed || region_changed)
        && let Some(ramps) = room_ramps.as_deref()
    {
        let only_clouds = !(cine_changed || tier_changed || ramps_changed || region_changed);
        for (room_key, handle) in &ramps.by_room {
            // When only the clouds moved, a room without them keeps the values
            // it was last given.
            if only_clouds
                && !sync_state.clouds.contains_key(room_key)
                && sync_state.room_written.contains_key(&handle.lighting.id())
            {
                continue;
            }
            if let Some(base_u) = ramps.by_room_uniform.get(room_key)
                && images.contains(&handle.lighting)
            {
                let mut u = *base_u;
                u.set_shadow_quality_tier(tier);
                if let Some(al) = area_lighting.as_deref()
                    && let Some(&zone_idx) = sync_state.room_zone_index.get(room_key)
                    && let Some(zone) = al.zones.get(zone_idx)
                {
                    let scroll = sync_state.clouds.get(room_key);
                    u.apply_cloud(cloud_params_for(&zone.zone.lighting.scrolling, scroll));
                    u.start_clouds_at(clock);
                    if let Some(blend) = blend {
                        apply_air(&mut u, &blend.over(&zone.zone.lighting));
                    }
                }
                if cine_params.enabled {
                    u.apply_cinematic(cine_params);
                }
                let id = handle.lighting.id();
                let written = sync_state.room_written.get(&id);
                if !written.is_some_and(|written| written.looks_like(&u, clock))
                    && let Some(mut image) = images.get_mut(id)
                {
                    write_lighting_uniform_in_place(&u, &mut image);
                    sync_state.room_written.insert(id, u);
                }
            }
        }
        let mut u = ramps.outdoor_uniform;
        u.set_shadow_quality_tier(tier);
        if let Some(al) = area_lighting.as_deref() {
            let scroll = sync_state.clouds.get("");
            u.apply_cloud(cloud_params_for(&al.lighting.scrolling, scroll));
            u.start_clouds_at(clock);
            if let Some(blend) = blend {
                apply_air(&mut u, &blend.over(outdoor_scheme(al)));
            }
        }
        if cine_params.enabled {
            u.apply_cinematic(cine_params);
        }
        let written = sync_state.last_outdoor_written;
        if !written.is_some_and(|written| written.looks_like(&u, clock))
            && let Some(mut image) = images.get_mut(&ramps.outdoor.lighting)
        {
            write_lighting_uniform_in_place(&u, &mut image);
            sync_state.last_outdoor_written = Some(u);
        }
    }

    let active_cloud = active_scrolling
        .map(|(s, _, _)| {
            let scroll = sync_state.clouds.get(&active_room.to_ascii_lowercase());
            cloud_params_for(s, scroll)
        })
        .unwrap_or_default();

    let active_air = blend.zip(area_lighting.as_deref()).map(|(blend, al)| {
        let zone = active_zone.and_then(|idx| al.zones.get(idx));
        blend.over(zone.map_or(&al.lighting, |z| &z.zone.lighting))
    });
    if snap || tier_changed || region_changed {
        let idx = (3 * viewer::uber::RAMP_WIDTH + 6) * 4 + 2;
        if idx < sync_state.target_pixels.len() {
            sync_state.target_pixels[idx] = shadow_quality_row3_byte(tier);
        }
        if let Some(mut image) = images.get_mut(&ramp_tex.handle) {
            if let Some(dst) = image.data.as_mut()
                && dst.len() == sync_state.target_pixels.len()
            {
                dst.copy_from_slice(&sync_state.target_pixels);
            } else {
                image.data = Some(sync_state.target_pixels.clone());
            }
            if let Some(air) = &active_air
                && let Some(data) = image.data.as_mut()
            {
                write_ramp_air(data, air);
            }
        }
        sync_state.settled = true;
    }
    let mut final_u = sync_state.target_uniform;
    final_u.set_shadow_quality_tier(tier);
    final_u.apply_cloud(active_cloud);
    final_u.start_clouds_at(clock);
    if let Some(air) = &active_air {
        apply_air(&mut final_u, air);
    }
    final_u.apply_cinematic(cine_params);
    let written = sync_state.last_final_written;
    if !written.is_some_and(|written| written.looks_like(&final_u, clock))
        && let Some(mut image) = images.get_mut(&ramp_tex.lighting)
    {
        write_lighting_uniform_in_place(&final_u, &mut image);
        sync_state.last_final_written = Some(final_u);
    }
}

/// One line once Bevy has filtered the camera's cubemap, so a still run can
/// tell whether the probe pass ran at all.
pub fn report_environment(
    camera: Query<&bevy::light::EnvironmentMapLight, With<MainCamera>>,
    mut said: Local<bool>,
) {
    if *said {
        return;
    }
    if let Ok(light) = camera.single() {
        let line = format!(
            "environment map: diffuse and specular built, intensity {:.2}",
            light.intensity
        );
        println!("{line}");
        *said = true;
    }
}

/// How many complete frames the renderer draws with a room's cubemap being
/// filtered before the filtered maps are kept as they are.
const ENVIRONMENT_SETTLE_FRAMES: u32 = 5;

/// A room's cubemap is filtered once, not every frame. The game's room
/// cubemaps do not change while a room is shown, but Bevy's probe pass
/// filters a [`bevy::light::GeneratedEnvironmentMapLight`] again each frame
/// (about 1 ms of the render thread, plus its GPU passes). Once the renderer
/// has drawn a few complete frames with the filter running, the generator is
/// taken off the camera and the [`bevy::light::EnvironmentMapLight`] it
/// filtered into stays. Its reflections then come from the room's own cubemap,
/// whose smaller levels the artists blurred, as in the game. Bevy's own
/// filter mixes texels in linear light and makes those levels up to 30%
/// brighter, which made rough metal shine too much. The diffuse light stays
/// the filtered one. A new cubemap (a room change, a new area) puts a
/// generator back on and is settled again the same way.
#[allow(clippy::type_complexity)]
pub fn settle_environment_map(
    mut commands: Commands,
    mut camera: Query<
        (
            Entity,
            Ref<bevy::light::GeneratedEnvironmentMapLight>,
            Option<&mut bevy::light::EnvironmentMapLight>,
        ),
        With<MainCamera>,
    >,
    images: Res<Assets<Image>>,
    drawn: Option<Res<viewer::drawn::DrawnFrames>>,
    mut since: Local<Option<u32>>,
) {
    let Some(drawn) = drawn else {
        return;
    };
    let Ok((entity, generated, light)) = camera.single_mut() else {
        *since = None;
        return;
    };
    // Every image the filter reads and writes is in `Assets`, so it reaches
    // the renderer this frame; drawn frames are counted from then on.
    let ready = light.filter(|light| {
        images.contains(&light.diffuse_map) && images.contains(&light.specular_map)
    });
    let (Some(mut light), Some(own)) = (ready, images.get(&generated.environment_map)) else {
        *since = None;
        return;
    };
    if generated.is_changed() {
        *since = None;
        return;
    }
    let start = *since.get_or_insert(drawn.count());
    if drawn.count().saturating_sub(start) >= ENVIRONMENT_SETTLE_FRAMES {
        commands
            .entity(entity)
            .remove::<bevy::light::GeneratedEnvironmentMapLight>();
        reflect_own_levels(&mut light, &generated.environment_map, own);
        *since = None;
    }
}

/// Makes `light` reflect the room's own cubemap, `own`, with the levels its
/// file stores. A cubemap without smaller levels keeps the filtered ones.
fn reflect_own_levels(
    light: &mut bevy::light::EnvironmentMapLight,
    handle: &Handle<Image>,
    own: &Image,
) {
    if own.texture_descriptor.mip_level_count > 1 {
        light.specular_map = handle.clone();
    }
}

/// The cubemap's average radiance, from the linear values its sRGB texels
/// decode to. Every fourth texel is enough to find an average.
pub fn mean_radiance(size: u32, faces: &[u8]) -> f32 {
    let linear = |value: u8| {
        let value = value as f32 / 255.0;
        if value <= 0.04045 {
            value / 12.92
        } else {
            ((value + 0.055) / 1.055).powf(2.4)
        }
    };
    let side = size as usize;
    let mut sum = 0.0f64;
    let mut count = 0.0f64;
    // Each face's smaller levels follow its first one, which is the one read.
    let first = side * side * 4;
    let face_bytes = match swtor_world::lighting::environment_levels(size, faces) {
        1 => first,
        _ => faces.len() / 6,
    };
    for face in faces.chunks_exact(face_bytes) {
        for texel in face[..first].as_chunks::<4>().0.iter().step_by(4) {
            let red = linear(texel[0]);
            let green = linear(texel[1]);
            let blue = linear(texel[2]);
            sum += (0.2126 * red + 0.7152 * green + 0.0722 * blue) as f64;
            count += 1.0;
        }
    }
    (sum / count.max(1.0)) as f32
}

/// A cubemap image from the six faces and their levels that
/// [`swtor_world::lighting::environment_faces`] reads.
///
/// Its texels go to the renderer and do not stay in the main world. One of 512
/// texels has 8 MB, and an area has one for each look of its rooms. Bevy's
/// `generate_environment_map_light` only asks the image that stays for its
/// size, and [`settle_environment_map`] for its number of levels.
pub fn cube_image(size: u32, faces: Vec<u8>) -> Image {
    use bevy::render::render_resource::{
        Extent3d, TextureDimension, TextureFormat, TextureViewDescriptor, TextureViewDimension,
    };
    let levels = swtor_world::lighting::environment_levels(size, &faces);
    let mut image = Image::new_uninit(
        Extent3d {
            width: size,
            height: size,
            depth_or_array_layers: 6,
        },
        TextureDimension::D2,
        // The art is sRGB; a sampler turns it into linear light, which is
        // what an environment light is meant to be.
        TextureFormat::Rgba8UnormSrgb,
        bevy::asset::RenderAssetUsages::RENDER_WORLD,
    );
    image.texture_descriptor.mip_level_count = levels;
    // Every face's levels are together, which is Bevy's own order.
    image.data = Some(faces);
    image.texture_view_descriptor = Some(TextureViewDescriptor {
        dimension: Some(TextureViewDimension::Cube),
        ..default()
    });
    image
}

/// Preloaded lighting assets for one room zone in an area.
pub struct LoadedZone {
    pub zone: swtor_world::lighting::RoomZone,
    pub room: RoomLight,
    /// The ramp and the lamps the room was lit from, kept so its lights can
    /// be worked out again when the tuning changes.
    pub ramp: Option<Vec<[f32; 3]>>,
    /// The shadowed row (`v = 0.25`) of the room's 2D lighting ramp DDS.
    pub ramp_shadow: Option<Vec<[f32; 3]>>,
    pub lamps: Vec<swtor_world::lighting::Lamp>,
    pub environment: Option<(Handle<Image>, f32)>,
    pub color_cube: Option<Handle<Image>>,
    /// Scrolling cloud shadow texture (`texture_scrolling_map`), when enabled.
    pub cloud_texture: Option<Handle<Image>>,
    /// Scrolling cloud mask texture (`mask_scrolling_map`), when enabled.
    pub cloud_mask_texture: Option<Handle<Image>>,
}

/// The area's own lighting, read from its files before the scene is built:
/// each room's settings, the lights its rooms place, the ramp the chosen
/// room is shaded by, the cubemap it reflects, its 3D colour cube, per-room
/// lighting zones, and skyscene anchors.
#[derive(Resource)]
pub struct AreaLighting {
    pub lighting: swtor_world::lighting::Lighting,
    pub lamps: Vec<swtor_world::lighting::Lamp>,
    pub fx_lights: Vec<swtor_world::lighting::FxAreaLight>,
    pub ramp: Option<Vec<[f32; 3]>>,
    pub ramp_shadow: Option<Vec<[f32; 3]>>,
    /// The room's cubemap, with the average radiance its texels hold.
    pub environment: Option<(Handle<Image>, f32)>,
    /// The arrival room's 3D colour grading LUT, when named.
    pub color_cube: Option<Handle<Image>>,
    /// Identity 3D LUT fallback when a room names no colour cube.
    pub identity_lut: Handle<Image>,
    /// Fallback scrolling cloud and cloud-mask textures for the arrival/outdoor zone.
    pub cloud_texture: Option<Handle<Image>>,
    pub cloud_mask_texture: Option<Handle<Image>>,
    /// All room zones with matched profiles for dynamic room transitions.
    pub zones: Vec<LoadedZone>,
    /// Bidirectional room-to-room portal adjacency from `\engine\portal.p`.
    pub portals: std::collections::HashMap<String, std::collections::HashSet<String>>,
    /// World-space doorway rectangles from `\engine\portal.p` for portal
    /// crossing detection and recursive frustum visibility traversal.
    pub portal_quads: Vec<swtor_world::lighting::RoomPortal>,
    /// Camera anchor (Bevy metres) for each skyscene room, keyed by lowercase name.
    pub sky_anchors: std::collections::HashMap<String, Vec3>,
}

/// Tags one of the active room's directional lights so `update_room_lighting`
/// can smoothly blend its colour, strength and direction across room transitions.
#[derive(Component)]
pub struct RoomLightSlot(pub usize);

/// A placed skybox / space-scene mesh kept centred on the main camera.
#[derive(Component)]
pub struct SkyPart {
    pub room: String,
    pub local_offset: Vec3,
}

/// Live room-transition state: tracks which room zone the player occupies,
/// crossfades the 3D colour cube, and selects the active skyscene room.
#[derive(Resource)]
pub struct RoomTransition {
    pub active_zone: Option<usize>,
    pub active_sky: Option<String>,
    pub lut_blend: f32,
    pub active_rim: f32,
}

/// What a room's profile says, for the run's log: which profile was read,
/// how it lights the room and where its key light stands.
pub fn lighting_line(lighting: &swtor_world::lighting::Lighting) -> String {
    let c = |colour: [f32; 3]| format!("{:.2},{:.2},{:.2}", colour[0], colour[1], colour[2]);
    let mut line = format!(
        "lighting: profile {} ({}), front {}, side {}, back {}, intensity {:.2}, azimuth {:.1} deg, polar {:.1} deg",
        lighting.profile,
        lighting.model,
        c(lighting.front),
        c(lighting.side),
        c(lighting.back),
        lighting.intensity,
        lighting.azimuth,
        lighting.polar
    );
    if let Some(map) = &lighting.illumination_map {
        line.push_str(&format!(", ramp {map}"));
    }
    if let Some(map) = &lighting.environment_map {
        line.push_str(&format!(", environment map {map}"));
    }
    line.push_str(&format!(
        ", bloom {:.2} (cutoff {:.2}), sky bloom {:.2} (cutoff {:.2})",
        lighting.bloom_intensity,
        lighting.bloom_cutoff,
        lighting.sky_bloom_intensity,
        lighting.sky_bloom_cutoff
    ));
    line
}

/// A placed lamp, so the viewer can decide which ones cast shadows. The
/// strength is the lamp's own, scaled by its reach, before the tuned lumens
/// multiply it, so a change to the lumens can be applied to lamps already
/// placed.
#[derive(Component)]
pub struct RoomLamp {
    /// Name of the room `.dat` this lamp was placed in (lowercased), used to
    /// prevent lamps behind bulkheads in other rooms from bleeding through walls.
    pub room: String,
    pub strength: f32,
    /// Whether this lamp is restricted to its owning room (`0x279a7732`).
    pub restrict_to_room: bool,
    /// Whether this lamp is allowed to cast shadows (`0xdbcfd77f`).
    pub casts_shadows: bool,
    /// Smooth fade factor (`0.0` = hidden, `1.0` = full brightness) so lamps
    /// never pop in or out when entering or leaving active range.
    pub fade: f32,
    /// Target fade computed on the last selection pass (`0.0..=1.0`).
    pub target_fade: f32,
}

/// A dynamic point light spawned from an area `\engine\fxplaceable.fxp`
/// `.fxspec` (`_fxLightList`), smoothly faded by room and portal adjacency.
#[derive(Component)]
pub struct FxAreaLamp {
    pub room: String,
    pub base_intensity: f32,
    pub fade: f32,
}

/// The practice arena's sun, so a change to its tuned strength reaches it.
#[derive(Component)]
pub struct ArenaSun;

/// Applies new values from `data/tuning/lighting.txt` to the lights that are
/// already placed: the camera's cluster reach, and the practice arena's sun and
/// fill. Room lights and the cubemap are handled by `update_room_lighting`,
/// which eases them to the new levels.
pub fn retune_lights(
    tune: Res<Tuned<Lighting>>,
    area_lighting: Option<Res<AreaLighting>>,
    mut camera: Query<(&mut ClusterConfig, &mut AmbientLight), With<MainCamera>>,
    mut gradings: Query<&mut bevy::render::view::ColorGrading>,
    mut suns: Query<&mut DirectionalLight, With<ArenaSun>>,
) {
    if !tune.is_changed() || tune.is_added() {
        return;
    }
    for mut grading in &mut gradings {
        grading.global.post_saturation = 1.0;
    }
    for mut sun in &mut suns {
        sun.illuminance = tune.arena_sun * light_scale();
    }
    if let Ok((mut clusters, mut ambient)) = camera.single_mut() {
        if let ClusterConfig::FixedZ { z_config, .. } = &mut *clusters {
            z_config.far_z_mode = ClusterFarZMode::Constant(tune.cluster_far);
        }
        if area_lighting.is_none() {
            ambient.brightness = tune.arena_ambient * light_scale();
        }
    }
}

/// `OPENHERO_LAMP_LIGHT`, `OPENHERO_ENV_LIGHT`, `OPENHERO_BLOOM`,
/// `OPENHERO_LUT`, `OPENHERO_RAMP_LIGHT` and `OPENHERO_AMBIENT_LIGHT`:
/// multipliers for tuning visuals without rebuilding, cached once at startup
/// so hot `Update` systems do not lock the OS environment every frame.
pub fn lamp_light() -> f32 {
    static VAL: std::sync::OnceLock<f32> = std::sync::OnceLock::new();
    *VAL.get_or_init(|| multiplier("OPENHERO_LAMP_LIGHT"))
}

/// A multiplier on the two directional lights a `textured` room's ramp makes,
/// so how much a room is carried by that light is checked against the game
/// without a build.
pub fn ramp_light() -> f32 {
    static VAL: std::sync::OnceLock<f32> = std::sync::OnceLock::new();
    *VAL.get_or_init(|| multiplier("OPENHERO_RAMP_LIGHT"))
}

/// A multiplier on the flat fill a room's profile makes.
pub fn ambient_light() -> f32 {
    static VAL: std::sync::OnceLock<f32> = std::sync::OnceLock::new();
    *VAL.get_or_init(|| multiplier("OPENHERO_AMBIENT_LIGHT"))
}

pub fn environment_light() -> f32 {
    static VAL: std::sync::OnceLock<f32> = std::sync::OnceLock::new();
    *VAL.get_or_init(|| multiplier("OPENHERO_ENV_LIGHT"))
}

pub fn bloom_light() -> f32 {
    static VAL: std::sync::OnceLock<f32> = std::sync::OnceLock::new();
    *VAL.get_or_init(|| multiplier("OPENHERO_BLOOM"))
}

pub fn lut_light() -> f32 {
    static VAL: std::sync::OnceLock<f32> = std::sync::OnceLock::new();
    *VAL.get_or_init(|| multiplier("OPENHERO_LUT"))
}

fn light_log_enabled() -> bool {
    static VAL: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *VAL.get_or_init(|| std::env::var_os("OPENHERO_LIGHT_LOG").is_some())
}

fn room_log_enabled() -> bool {
    static VAL: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *VAL.get_or_init(|| std::env::var_os("OPENHERO_ROOM_LOG").is_some())
}

/// Keeps the active `skyscene` room's skyboxes and starfields centred on the
/// main camera so cockpit windows and outdoor skies always show the sky scene.
pub fn sync_skyscene(
    studio: Option<Res<StudioLighting>>,
    transition: Option<Res<RoomTransition>>,
    camera: Query<&Transform, (With<MainCamera>, Without<SkyPart>)>,
    mut skies: Query<(&SkyPart, &mut Transform, &mut Visibility)>,
) {
    if studio.as_deref().is_some_and(|s| s.active) {
        for (_, _, mut vis) in &mut skies {
            if *vis != Visibility::Hidden {
                *vis = Visibility::Hidden;
            }
        }
        return;
    }
    let Ok(cam) = camera.single() else { return };
    let active = transition.as_ref().and_then(|t| t.active_sky.as_deref());
    for (sky, mut transform, mut vis) in &mut skies {
        let show = active.is_some_and(|name| name == sky.room);
        let target_vis = if show {
            Visibility::Inherited
        } else {
            Visibility::Hidden
        };
        if *vis != target_vis {
            *vis = target_vis;
        }
        if show {
            let target_pos = cam.translation + sky.local_offset;
            if transform.translation != target_pos {
                transform.translation = target_pos;
            }
        }
    }
}

/// The share of a room's cubemap that lights it. A room with a sky over it
/// takes the whole map; an interior takes the tuned `environment_light_interior`
/// share of it.
/// Whether a room has an actual outdoor daylight sun rather than being an
/// interior room (such as a starship cockpit) that sets `is_outdoor = true`
/// only to display a space skyscene outside its windows. In HeroEngine, a
/// `light_polar` past the horizon (`toward.y <= 0`) with directional shadows
/// off signals that the room has no sun.
pub fn has_outdoor_sun(lighting: &swtor_world::lighting::Lighting) -> bool {
    lighting.outdoor && (lighting.shadows || viewer::dir_to_bevy(lighting.toward()).y > 0.05)
}

/// Maximum portal-hop distance from an outdoor sunlit room at which an indoor
/// room (such as a cave mouth or entryway) keeps directional sun shadows and
/// outdoor skyscene visibility active. Deeper interiors disable sun cascades.
pub const MAX_OUTDOOR_SHADOW_HOPS: usize = 2;

/// Maximum number of local lights packed into the GPU light buffer per frame,
/// matching the `1024 x 18` buffer in `viewer::swtor_lights`.
pub const MAX_ACTIVE_INTERIOR_LIGHTS: usize = viewer::swtor_lights::MAX_LOCAL_LIGHTS;

/// Returns whether a room has outdoor sun, or connects within
/// [`MAX_OUTDOOR_SHADOW_HOPS`] portals to a room with outdoor sun.
///
/// Room names are compared case-insensitively. The caller caches the answer
/// for each room, so the search runs once per room.
pub fn can_reach_outdoor_room(area_lighting: &AreaLighting, room: &str) -> bool {
    let outdoor_rooms: std::collections::HashSet<String> = area_lighting
        .zones
        .iter()
        .filter(|z| has_outdoor_sun(&z.zone.lighting))
        .map(|z| z.zone.room.to_ascii_lowercase())
        .collect();
    if outdoor_rooms.is_empty() {
        return false;
    }
    let start = room.to_ascii_lowercase();
    if outdoor_rooms.contains(&start) {
        return true;
    }
    if area_lighting.portals.is_empty() && area_lighting.portal_quads.is_empty() {
        return false;
    }
    let mut visited = std::collections::HashSet::new();
    let mut queue = std::collections::VecDeque::new();
    visited.insert(start.clone());
    queue.push_back((start, 0usize));
    while let Some((curr, depth)) = queue.pop_front() {
        if depth >= MAX_OUTDOOR_SHADOW_HOPS {
            continue;
        }
        for (key, neighbors) in &area_lighting.portals {
            if !key.eq_ignore_ascii_case(&curr) {
                continue;
            }
            for neighbor in neighbors {
                let next = neighbor.to_ascii_lowercase();
                if outdoor_rooms.contains(&next) {
                    return true;
                }
                if visited.insert(next.clone()) {
                    queue.push_back((next, depth + 1));
                }
            }
        }
        for portal in &area_lighting.portal_quads {
            if let Some(other) = portal.other_room(&curr) {
                if outdoor_rooms.contains(other) {
                    return true;
                }
                if visited.insert(other.to_string()) {
                    queue.push_back((other.to_string(), depth + 1));
                }
            }
        }
    }
    false
}

pub fn environment_share(lighting: &swtor_world::lighting::Lighting) -> f32 {
    if has_outdoor_sun(lighting) {
        Lighting::current().outdoor_environment
    } else {
        Lighting::current().environment_light_interior
    }
}

/// The widest outer angle a lamp's cone and its shadow map may have, in
/// radians (about 80 degrees). A shadow map covers twice its outer angle, and
/// a map of 180 degrees cannot be drawn.
pub const LAMP_OUTER_ANGLE_MAX: f32 = 1.4;

/// Inner-cone multiplier derived from a `.lit` lamp's falloff texture name.
pub fn falloff_inner_scale(falloff: Option<&str>) -> f32 {
    let Some(name) = falloff else {
        return 1.0;
    };
    let lower = name.to_ascii_lowercase();
    if lower.contains("falloff_center") {
        0.45
    } else if lower.contains("falloff_exponential") {
        0.65
    } else if lower.contains("falloff_linear") {
        0.80
    } else {
        1.0
    }
}

/// A lamp cone's inner and outer angles, with the outer angle held to
/// [`LAMP_OUTER_ANGLE_MAX`] and the inner angle kept inside the outer one.
pub fn lamp_cone(inner: f32, outer: f32) -> (f32, f32) {
    let outer = outer.clamp(0.01, LAMP_OUTER_ANGLE_MAX);
    (inner.clamp(0.0, outer), outer)
}

/// Returns how many lamps may cast shadows this frame.
///
/// `OPENHERO_LAMP_SHADOWS` takes highest precedence. It holds a number, or
/// `all` for [`EVERY_LAMP`].
/// Otherwise a configured `LampShadowLimit` overrides the tuned
/// `lamp_shadows_near` setting.
pub fn lamp_shadow_count_with_limit(limit: Option<&LampShadowLimit>) -> usize {
    static OVERRIDE: std::sync::OnceLock<Option<usize>> = std::sync::OnceLock::new();
    let over = *OVERRIDE.get_or_init(|| {
        std::env::var("OPENHERO_LAMP_SHADOWS")
            .ok()
            .and_then(|value| match value.trim() {
                all if all.eq_ignore_ascii_case("all") => Some(EVERY_LAMP),
                number => number.parse().ok(),
            })
    });
    over.or_else(|| limit.and_then(|l| l.0))
        .unwrap_or_else(|| Lighting::current().lamp_shadows_near)
}

/// How far in metres the focus moves before the lamps are chosen again.
const RESELECT_STEP_M: f32 = 0.5;

/// What the choice of the lamps with shadow maps knows about one lamp.
#[derive(Clone, Copy, Debug)]
pub struct LampShadowCandidate {
    pub entity: Entity,
    /// Metres from the camera to the lamp.
    pub distance: f32,
    /// The lamp's reach in metres.
    pub range: f32,
    /// The lamp's strongest colour channel times its strength.
    pub brightness: f32,
    /// Whether everything the lamp lights lies behind the camera.
    pub behind: bool,
    /// Whether the lamp has a shadow map now.
    pub was_caster: bool,
}

impl LampShadowCandidate {
    /// How far in metres the camera is outside the lamp's reach, by the game's
    /// rule. The game's lamp shadows fade out over the last 5 m before 30 m.
    fn outside(&self) -> f32 {
        self.distance - self.range * std::f32::consts::SQRT_2
    }

    /// How much the lamp's shadows show. It grows with the lamp's brightness
    /// and with its size on screen, and it falls to 0 where the shadows have
    /// faded out.
    fn effect(&self, reach: f32) -> f32 {
        const FADE_M: f32 = 5.0;
        const BEHIND: f32 = 0.25;
        const KEEP: f32 = 1.3;
        let range_sq = self.range * self.range;
        let size = range_sq / (range_sq + self.distance * self.distance).max(1e-4);
        let shown = ((reach - self.outside()) / FADE_M).clamp(0.0, 1.0);
        let mut effect = self.brightness.max(0.0) * size * shown;
        if self.behind {
            effect *= BEHIND;
        }
        // A new lamp has to be clearly better than one that has a map, so two
        // lamps of about the same effect do not take turns.
        if self.was_caster {
            effect *= KEEP;
        }
        effect
    }
}

/// Chooses the lamps that get a shadow map. The caller leaves out the lamps
/// that never cast.
///
/// With [`EVERY_LAMP`] these are all lamps within `reach` metres, which is the
/// game's own rule. Any other `count` keeps that many of them, those whose
/// shadows show the most.
pub fn select_lamp_shadow_casters(
    candidates: &[LampShadowCandidate],
    count: usize,
    reach: f32,
) -> Vec<Entity> {
    if count == 0 || reach <= 0.0 {
        return Vec::new();
    }
    if count == EVERY_LAMP {
        return candidates
            .iter()
            .filter(|c| c.outside() <= reach)
            .map(|c| c.entity)
            .collect();
    }
    // The camera may come this much nearer before the next choice.
    let limit = reach + RESELECT_STEP_M;
    let mut ranked: Vec<(f32, Entity)> = candidates
        .iter()
        .filter(|c| c.outside() <= limit)
        .map(|c| (c.effect(reach), c.entity))
        .collect();
    ranked.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.1.cmp(&b.1)));
    ranked.into_iter().take(count).map(|(_, e)| e).collect()
}

/// The largest width in pixels of a lamp's shadow map.
const LAMP_SHADOW_SIZE_MAX: usize = 4096;

/// The widest map that every lamp can have while there are few lamps. With
/// wider ones at most [`LARGE_LAMP_SHADOWS`] lamps have a whole layer, and four
/// of the others share a layer.
const LAMP_SHADOW_SIZE_FOR_ALL: usize = 2048;

/// How many lamps have a whole layer at most when the layers are wider than
/// [`LAMP_SHADOW_SIZE_FOR_ALL`], or when there are more lamps than
/// [`layers_for_lamps`] has room for.
const LARGE_LAMP_SHADOWS: usize = 4;

/// How many layers of `size` pixels the lamps' maps get in an area in which
/// lamps cast shadows. They are made behind the loading screen, because a
/// larger texture in play stops the picture.
///
/// They take 128 MB at 2048 pixels and 384 MB at 4096. Without them, each
/// further lamp in view made the texture again.
fn layers_for_lamps(size: usize) -> usize {
    if size <= LAMP_SHADOW_SIZE_FOR_ALL {
        8
    } else {
        6
    }
}

/// How many of `casters` maps can take a whole layer of `size` pixels when all
/// of them have to fit into `layers`. Four of the others share a layer. With
/// more than four lamps for each layer, the texture has to grow.
fn whole_layer_maps(casters: usize, layers: usize, size: usize) -> usize {
    let most = if size <= LAMP_SHADOW_SIZE_FOR_ALL {
        casters
    } else {
        casters.min(LARGE_LAMP_SHADOWS)
    };
    (0..=most)
        .rev()
        .find(|&whole| whole + (casters - whole).div_ceil(4) <= layers)
        .unwrap_or(casters.min(LARGE_LAMP_SHADOWS))
}

/// The width in pixels of a lamp's shadow map. With three cascades or more, the
/// sun's cascades share a picture that is twice as wide as one of them, and a
/// lamp's map is as wide as that whole picture.
pub fn spot_shadow_size(resolution: usize, cascades: usize) -> usize {
    let size = if cascades >= 3 {
        resolution * 2
    } else {
        resolution
    };
    size.min(LAMP_SHADOW_SIZE_MAX)
}

/// How many lamp shadow maps the graphics device can hold. The spot lights have
/// a texture of their own, and `other_spots` of its layers belong to spot
/// lights that are not lamps. `size` is the width of a layer.
fn lamp_shadow_layers(device_layers: usize, other_spots: usize, size: usize) -> usize {
    let layers = device_layers.saturating_sub(other_spots);
    if size <= LAMP_SHADOW_SIZE_FOR_ALL {
        return layers;
    }
    let shared = layers.saturating_sub(LARGE_LAMP_SHADOWS);
    layers.min(LARGE_LAMP_SHADOWS) + shared * 4
}

/// Chooses the casting lamps whose maps take a whole one of the `layers`, and
/// keeps them in `large`.
///
/// The camera's direction does not count, so a turn of the camera changes no
/// map's size. A lamp takes the place of a large one only when its shadows show
/// clearly more.
fn choose_large_lamp_shadows(
    candidates: &[LampShadowCandidate],
    casters: &std::collections::HashSet<Entity>,
    reach: f32,
    (layers, size): (usize, usize),
    large: &mut std::collections::HashSet<Entity>,
) {
    let whole = whole_layer_maps(casters.len(), layers, size);
    if whole == casters.len() {
        large.clone_from(casters);
        return;
    }
    let mut ranked: Vec<(f32, Entity)> = candidates
        .iter()
        .filter(|c| casters.contains(&c.entity))
        .map(|c| {
            let seen = LampShadowCandidate {
                behind: false,
                was_caster: large.contains(&c.entity),
                ..*c
            };
            (seen.effect(reach), c.entity)
        })
        .collect();
    ranked.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.1.cmp(&b.1)));
    large.clear();
    large.extend(ranked.into_iter().take(whole).map(|(_, e)| e));
}

/// Gives the lamps' shadow lights the view volumes of their own maps.
///
/// Bevy makes these volumes from a spot light's cone, and it draws only the
/// casters inside them. A directional lamp's map starts behind the lamp, which
/// no cone holds. Bevy also leaves out casters beyond the light's range around
/// the lamp. That range reaches the corners of a directional lamp's box on both
/// sides of the lamp, so it needs no change.
pub fn fit_lamp_frusta(
    mut lamps: Query<
        (&SpotLightShadowProjection, &mut Frustum),
        (
            With<SpotLight>,
            Or<(Changed<Frustum>, Changed<SpotLightShadowProjection>)>,
        ),
    >,
) {
    for (map, mut frustum) in &mut lamps {
        let clip_from_world = map.clip_from_view * map.world_from_view.inverse();
        let mut volume = ViewFrustum::from_clip_from_world(&clip_from_world);
        // Bevy's near plane is made for depths that start at -1. In front of a
        // box-shaped view it would leave room for as much again.
        volume.half_spaces[ViewFrustum::NEAR_PLANE_IDX] =
            HalfSpace::new(clip_from_world.row(3) - clip_from_world.row(2));
        *frustum = Frustum(volume);
    }
}

/// Chooses the casting lamps within the `count` of the settings and the `room`
/// for maps on the graphics device. The second value is true when the device
/// has too little room for the lamps that qualify.
fn lamp_shadows_that_fit(
    candidates: &[LampShadowCandidate],
    count: usize,
    reach: f32,
    room: usize,
) -> (Vec<Entity>, bool) {
    let chosen = select_lamp_shadow_casters(candidates, count, reach);
    if chosen.len() <= room {
        return (chosen, false);
    }
    (select_lamp_shadow_casters(candidates, room, reach), true)
}

/// The Bevy light that stands for one lamp with a shadow map. The map itself
/// comes from the lamp's `shadow_projection`, which also holds its bias, so this
/// light has none. The shaders light the game's surfaces from the light list,
/// so this light gives none itself.
fn lamp_shadow_light(src: &viewer::swtor_lights::SwtorLocalLightSource) -> SpotLight {
    SpotLight {
        color: Color::BLACK,
        intensity: 0.0,
        range: src.lit_reach(),
        radius: 0.0,
        inner_angle: 0.0,
        outer_angle: src.shadow_cone_angle(LAMP_OUTER_ANGLE_MAX),
        shadow_maps_enabled: true,
        shadow_depth_bias: 0.0,
        shadow_normal_bias: 0.0,
        shadow_map_near_z: src.shadow_near(),
        ..default()
    }
}

/// Default maximum distance in metres from the camera at which placed room
/// lamps remain active. Beyond this distance (plus each lamp's own range),
/// lamps are hidden so Bevy's light clustering skips distant rooms.
pub const DEFAULT_LAMP_ACTIVE_REACH: f32 = 60.0;

/// Maximum distance in metres from the camera at which placed room lamps
/// remain active. `OPENHERO_LAMP_REACH=0` or `off` disables lamp distance
/// culling.
pub fn lamp_active_reach() -> f32 {
    static VAL: std::sync::OnceLock<f32> = std::sync::OnceLock::new();
    *VAL.get_or_init(|| {
        match std::env::var("OPENHERO_LAMP_REACH")
            .ok()
            .as_deref()
            .map(str::trim)
        {
            None | Some("") => DEFAULT_LAMP_ACTIVE_REACH,
            Some(v) if v.eq_ignore_ascii_case("off") => 0.0,
            Some(v) => v
                .parse::<f32>()
                .ok()
                .filter(|d| d.is_finite())
                .map(|d| d.max(0.0))
                .unwrap_or(DEFAULT_LAMP_ACTIVE_REACH),
        }
    })
}

/// How many placed room lamps stay lit at once at the game's highest graphics
/// quality, and with custom settings.
pub const DEFAULT_MAX_ACTIVE_LAMPS: usize = 45;

/// How many placed room lamps stay lit at once. The graphics quality sets it. A
/// lamp past the limit loses its light and its shadow.
#[derive(Resource, Clone, Copy, Debug, PartialEq, Eq)]
pub struct LitLampLimit(pub usize);

impl Default for LitLampLimit {
    fn default() -> Self {
        Self(DEFAULT_MAX_ACTIVE_LAMPS)
    }
}

/// A lamp whose fade is not above this gives no light.
const LAMP_DARK: f32 = 0.004;

/// How long in seconds a lamp takes to fade out when [`LitLampLimit`] turns it
/// off, and to fade in again.
const LIMIT_FADE_S: f32 = 3.0;

/// How much a lamp matters to the view, by the game's own rule. The lamps with
/// the highest ranks stay lit when a place has more than [`LitLampLimit`].
///
/// The rank is the lamp's size divided by its distance from the camera. The
/// size is the largest of the lamp box's half width, its half height and half
/// of its half depth. The rank counts double within 80 metres and falls back to
/// its plain value at 120 metres. The lamp's colour and strength do not count. A lamp that the limit already turned off
/// (`left_out`) ranks lower, so two lamps of about the same rank do not take
/// turns.
pub fn lamp_rank(half_extents: Vec3, distance: f32, left_out: bool) -> f32 {
    const NEAR_M: f32 = 80.0;
    const FAR_M: f32 = 120.0;
    let near = 1.0 + ((FAR_M - distance) / (FAR_M - NEAR_M)).clamp(0.0, 1.0);
    let reach = half_extents.x.max(half_extents.y).max(half_extents.z * 0.5);
    let held_back = if left_out { reach * 4.0 } else { 0.0 };
    near * reach / (distance + held_back).max(0.01)
}

/// One lamp that the current selection pass may light.
struct LampCandidate {
    entity: Entity,
    rank: f32,
    dist_fade: f32,
}

/// What [`shadow_near_lamps`] keeps from frame to frame.
#[derive(Default)]
pub struct LampShadowState {
    candidates: Vec<LampCandidate>,
    /// The lamps that the limit turned off on the last selection pass.
    left_out: std::collections::HashSet<Entity>,
    /// The lamps that fade out or in because of the limit.
    limit_fading: std::collections::HashSet<Entity>,
    active_fades: std::collections::HashMap<Entity, f32>,
    casters: std::collections::HashSet<Entity>,
    /// The casters whose maps take a whole layer.
    large_maps: std::collections::HashSet<Entity>,
    /// The width of a layer when the casting lamps were last chosen.
    chosen_size: usize,
    last_state: Option<(Vec3, Vec3, Option<usize>, usize, usize, u32)>,
    last_lit_limit: usize,
    cached_room_lower: (Option<String>, Option<String>),
    cached_outdoor_rooms: std::collections::HashSet<String>,
    cached_outdoor_rooms_built: bool,
    cached_portal_rooms: std::collections::HashSet<String>,
    cached_reachable_rooms: std::collections::HashSet<String>,
    cached_direct_portals: Vec<usize>,
    cached_direct_portals_zone: Option<Option<usize>>,
    /// The lamps that cast shadows in the game and give light now, at any
    /// distance. A lamp that fades out keeps its shadow until it is dark.
    shadow_candidates: Vec<LampShadowCandidate>,
    /// Whether the area has a lamp that can cast shadows, near or far.
    can_cast: bool,
    /// Where the camera was when the casting lamps were last chosen.
    chosen_from: Vec3,
    /// Whether the log already says that the device has too few layers.
    layers_reported: bool,
}

fn sync_cached_outdoor_rooms(
    area_lighting: Option<&AreaLighting>,
    area_changed: bool,
    cached_outdoor_rooms: &mut std::collections::HashSet<String>,
    cached_outdoor_rooms_built: &mut bool,
) -> bool {
    let Some(al) = area_lighting else {
        cached_outdoor_rooms.clear();
        *cached_outdoor_rooms_built = false;
        return false;
    };
    if area_changed || !*cached_outdoor_rooms_built {
        cached_outdoor_rooms.clear();
        for z in &al.zones {
            if z.zone.lighting.outdoor {
                cached_outdoor_rooms.insert(z.zone.room.to_ascii_lowercase());
            }
        }
        *cached_outdoor_rooms_built = true;
        return true;
    }
    false
}

fn sync_cached_portal_rooms(
    area_lighting: Option<&AreaLighting>,
    rebuilt: bool,
    cached_portal_rooms: &mut std::collections::HashSet<String>,
) {
    let Some(al) = area_lighting else {
        cached_portal_rooms.clear();
        return;
    };
    if rebuilt {
        cached_portal_rooms.clear();
        for (room, neighbors) in &al.portals {
            cached_portal_rooms.insert(room.to_ascii_lowercase());
            for n in neighbors {
                cached_portal_rooms.insert(n.to_ascii_lowercase());
            }
        }
        for p in &al.portal_quads {
            cached_portal_rooms.insert(p.from.clone());
            cached_portal_rooms.insert(p.to.clone());
        }
    }
}

/// Gives shadow maps to the casting lamps near the camera
/// ([`select_lamp_shadow_casters`]), keeps the [`LitLampLimit`] lamps
/// with the highest [`lamp_rank`] lit, and smoothly fades lamps in and out
/// instead of popping their visibility.
#[allow(clippy::too_many_arguments, clippy::type_complexity)]
pub fn shadow_near_lamps(
    mut commands: Commands,
    time: Res<Time>,
    focus: Res<LightFocus>,
    limit: Option<Res<LampShadowLimit>>,
    lit_limit: Option<Res<LitLampLimit>>,
    area_lighting: Option<Res<AreaLighting>>,
    transition: Option<Res<RoomTransition>>,
    camera: Query<(&GlobalTransform, Option<&Camera>), With<MainCamera>>,
    mut lights: Query<
        (
            Entity,
            &GlobalTransform,
            Option<&SpotLight>,
            &mut Visibility,
            &mut RoomLamp,
            Option<&viewer::swtor_lights::SwtorLocalLightSource>,
        ),
        (With<RoomLamp>, Without<FxAreaLamp>),
    >,
    mut fx_lamps: Query<
        (
            &GlobalTransform,
            Option<&mut PointLight>,
            &mut Visibility,
            &mut FxAreaLamp,
            Option<&viewer::swtor_lights::SwtorLocalLightSource>,
        ),
        (With<FxAreaLamp>, Without<RoomLamp>),
    >,
    device: Option<Res<bevy::render::renderer::RenderDevice>>,
    (spot_map, spot_layers): (
        Option<Res<SpotLightShadowMap>>,
        Option<ResMut<SpotLightShadowLayers>>,
    ),
    projections: Query<&SpotLightShadowProjection>,
    other_spots: Query<&SpotLight, Without<RoomLamp>>,
    mut state: Local<LampShadowState>,
) {
    let LampShadowState {
        candidates,
        left_out,
        limit_fading,
        active_fades,
        casters,
        large_maps,
        chosen_size,
        last_state,
        last_lit_limit,
        cached_room_lower,
        cached_outdoor_rooms,
        cached_outdoor_rooms_built,
        cached_portal_rooms,
        cached_reachable_rooms,
        cached_direct_portals,
        cached_direct_portals_zone,
        shadow_candidates,
        can_cast,
        chosen_from,
        layers_reported,
    } = &mut *state;
    let cam_entry = camera.single().ok();
    let cam_tf = cam_entry.map(|(tf, _)| tf);
    let cam_proj = cam_entry.and_then(|(_, c)| c.map(|cam| cam.clip_from_view()));
    let eye = if let Some((pos, _)) = focus.0 {
        pos
    } else if let Some(tf) = cam_tf {
        tf.translation()
    } else {
        return;
    };
    let forward = cam_tf
        .map(|tf| tf.forward().as_vec3())
        .unwrap_or(Vec3::NEG_Z);
    let cam_pos = cam_tf.map(|tf| tf.translation()).unwrap_or(eye);
    let active_zone = transition.as_ref().and_then(|t| t.active_zone);
    let active_room = active_zone
        .and_then(|idx| area_lighting.as_deref()?.zones.get(idx))
        .map(|z| z.zone.room.as_str());
    let lamp_count = lights.iter().len();
    let count = lamp_shadow_count_with_limit(limit.as_deref());
    let lit_limit = lit_limit.as_deref().copied().unwrap_or_default().0;
    let reach = Lighting::current().lamp_shadow_reach;
    let reach_bits = reach.to_bits();
    let area_changed = area_lighting.as_ref().is_some_and(|al| al.is_changed());
    if area_lighting.is_none() {
        *last_state = None;
        cached_reachable_rooms.clear();
        cached_portal_rooms.clear();
        cached_direct_portals.clear();
        *cached_direct_portals_zone = None;
    }
    let rooms_rebuilt = sync_cached_outdoor_rooms(
        area_lighting.as_deref(),
        area_changed,
        cached_outdoor_rooms,
        cached_outdoor_rooms_built,
    );
    sync_cached_portal_rooms(area_lighting.as_deref(), rooms_rebuilt, cached_portal_rooms);
    if rooms_rebuilt {
        cached_direct_portals.clear();
        *cached_direct_portals_zone = None;
    }
    let initial_pass = area_changed || last_state.is_none_or(|(_, _, _, n, _, _)| n != lamp_count);
    let needs_reselect = initial_pass
        || *last_lit_limit != lit_limit
        || last_state.is_none_or(
            |(prev_pos, prev_fwd, prev_zone, _, prev_count, prev_reach)| {
                prev_zone != active_zone
                    || prev_pos.distance_squared(eye) >= RESELECT_STEP_M * RESELECT_STEP_M
                    || prev_fwd.dot(forward) < 0.985
                    || prev_count != count
                    || prev_reach != reach_bits
            },
        );

    if cached_room_lower.0.as_deref() != active_room {
        cached_room_lower.0 = active_room.map(str::to_string);
        cached_room_lower.1 = active_room.map(str::to_ascii_lowercase);
    }
    let active_room_lower = cached_room_lower.1.as_deref();
    let active_is_outdoor_fallback = active_room_lower.is_some_and(|r| r == "area")
        && active_zone
            .and_then(|idx| area_lighting.as_deref()?.zones.get(idx))
            .is_some_and(|z| z.zone.lighting.outdoor);
    let active_has_portals = active_room_lower.is_some_and(|r| {
        cached_portal_rooms.contains(r)
            || (active_is_outdoor_fallback && !cached_portal_rooms.is_empty())
    });
    if *cached_direct_portals_zone != Some(active_zone) {
        cached_direct_portals.clear();
        if let (Some(al), Some(active)) = (area_lighting.as_deref(), active_room_lower) {
            for (idx, portal) in al.portal_quads.iter().enumerate() {
                let touches_active = portal.from == active
                    || portal.to == active
                    || (active_is_outdoor_fallback
                        && (cached_outdoor_rooms.contains(&portal.from)
                            || cached_outdoor_rooms.contains(&portal.to)));
                if touches_active {
                    cached_direct_portals.push(idx);
                }
            }
        }
        *cached_direct_portals_zone = Some(active_zone);
    }

    if needs_reselect {
        *last_state = Some((eye, forward, active_zone, lamp_count, count, reach_bits));
        *last_lit_limit = lit_limit;

        let proj = cam_proj
            .filter(|m| m.to_cols_array().iter().any(|&v| v != 0.0))
            .unwrap_or_else(|| {
                Mat4::perspective_infinite_reverse_rh(60_f32.to_radians(), 16.0 / 9.0, 0.1)
            });
        let view = cam_tf
            .map(|tf| tf.to_matrix().inverse())
            .unwrap_or(Mat4::IDENTITY);
        let view_proj = (proj * view).to_cols_array_2d();

        let active_reach = lamp_active_reach();
        active_fades.clear();
        candidates.clear();
        cached_reachable_rooms.clear();

        const UNLINKED_ROOM_FADE_START_M: f32 = 3.5;
        const UNLINKED_ROOM_MAX_REACH_M: f32 = 7.5;

        if let (Some(al), Some(active)) = (area_lighting.as_deref(), active_room_lower) {
            if !al.portal_quads.is_empty() {
                *cached_reachable_rooms = swtor_world::lighting::visible_rooms_through_portals(
                    active,
                    active_is_outdoor_fallback,
                    cached_outdoor_rooms,
                    cam_pos.to_array(),
                    view_proj,
                    &al.portal_quads,
                );
            } else if !al.portals.is_empty() {
                let mut queue = std::collections::VecDeque::from([active.to_string()]);
                cached_reachable_rooms.insert(active.to_string());
                while let Some(r) = queue.pop_front() {
                    if let Some(neighbors) = al.portals.get(&r) {
                        for n in neighbors {
                            if cached_reachable_rooms.insert(n.clone()) {
                                queue.push_back(n.clone());
                            }
                        }
                    }
                }
            }
        }

        for (entity, transform, _, _, lamp, src) in &lights {
            let light_range = src.map_or(12.0, |s| s.range);
            let lamp_pos = transform.translation();
            let delta = lamp_pos - eye;
            let d = delta.length();
            let global_room = swtor_world::lighting::is_global_room(&lamp.room);
            let same_room = global_room || active_room_lower.is_none_or(|room| lamp.room == room);
            let portal_visible = !same_room && cached_reachable_rooms.contains(&lamp.room);
            // A non-room-restricted lamp in a 1-hop adjacent room whose light
            // volume reaches the connecting doorway spills light into the
            // active room even when the camera looks away from the doorway.
            let portal_spill = !same_room
                && !portal_visible
                && !lamp.restrict_to_room
                && light_range > 0.0
                && !cached_direct_portals.is_empty()
                && area_lighting
                    .as_deref()
                    .zip(active_room_lower)
                    .is_some_and(|(al, active)| {
                        let pos = lamp_pos.to_array();
                        cached_direct_portals.iter().any(|&idx| {
                            let Some(portal) = al.portal_quads.get(idx) else {
                                return false;
                            };
                            let Some(other) = portal.other_room(lamp.room.as_str()) else {
                                return false;
                            };
                            let connects_active = other == active
                                || (active_is_outdoor_fallback
                                    && cached_outdoor_rooms.contains(other));
                            connects_active && portal.distance_to_point(pos) <= light_range
                        })
                    });
            let both_portalized = active_has_portals && cached_portal_rooms.contains(&lamp.room);
            if !same_room
                && !portal_visible
                && !portal_spill
                && (both_portalized || lamp.restrict_to_room)
            {
                continue;
            }
            let (fade_start, limit) = if same_room || portal_visible || portal_spill {
                if active_reach > 0.0 {
                    let lim = active_reach + light_range;
                    (lim * 0.75, lim)
                } else {
                    (f32::INFINITY, f32::INFINITY)
                }
            } else {
                let unlinked_lim = UNLINKED_ROOM_MAX_REACH_M.max(light_range);
                (
                    UNLINKED_ROOM_FADE_START_M.min(unlinked_lim * 0.75),
                    unlinked_lim,
                )
            };
            if d > limit {
                continue;
            }
            let dist_fade = if limit.is_finite() && d > fade_start {
                1.0 - ((d - fade_start) / (limit - fade_start).max(0.01)).clamp(0.0, 1.0)
            } else {
                1.0
            };
            if dist_fade <= 0.005 {
                continue;
            }
            let rank = lamp_rank(
                src.map_or(Vec3::splat(light_range), |s| s.half_extents),
                lamp_pos.distance(cam_pos),
                left_out.contains(&entity),
            );
            candidates.push(LampCandidate {
                entity,
                rank,
                dist_fade,
            });
        }
        candidates.sort_by(|a, b| b.rank.total_cmp(&a.rank));
        left_out.clear();
        if active_reach > 0.0 && candidates.len() > lit_limit {
            left_out.extend(candidates[lit_limit..].iter().map(|c| c.entity));
            candidates.truncate(lit_limit);
        }
        limit_fading.extend(left_out.iter().copied());
        for c in candidates.iter() {
            active_fades.insert(c.entity, c.dist_fade);
        }

        shadow_candidates.clear();
        *can_cast = false;
        for (entity, _, _, _, mut lamp, src) in &mut lights {
            let target = active_fades.get(&entity).copied().unwrap_or(0.0);
            lamp.target_fade = target;
            if initial_pass {
                lamp.fade = target;
            }
            let Some(src) = src.filter(|src| lamp.casts_shadows && src.can_have_shadow_map())
            else {
                continue;
            };
            *can_cast = true;
            if target > 0.0 || lamp.fade > LAMP_DARK {
                let color = src.color.map(|c| c * src.intensity);
                // The choice below fills in what depends on the camera.
                shadow_candidates.push(LampShadowCandidate {
                    entity,
                    distance: 0.0,
                    range: src.range,
                    brightness: color[0].max(color[1]).max(color[2]),
                    behind: false,
                    was_caster: false,
                });
            }
        }
    }

    // Without a limit the game's rule is checked every frame. With one, the
    // lamps are ranked again only after the camera has moved a little.
    let map_size = spot_map.as_deref().copied().unwrap_or_default().size;
    let layers = layers_for_lamps(map_size);
    if let Some(mut spot_layers) = spot_layers {
        let casting = *can_cast && count > 0 && reach > 0.0;
        spot_layers.set_if_neq(SpotLightShadowLayers(if casting { layers } else { 0 }));
    }
    if needs_reselect
        || count == EVERY_LAMP
        || *chosen_size != map_size
        || chosen_from.distance_squared(cam_pos) >= RESELECT_STEP_M * RESELECT_STEP_M
    {
        *chosen_from = cam_pos;
        *chosen_size = map_size;
        for candidate in shadow_candidates.iter_mut() {
            let Ok((_, transform, _, _, lamp, src)) = lights.get(candidate.entity) else {
                candidate.distance = f32::INFINITY;
                continue;
            };
            let from_camera = transform.translation() - cam_pos;
            // A lamp that went dark is out of every reach.
            candidate.distance = if lamp.target_fade > 0.0 || lamp.fade > LAMP_DARK {
                from_camera.length()
            } else {
                f32::INFINITY
            };
            candidate.behind = src.is_some_and(|s| from_camera.dot(forward) < -s.lit_reach());
            candidate.was_caster = casters.contains(&candidate.entity);
        }
        let others = other_spots.iter().filter(|l| l.shadow_maps_enabled).count();
        let room = device.as_ref().map_or(usize::MAX, |device| {
            let device_layers = device.limits().max_texture_array_layers as usize;
            lamp_shadow_layers(device_layers, others, map_size)
        });
        let (chosen, too_few_layers) = lamp_shadows_that_fit(shadow_candidates, count, reach, room);
        if too_few_layers && !*layers_reported {
            *layers_reported = true;
            warn!(
                "This graphics device can hold {room} lamp shadow maps, which is fewer than \
                 this place needs. The lamps whose shadows show least cast none."
            );
        }
        casters.clear();
        casters.extend(chosen);
        let room = (layers.saturating_sub(others), map_size);
        choose_large_lamp_shadows(shadow_candidates, casters, reach, room, large_maps);
        // A light whose shadows the player turned off stays as it is here.
        for (entity, transform, spot, _, _, src) in &lights {
            match (spot, src) {
                (None, Some(src)) if casters.contains(&entity) => {
                    commands.entity(entity).try_insert((
                        lamp_shadow_light(src),
                        src.shadow_projection(
                            transform.translation(),
                            large_maps.contains(&entity),
                        ),
                        bevy::camera::visibility::RenderLayers::from_layers(&[
                            0,
                            SHADOW_ONLY_RENDER_LAYER,
                        ]),
                    ));
                }
                (Some(_), Some(src)) if casters.contains(&entity) => {
                    let wanted = src
                        .shadow_projection(transform.translation(), large_maps.contains(&entity));
                    if projections.get(entity).ok() != Some(&wanted) {
                        commands.entity(entity).try_insert(wanted);
                    }
                }
                (Some(_), _) if !casters.contains(&entity) => {
                    commands
                        .entity(entity)
                        .try_remove::<(SpotLight, SpotLightShadowProjection)>();
                }
                _ => {}
            }
        }
    }

    // Smoothly fade every lamp toward its target every frame so room and
    // doorway transitions ease organically instead of popping.
    const LAMP_FADE_RATE: f32 = 3.0;
    let dt = time.delta_secs().min(0.1);
    let step = 1.0 - (-dt * LAMP_FADE_RATE).exp();
    for (entity, _, _, mut visibility, mut lamp, _) in &mut lights {
        let fading = (lamp.fade - lamp.target_fade).abs() > 0.002;
        if !initial_pass && !fading && lamp.fade == lamp.target_fade {
            continue;
        }
        if fading && limit_fading.contains(&entity) {
            let most = dt / LIMIT_FADE_S;
            lamp.fade += (lamp.target_fade - lamp.fade).clamp(-most, most);
        } else if fading {
            lamp.fade += (lamp.target_fade - lamp.fade) * step;
        } else {
            lamp.fade = lamp.target_fade;
        }
        let visible = lamp.fade > LAMP_DARK;
        let wanted_vis = if visible {
            Visibility::Inherited
        } else {
            Visibility::Hidden
        };
        if *visibility != wanted_vis {
            *visibility = wanted_vis;
        }
    }

    // A lamp that is back at its full light fades at the usual pace again.
    limit_fading.retain(|&entity| {
        left_out.contains(&entity)
            || lights
                .get(entity)
                .is_ok_and(|(_, _, _, _, lamp, _)| lamp.fade != lamp.target_fade)
    });

    // Smoothly fade area `_fxLightList` point lights by room/portal visibility.
    if fx_lamps.is_empty() {
        return;
    }
    for (tf, point, mut visibility, mut fx, src) in &mut fx_lamps {
        let range = src
            .map(|s| s.range)
            .or_else(|| point.as_ref().map(|p| p.range))
            .unwrap_or(12.0);
        let fx_pos = tf.translation();
        let d = fx_pos.distance(eye);
        let global_room = swtor_world::lighting::is_global_room(&fx.room);
        let same_room = global_room || active_room_lower.is_none_or(|room| fx.room == room);
        let portal_visible = !same_room && cached_reachable_rooms.contains(&fx.room);
        let portal_spill = !same_room
            && !portal_visible
            && range > 0.0
            && !cached_direct_portals.is_empty()
            && area_lighting
                .as_deref()
                .zip(active_room_lower)
                .is_some_and(|(al, active)| {
                    let pos = fx_pos.to_array();
                    cached_direct_portals.iter().any(|&idx| {
                        let Some(portal) = al.portal_quads.get(idx) else {
                            return false;
                        };
                        let Some(other) = portal.other_room(fx.room.as_str()) else {
                            return false;
                        };
                        let connects_active = other == active
                            || (active_is_outdoor_fallback && cached_outdoor_rooms.contains(other));
                        connects_active && portal.distance_to_point(pos) <= range
                    })
                });
        let both_portalized = active_has_portals && cached_portal_rooms.contains(&fx.room);
        let in_scope = same_room
            || portal_visible
            || portal_spill
            || (!both_portalized && d <= range.max(12.0));
        let target = if in_scope && d <= range + 35.0 {
            1.0
        } else {
            0.0
        };
        if (fx.fade - target).abs() > 0.002 {
            fx.fade += (target - fx.fade) * step;
        } else if fx.fade != target {
            fx.fade = target;
        }
        let visible = fx.fade > 0.004;
        let wanted_vis = if visible {
            Visibility::Inherited
        } else {
            Visibility::Hidden
        };
        if *visibility != wanted_vis {
            *visibility = wanted_vis;
        }
        if let Some(mut light) = point {
            let wanted_intensity = if visible {
                fx.base_intensity * fx.fade
            } else {
                0.0
            };
            if (light.intensity - wanted_intensity).abs() > 1.0 {
                light.intensity = wanted_intensity;
            }
        }
    }
}

/// Whether a lamp goes in the list the shaders read: one that lights a
/// surface drawn from it (characters, walls and models, terrain, vegetation,
/// or water). A lamp for characters alone is left out when it is far from the
/// camera; world surfaces show from any distance.
fn lamp_listed(flags: u32, range: f32, from_camera: Option<f32>) -> bool {
    use viewer::swtor_lights::{
        SWTOR_LIGHT_FLAG_DO_CHARACTERS, SWTOR_LIGHT_FLAG_DO_GRANNY, SWTOR_LIGHT_FLAG_DO_HEIGHTMAPS,
        SWTOR_LIGHT_FLAG_DO_SPEED_TREE, SWTOR_LIGHT_FLAG_DO_WATER,
    };
    if flags
        & (SWTOR_LIGHT_FLAG_DO_GRANNY
            | SWTOR_LIGHT_FLAG_DO_HEIGHTMAPS
            | SWTOR_LIGHT_FLAG_DO_SPEED_TREE
            | SWTOR_LIGHT_FLAG_DO_WATER)
        != 0
    {
        return true;
    }
    flags & SWTOR_LIGHT_FLAG_DO_CHARACTERS != 0 && from_camera.is_none_or(|d| d <= range + 80.0)
}

/// Cached state for [`sync_swtor_local_lights`] and [`upload_swtor_local_lights`]
/// so steady-state frames skip lamp iteration, spotlight sorting, and
/// `ResMut<Assets<Image>>` locks.
#[derive(Resource, Default)]
pub struct SwtorLocalLightsUploadState {
    gpu_lights: Vec<viewer::swtor_lights::GpuSwtorLocalLight>,
    gpu_entities: Vec<Entity>,
    shadow_slots: Vec<(u32, Entity, [f32; 3])>,
    grid_scratch: viewer::swtor_lights::SpatialGridScratch,
    last_uploaded: Option<Vec<viewer::swtor_lights::GpuSwtorLocalLight>>,
    prev_count: usize,
    upload_generation: u64,
    pending_upload: bool,
    warned_overflow: bool,
    prev_studio_active: bool,
    /// The shadow resolution setting that the list was built with.
    prev_resolution: usize,
    prev_cam_pos: Option<Vec3>,
    prev_intensity_scale: f32,
    prev_image_id: Option<AssetId<Image>>,
}

#[derive(Resource, Default)]
struct SwtorShadowHintSlots {
    image_id: Option<AssetId<Image>>,
    upload_generation: u64,
    slots: Vec<(u32, Entity, [f32; 3])>,
}

#[derive(Resource, Default)]
struct SwtorShadowHintCache {
    image_id: Option<AssetId<Image>>,
    upload_generation: u64,
    hints: std::collections::HashMap<u32, f32>,
}

fn extract_swtor_shadow_hint_slots(
    state: bevy::render::Extract<Option<Res<SwtorLocalLightsUploadState>>>,
    local_res: bevy::render::Extract<Option<Res<viewer::swtor_lights::SwtorLocalLightsResource>>>,
    mut out: ResMut<SwtorShadowHintSlots>,
) {
    out.image_id = local_res.as_ref().map(|r| r.lights.id());
    if let Some(state) = state.as_deref() {
        out.upload_generation = state.upload_generation;
        out.slots.clear();
        out.slots.extend_from_slice(&state.shadow_slots);
    } else {
        out.upload_generation = 0;
        out.slots.clear();
    }
}

fn patch_swtor_local_light_shadow_hints(
    slots: Res<SwtorShadowHintSlots>,
    meta: Option<Res<bevy::pbr::GlobalClusterableObjectMeta>>,
    render_lights: Query<
        (Entity, &bevy::render::sync_world::MainEntity),
        With<bevy::pbr::ExtractedPointLight>,
    >,
    gpu_images: Res<bevy::render::render_asset::RenderAssets<bevy::render::texture::GpuImage>>,
    render_queue: Res<bevy::render::renderer::RenderQueue>,
    (mut cache, mut lamp_image): (
        ResMut<SwtorShadowHintCache>,
        Option<ResMut<viewer::lamp_buffer::LampImage>>,
    ),
    mut main_to_cluster: Local<Vec<(Entity, u32)>>,
) {
    let Some(image_id) = slots.image_id else {
        return;
    };
    if slots.slots.is_empty() {
        return;
    }
    let Some(gpu_image) = gpu_images.get(image_id) else {
        return;
    };
    if gpu_image.texture_descriptor.format
        != bevy::render::render_resource::TextureFormat::Rgba32Float
        || gpu_image.texture_descriptor.size.height <= 8
    {
        return;
    }
    let Some(meta) = meta else {
        return;
    };

    if cache.image_id != Some(image_id) || cache.upload_generation != slots.upload_generation {
        cache.image_id = Some(image_id);
        cache.upload_generation = slots.upload_generation;
        cache.hints.clear();
    }

    main_to_cluster.clear();
    for (render_entity, main_entity) in &render_lights {
        if let Some(&cluster_idx) = meta.entity_to_index.get(&render_entity) {
            main_to_cluster.push((main_entity.id(), cluster_idx as u32));
        }
    }

    let max_slots = gpu_image.texture_descriptor.size.width;
    for &(slot, main_entity, meta_xyz) in &slots.slots {
        if slot >= max_slots {
            continue;
        }
        let cluster_idx = main_to_cluster
            .iter()
            .find_map(|&(e, idx)| (e == main_entity).then_some(idx));
        let hint = cluster_idx.map_or(-1.0f32, |idx| idx as f32);
        if cache.hints.get(&slot).copied() == Some(hint) {
            continue;
        }
        cache.hints.insert(slot, hint);
        if let Some(lamp_image) = &mut lamp_image {
            lamp_image.set_changed();
        }
        let texel = viewer::swtor_lights::shadow_hint_texel_bytes(meta_xyz, cluster_idx);
        render_queue.write_texture(
            bevy::render::render_resource::TexelCopyTextureInfo {
                texture: &gpu_image.texture,
                mip_level: 0,
                origin: bevy::render::render_resource::Origin3d {
                    x: slot,
                    y: 8,
                    z: 0,
                },
                aspect: bevy::render::render_resource::TextureAspect::All,
            },
            &texel,
            bevy::render::render_resource::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(16),
                rows_per_image: Some(1),
            },
            bevy::render::render_resource::Extent3d {
                width: 1,
                height: 1,
                depth_or_array_layers: 1,
            },
        );
    }
}

/// Run condition for [`upload_swtor_local_lights`] so Bevy does not acquire
/// `ResMut<Assets<Image>>` on steady-state frames.
pub fn swtor_local_lights_pending_upload(state: Res<SwtorLocalLightsUploadState>) -> bool {
    state.pending_upload
}

/// The number of the room a restricted lamp stands in, as its surfaces carry it.
fn lamp_room_number(room: &str, ramps: Option<&viewer::uber::SwtorRoomRamps>) -> u32 {
    // Lamps keep their room's name in lower case, like the ramps do.
    let uniform = ramps.and_then(|ramps| ramps.by_room_uniform.get(room));
    uniform.map_or(viewer::swtor_lights::ROOM_WITHOUT_ZONE, |uniform| {
        (uniform.diffuse_tint.w - 1.0).max(0.0) as u32
    })
}

/// Gathers active SWTOR-native local lights (`SwtorLocalLightSource` and
/// `FxAreaLamp`) into [`SwtorLocalLightsUploadState`] when camera movement,
/// lamp state, or resource state changes.
#[allow(clippy::too_many_arguments, clippy::type_complexity)]
pub fn sync_swtor_local_lights(
    studio: Option<Res<StudioLighting>>,
    local_res: Option<Res<viewer::swtor_lights::SwtorLocalLightsResource>>,
    mut source_queries: ParamSet<(
        Query<(
            Entity,
            &GlobalTransform,
            Option<&RoomLamp>,
            Option<&FxAreaLamp>,
            Option<&SpotLight>,
            Option<&SpotLightShadowProjection>,
            &mut viewer::swtor_lights::SwtorLocalLightSource,
        )>,
        Query<
            (),
            (
                With<viewer::swtor_lights::SwtorLocalLightSource>,
                Or<(
                    Changed<RoomLamp>,
                    Changed<FxAreaLamp>,
                    Changed<GlobalTransform>,
                    Changed<SpotLight>,
                    Changed<SpotLightShadowProjection>,
                    Changed<viewer::swtor_lights::SwtorLocalLightSource>,
                )>,
            ),
        >,
    )>,
    added_bevy_lights: Query<(), Added<SpotLight>>,
    mut removed_sources: RemovedComponents<viewer::swtor_lights::SwtorLocalLightSource>,
    mut removed_spots: RemovedComponents<SpotLight>,
    camera: Query<&GlobalTransform, With<MainCamera>>,
    room_ramps: Option<Res<viewer::uber::SwtorRoomRamps>>,
    shadow_map: Option<Res<DirectionalLightShadowMap>>,
    mut state: ResMut<SwtorLocalLightsUploadState>,
) {
    // Drain all removal cursors every frame so batch despawns do not trigger
    // N consecutive rebuild frames.
    let any_removed = (removed_sources.read().count() > 0) | (removed_spots.read().count() > 0);

    let studio_active = studio.as_deref().is_some_and(|s| s.active);
    let studio_changed = studio_active != state.prev_studio_active;
    state.prev_studio_active = studio_active;

    if studio_active {
        if state.last_uploaded.as_ref().is_some_and(|v| !v.is_empty()) && local_res.is_some() {
            state.gpu_lights.clear();
            state.gpu_entities.clear();
            state.shadow_slots.clear();
            state.pending_upload = true;
        } else {
            state.pending_upload = false;
        }
        return;
    }
    let Some(local_res) = local_res else {
        if state.prev_image_id.is_some() {
            state.prev_image_id = None;
            state.last_uploaded = None;
            state.prev_count = 0;
        }
        state.pending_upload = false;
        return;
    };

    let image_id = local_res.lights.id();
    let image_changed = state.prev_image_id != Some(image_id);
    if image_changed {
        state.prev_image_id = Some(image_id);
        state.last_uploaded = None;
        state.prev_count = 0;
    }
    let rooms_changed = room_ramps.as_ref().is_some_and(|ramps| ramps.is_changed());
    let resolution = shadow_map.map_or(2048, |map| map.size);
    let resolution_changed = state.prev_resolution != resolution;
    state.prev_resolution = resolution;
    let res_reset = local_res.is_changed()
        || image_changed
        || studio_changed
        || rooms_changed
        || resolution_changed;

    let intensity_scale = lamp_light();
    let intensity_changed = (intensity_scale - state.prev_intensity_scale).abs() > 1e-6;
    let cam_pos = camera.single().ok().map(|tf| tf.translation());
    let cam_moved = match (state.prev_cam_pos, cam_pos) {
        (None, None) => false,
        // 0.2m threshold (0.04 m^2) avoids rebuilding when the camera is still.
        (Some(prev), Some(curr)) => prev.distance_squared(curr) >= 0.04,
        _ => true,
    };

    let any_changed = res_reset
        || intensity_changed
        || cam_moved
        || any_removed
        || !source_queries.p1().is_empty()
        || !added_bevy_lights.is_empty();
    if !any_changed {
        return;
    }

    state.prev_cam_pos = cam_pos;
    state.prev_intensity_scale = intensity_scale;

    let height = local_res.falloff_ramp_height.max(1);
    let SwtorLocalLightsUploadState {
        gpu_lights,
        gpu_entities,
        shadow_slots,
        last_uploaded,
        warned_overflow,
        ..
    } = &mut *state;

    gpu_lights.clear();
    gpu_entities.clear();
    for (entity, tf, room_lamp, fx_lamp, spot, shadow, mut src) in &mut source_queries.p0() {
        let raw_fade = if let Some(rl) = room_lamp {
            rl.fade
        } else if let Some(fx) = fx_lamp {
            fx.fade
        } else {
            src.fade
        };
        // Quantize fade deltas to 1/32 so LAMP_FADE_RATE doorway transitions do not
        // re-upload the 288 KiB local-light buffer every frame.
        let fade = (raw_fade.clamp(0.0, 1.0) * 32.0).round() * (1.0 / 32.0);
        if (src.fade - fade).abs() > 1e-6 {
            src.fade = fade;
        }
        let pos = tf.translation();
        if fade <= 0.004 || !lamp_listed(src.flags, src.range, cam_pos.map(|eye| pos.distance(eye)))
        {
            continue;
        }
        let active_shadow = spot.is_some_and(|s| s.shadow_maps_enabled);
        gpu_entities.push(entity);
        let mut gpu =
            src.to_gpu_with_shadow_index(pos, intensity_scale, active_shadow, height, None);
        if active_shadow {
            let large = shadow.is_none_or(|map| map.large);
            gpu.map_and_shadow.z = viewer::swtor_lights::lamp_shadow_kernel(resolution, large);
        }
        if src.restrict_to_room {
            gpu.restrict_to_room(lamp_room_number(&src.room, room_ramps.as_deref()));
        }
        gpu_lights.push(gpu);
    }

    // The list has a fixed size, so past that size only shadow casters and the
    // lights nearest the camera are kept.
    let max_lights = viewer::swtor_lights::MAX_LOCAL_LIGHTS.min(MAX_ACTIVE_INTERIOR_LIGHTS);
    if gpu_lights.len() > max_lights {
        let total_lit = gpu_lights.len();
        let eye = cam_pos.unwrap_or(Vec3::ZERO);
        let mut order: Vec<usize> = (0..total_lit).collect();
        order.sort_by(|&a, &b| {
            let shadow_a =
                (gpu_lights[a].meta.y & viewer::swtor_lights::SWTOR_LIGHT_FLAG_CASTS_SHADOWS) != 0;
            let shadow_b =
                (gpu_lights[b].meta.y & viewer::swtor_lights::SWTOR_LIGHT_FLAG_CASTS_SHADOWS) != 0;
            shadow_b.cmp(&shadow_a).then_with(|| {
                let da = gpu_lights[a].pos_range.truncate().distance_squared(eye);
                let db = gpu_lights[b].pos_range.truncate().distance_squared(eye);
                da.total_cmp(&db)
            })
        });
        order.truncate(max_lights);
        let sorted_lights: Vec<_> = order.iter().map(|&i| gpu_lights[i]).collect();
        let sorted_entities: Vec<_> = order.iter().map(|&i| gpu_entities[i]).collect();
        *gpu_lights = sorted_lights;
        *gpu_entities = sorted_entities;
        if !*warned_overflow {
            *warned_overflow = true;
            warn!(
                "{total_lit} local lights are lit, more than the {max_lights} the light list holds; the farthest are left out"
            );
        }
    }
    shadow_slots.clear();
    for (slot, (&entity, gpu)) in gpu_entities.iter().zip(gpu_lights.iter()).enumerate() {
        if (gpu.meta.y & viewer::swtor_lights::SWTOR_LIGHT_FLAG_CASTS_SHADOWS) != 0 {
            shadow_slots.push((
                slot as u32,
                entity,
                [gpu.meta.x as f32, gpu.meta.y as f32, gpu.meta.z as f32],
            ));
        }
    }
    state.pending_upload = last_uploaded.as_deref() != Some(gpu_lights.as_slice());
}

/// Writes the gathered local light buffer into `SwtorLocalLightsResource.lights`
/// only when [`sync_swtor_local_lights`] marks `pending_upload`.
pub fn upload_swtor_local_lights(
    local_res: Option<Res<viewer::swtor_lights::SwtorLocalLightsResource>>,
    mut images: ResMut<Assets<Image>>,
    mut state: ResMut<SwtorLocalLightsUploadState>,
) {
    let Some(local_res) = local_res else {
        state.pending_upload = false;
        return;
    };
    let Some(mut image) = images.get_mut(&local_res.lights) else {
        return;
    };
    let SwtorLocalLightsUploadState {
        gpu_lights,
        grid_scratch,
        last_uploaded,
        prev_count,
        upload_generation,
        pending_upload,
        ..
    } = &mut *state;
    match last_uploaded.as_mut() {
        Some(prev) => {
            prev.clear();
            prev.extend_from_slice(gpu_lights);
        }
        None => *last_uploaded = Some(gpu_lights.clone()),
    }
    let data = image.data.get_or_insert_with(Vec::new);
    viewer::swtor_lights::GpuSwtorLocalLights::write_into_bytes_with_scratch(
        gpu_lights,
        *prev_count,
        data,
        grid_scratch,
    );
    *prev_count = gpu_lights.len();
    *upload_generation = upload_generation.wrapping_add(1);
    *pending_upload = false;
}

/// The room a player is in after walking from `prev` to `pos`, judged by the
/// doorways: the room beyond a doorway they went through, else the one they
/// were in. `None` leaves the choice to the rooms' boxes.
///
/// An outdoor room's box often covers the tombs and buildings below it, so
/// its box never lets go of a player inside one. It is given up once the
/// player stands well inside an indoor room that no doorway joins to it,
/// because they can only have got there without a doorway being seen.
/// Tracks which room zone the player or cutscene camera stands in and updates
/// ambient fill, directional lights, bloom, fog, environment cubemap, 3D colour
/// cube, and active skyscene room immediately on room switches (no blend).
// Bevy system parameters are resources, not one argument list.
#[allow(clippy::too_many_arguments, clippy::type_complexity)]
pub fn update_room_lighting(
    mut commands: Commands,
    (focus, named_room, region): (
        Res<LightFocus>,
        Option<Res<LightRoom>>,
        Option<Res<RegionBlend>>,
    ),
    (walk, floor_rooms, stages): (
        Option<Res<viewer::state::Walk>>,
        Option<Res<FloorRooms>>,
        Option<Res<viewer::state::AreaStages>>,
    ),
    studio: Option<Res<StudioLighting>>,
    tune: Res<Tuned<Lighting>>,
    area_lighting: Option<ResMut<AreaLighting>>,
    transition: Option<ResMut<RoomTransition>>,
    mut skydome_bloom: Option<ResMut<viewer::skydome::SkydomeBloomParams>>,
    mut clear_color: ResMut<ClearColor>,
    mut camera: Query<
        (
            Entity,
            &mut AmbientLight,
            Option<&mut viewer::swtor_bloom::SwtorBloomParams>,
            Option<&mut viewer::colorcube::ColorCube>,
            Option<&mut viewer::colorcube::ColorCubeParams>,
        ),
        With<MainCamera>,
    >,
    mut dir_lights: Query<(&RoomLightSlot, &mut DirectionalLight, &mut Transform)>,
    mut last_env: Local<Option<(AssetId<Image>, u32)>>,
    mut studio_and_floor: Local<(bool, (Option<Vec3>, Option<String>, usize, bool))>,
    mut outdoor_reach_cache: Local<std::collections::HashMap<usize, bool>>,
    mut cached_room_sets: Local<(
        std::collections::HashSet<String>,
        std::collections::HashSet<String>,
    )>,
    mut trackers: Local<(
        swtor_world::lighting::RoomTracker,
        swtor_world::lighting::RoomTracker,
        bool,
    )>,
) {
    let (was_studio, floor_cache) = &mut *studio_and_floor;
    if let Some(studio) = studio.as_deref()
        && studio.active
    {
        let entered_studio = !*was_studio;
        *was_studio = true;
        *last_env = None;
        if let Some(mut transition) = transition
            && transition.active_zone.is_some()
        {
            // Force a clean room-resource reapply when the creator closes.
            transition.active_zone = None;
        }
        let target_clear = if studio.css.is_some() {
            Color::srgba(0.01, 0.015, 0.03, 0.0)
        } else {
            Color::srgba(0.03, 0.04, 0.07, 0.0)
        };
        if clear_color.0 != target_clear {
            clear_color.0 = target_clear;
        }
        let (target_amb_color, target_amb_brightness) = if studio.css.is_some() {
            (Color::srgb(0.62, 0.72, 0.95), 260.0)
        } else {
            (Color::srgb(0.84, 0.87, 0.94), 140.0)
        };
        if let Ok((cam_entity, mut ambient, bloom, _cube, cube_params)) = camera.single_mut() {
            if ambient.color != target_amb_color {
                ambient.color = target_amb_color;
            }
            if (ambient.brightness - target_amb_brightness).abs() > 1e-4 {
                ambient.brightness = target_amb_brightness;
            }
            if entered_studio {
                commands
                    .entity(cam_entity)
                    .remove::<bevy::light::GeneratedEnvironmentMapLight>()
                    .remove::<bevy::light::EnvironmentMapLight>();
            }
            if let Some(mut bloom) = bloom
                && bloom.intensity != 0.0
            {
                bloom.intensity = 0.0;
            }
            if let Some(mut params) = cube_params {
                if params.blend != 0.0 {
                    params.blend = 0.0;
                }
                if params.strength != 0.0 {
                    params.strength = 0.0;
                }
            }
        }
        let (target_color, target_illum, key_dir) = if let Some(forward) = studio.css {
            let back = -forward.normalize_or(Vec3::NEG_Z);
            let right = forward.cross(Vec3::Y).normalize_or(Vec3::X);
            (
                Color::srgb(1.0, 0.95, 0.88),
                2600.0,
                back * 0.70 - right * 0.45 + Vec3::Y * 0.55,
            )
        } else {
            let turn = Quat::from_rotation_y(-studio.facing + std::f32::consts::PI);
            (
                Color::srgb(1.0, 0.96, 0.92),
                2200.0,
                turn * Vec3::new(0.45, 0.55, 0.70),
            )
        };
        let target_tf = light_transform(key_dir);
        for (slot, mut light, mut transform) in &mut dir_lights {
            if slot.0 == 0 {
                if light.color != target_color {
                    light.color = target_color;
                }
                if (light.illuminance - target_illum).abs() > 1e-4 {
                    light.illuminance = target_illum;
                }
                if *transform != target_tf {
                    *transform = target_tf;
                }
            } else if light.illuminance != 0.0 {
                light.illuminance = 0.0;
            }
        }
        return;
    }
    *was_studio = false;
    let (Some(mut area_lighting), Some(mut transition)) = (area_lighting, transition) else {
        *last_env = None;
        outdoor_reach_cache.clear();
        cached_room_sets.0.clear();
        cached_room_sets.1.clear();
        floor_cache.0 = None;
        floor_cache.1 = None;
        return;
    };
    if area_lighting.is_added() || transition.is_added() {
        *last_env = None;
        trackers.0.reset();
        trackers.1.reset();
        trackers.2 = false;
        floor_cache.0 = None;
        floor_cache.1 = None;
    }
    if area_lighting.is_added()
        || area_lighting.is_changed()
        || (cached_room_sets.0.is_empty() && cached_room_sets.1.is_empty())
    {
        outdoor_reach_cache.clear();
        floor_cache.0 = None;
        floor_cache.1 = None;
        cached_room_sets.0.clear();
        cached_room_sets.1.clear();
        for z in &area_lighting.zones {
            let key = z.zone.room.to_ascii_lowercase();
            if z.zone.lighting.outdoor {
                cached_room_sets.0.insert(key);
            } else {
                cached_room_sets.1.insert(key);
            }
        }
    }
    if area_lighting.zones.is_empty() {
        return;
    }
    // New values in `data/tuning/lighting.txt`: every room's lights are worked
    // out again, and forgetting the active room makes this frame apply its
    // cubemap strength again as well. The lights then ease to the new levels
    // like they do on a room change.
    if tune.is_changed() && !tune.is_added() {
        for zone in &mut area_lighting.zones {
            zone.room = room_light(&zone.zone.lighting, zone.ramp.as_deref(), &zone.lamps);
        }
        transition.active_zone = None;
    }
    let area_lighting = &*area_lighting;
    let Some((pos, in_cutscene)) = focus.0 else {
        return;
    };
    let (player_tracker, cutscene_tracker, was_cutscene) = &mut *trackers;
    // Pick the room zone using the unified `RoomTracker` (portals -> floor
    // collider owning room -> sticky room boxes). Cutscene cameras use their
    // own tracker that resets on cutscene entry or hard camera cuts (> 2.5 m)
    // while keeping stickiness across smooth pans along room boundaries.
    let named = named_room
        .as_deref()
        .and_then(|room| room.0.as_deref())
        .and_then(|room| {
            area_lighting
                .zones
                .iter()
                .position(|z| z.zone.room.eq_ignore_ascii_case(room))
        });
    let target_idx = if let Some(idx) = named {
        player_tracker.current_zone = Some(idx);
        player_tracker.last_pos = Some(pos.to_array());
        *was_cutscene = in_cutscene;
        idx
    } else {
        let collision_ptr = walk
            .as_deref()
            .map_or(0, |w| std::sync::Arc::as_ptr(&w.collision) as usize);
        let floor_rooms_changed = floor_rooms.as_ref().is_some_and(|f| f.is_changed());
        if floor_cache.2 != collision_ptr || floor_rooms_changed {
            floor_cache.0 = None;
            floor_cache.1 = None;
            floor_cache.2 = collision_ptr;
        }
        let cache_hit = floor_cache
            .0
            .is_some_and(|prev| pos.distance_squared(prev) < 0.0025);
        if !cache_hit {
            floor_cache.0 = Some(pos);
            floor_cache.1 =
                floor_room_at(walk.as_deref(), floor_rooms.as_deref(), pos).map(str::to_string);
            floor_cache.3 = open_ground_at(
                walk.as_deref(),
                floor_rooms.as_deref(),
                &cached_room_sets.0,
                pos,
            );
        }
        let open_zone = floor_cache
            .3
            .then(|| {
                swtor_world::lighting::outdoor_room_at(
                    area_lighting.zones.iter().map(|z| &z.zone),
                    pos.to_array(),
                )
            })
            .flatten();
        let floor_room = floor_cache.1.as_deref();
        if in_cutscene {
            const CUTSCENE_CUT_DISTANCE_M: f32 = 2.5;
            let hard_cut = !*was_cutscene
                || transition.active_zone.is_none()
                || cutscene_tracker.last_pos.is_some_and(|prev| {
                    Vec3::from_array(prev).distance_squared(pos)
                        > CUTSCENE_CUT_DISTANCE_M * CUTSCENE_CUT_DISTANCE_M
                });
            *was_cutscene = true;
            let known_zone = open_zone.or_else(|| {
                let stages = stages.as_deref().filter(|_| floor_room.is_none())?;
                stage_zone_at(&area_lighting.zones, &stages.0, pos)
            });
            if known_zone.is_some() {
                cutscene_tracker.current_zone = known_zone;
                cutscene_tracker.last_pos = Some(pos.to_array());
            }
            let Some(idx) = known_zone.or_else(|| {
                cutscene_tracker.update(
                    &area_lighting.zones,
                    |z| &z.zone,
                    &area_lighting.portal_quads,
                    &cached_room_sets.0,
                    &cached_room_sets.1,
                    pos.to_array(),
                    floor_room,
                    hard_cut,
                )
            }) else {
                return;
            };
            idx
        } else {
            let hard_reset = *was_cutscene || transition.active_zone.is_none();
            *was_cutscene = false;
            if open_zone.is_some() {
                player_tracker.current_zone = open_zone;
                player_tracker.last_pos = Some(pos.to_array());
            }
            let Some(idx) = open_zone.or_else(|| {
                player_tracker.update(
                    &area_lighting.zones,
                    |z| &z.zone,
                    &area_lighting.portal_quads,
                    &cached_room_sets.0,
                    &cached_room_sets.1,
                    pos.to_array(),
                    floor_room,
                    hard_reset,
                )
            }) else {
                return;
            };
            idx
        }
    };
    let target = &area_lighting.zones[target_idx];
    let Ok((cam_entity, mut ambient, bloom, cube, cube_params)) = camera.single_mut() else {
        return;
    };

    if light_log_enabled() {
        let illums: Vec<f32> = target.room.lights.iter().map(|l| l.illuminance).collect();
        eprintln!(
            "light {} amb {:.1} dirs {:?}",
            target.zone.room, target.room.brightness, illums
        );
    }

    let outdoor_sun = has_outdoor_sun(&target.zone.lighting);
    let outdoor_reachable = outdoor_sun
        || *outdoor_reach_cache
            .entry(target_idx)
            .or_insert_with(|| can_reach_outdoor_room(area_lighting, &target.zone.room));

    // Detect room change for discrete resources (cubemap, LUT crossfade, sky).
    // The game lights everything with one room's scheme and switches to the
    // next room's scheme at once, with no blend. Every light, the bloom, the
    // colour cube and the clear colour are therefore set to the active room's
    // values outright.
    let room_changed = transition.active_zone != Some(target_idx);
    let alpha = 1.0;
    if room_changed {
        if room_log_enabled() {
            eprintln!(
                "room {} from ({:.2}, {:.2}, {:.2})",
                target.zone.room, pos.x, pos.y, pos.z
            );
        }
        transition.active_zone = Some(target_idx);
        transition.active_sky = target
            .zone
            .lighting
            .skyscene_room
            .as_deref()
            .map(str::to_ascii_lowercase)
            .or_else(|| {
                // At a cave mouth or entryway within 2 portals of an outdoor
                // sunlit room, keep the outdoor skyscene visible through the
                // doorway instead of dropping to a black clear colour.
                (!outdoor_sun && outdoor_reachable).then(|| {
                    area_lighting
                        .zones
                        .iter()
                        .find(|z| has_outdoor_sun(&z.zone.lighting))
                        .and_then(|z| z.zone.lighting.skyscene_room.as_deref())
                        .map(str::to_ascii_lowercase)
                })?
            })
            .or_else(|| {
                // The game keeps the area's own sky in a room that names
                // none, so a window or an open roof there shows that sky.
                area_lighting
                    .lighting
                    .skyscene_room
                    .as_deref()
                    .map(str::to_ascii_lowercase)
            });
        if let Some((env, mean)) = &target.environment {
            let intensity = tune.environment_light
                * environment_share(&target.zone.lighting)
                * environment_light()
                / mean.max(0.0001);
            let env_key = (env.id(), (intensity * 100.0).round() as u32);
            if *last_env != Some(env_key) {
                *last_env = Some(env_key);
                commands
                    .entity(cam_entity)
                    .remove::<bevy::light::EnvironmentMapLight>()
                    .insert(bevy::light::GeneratedEnvironmentMapLight {
                        environment_map: env.clone(),
                        intensity,
                        ..default()
                    });
            }
        }
        if let Some(mut cc) = cube {
            let next_lut = target
                .color_cube
                .clone()
                .unwrap_or_else(|| area_lighting.identity_lut.clone());
            if cc.lut_b.id() != next_lut.id() {
                cc.lut_a = cc.lut_b.clone();
                cc.lut_b = next_lut;
                // The game's colour grading reads one table and has no blend.
                transition.lut_blend = 1.0;
            }
        }
    }

    // The active environment region changes the scheme's bloom and lays its
    // sky fog colour over the sky.
    let air = region.as_deref().map_or_else(
        || SceneAir::of(&target.zone.lighting),
        |region| region.over(&target.zone.lighting),
    );
    if let Some(sky) = skydome_bloom.as_mut() {
        sky.set_if_neq(viewer::skydome::SkydomeBloomParams {
            bloom_threshold: air.sky_bloom_cutoff,
            bloom_scale: air.sky_bloom_intensity,
            fog_tint: region.as_deref().map_or([0.0; 4], |r| r.sky_tint),
        });
    }

    // The colour cube switches with the room (set above), with no crossfade.
    transition.active_rim += (target.zone.lighting.rim - transition.active_rim) * alpha;
    if let Some(mut params) = cube_params {
        params.blend = transition.lut_blend;
        let target_strength = if target.color_cube.is_some() {
            lut_light().clamp(0.0, 1.0)
        } else {
            0.0
        };
        params.strength += (target_strength - params.strength) * alpha;
    }

    // Smoothly blend ambient fill.
    let interior_share = if outdoor_sun {
        1.0
    } else {
        tune.ambient_interior
    };
    let target_ambient_brightness = ambient_light()
        * interior_share
        * if target.environment.is_some() {
            target.room.brightness * tune.environment_ambient
        } else {
            target.room.brightness
        };
    if (ambient.brightness - target_ambient_brightness).abs() > 0.05 {
        ambient.brightness += (target_ambient_brightness - ambient.brightness) * alpha;
    }
    let a_cur = ambient.color.to_srgba();
    let a_tgt = target.room.ambient.to_srgba();
    if (a_cur.red - a_tgt.red).abs()
        + (a_cur.green - a_tgt.green).abs()
        + (a_cur.blue - a_tgt.blue).abs()
        > 0.002
    {
        ambient.color = Color::srgb(
            a_cur.red + (a_tgt.red - a_cur.red) * alpha,
            a_cur.green + (a_tgt.green - a_cur.green) * alpha,
            a_cur.blue + (a_tgt.blue - a_cur.blue) * alpha,
        );
    }

    // Smoothly blend directional room lights and sync shadow-casting state so
    // moving between outdoor and indoor zones toggles sun cascades properly.
    // Scrolling cloud shadows are evaluated per-fragment in `swtor_lighting.wgsl`
    // via `SwtorLightingUniform` + cloud/mask textures rather than scaling
    // `DirectionalLight.illuminance`.
    let area_outdoor_sun = if !outdoor_sun && outdoor_reachable {
        area_lighting
            .zones
            .iter()
            .find(|z| has_outdoor_sun(&z.zone.lighting))
            .and_then(|z| z.room.lights.first())
    } else {
        None
    };
    for (slot, mut light, mut transform) in &mut dir_lights {
        let effective_tgt = if slot.0 == 0 {
            area_outdoor_sun.or_else(|| target.room.lights.first())
        } else {
            target.room.lights.get(slot.0)
        };
        if let Some(tgt) = effective_tgt {
            let desired_illum = tgt.illuminance;
            if (light.illuminance - desired_illum).abs() > 0.1 {
                light.illuminance += (desired_illum - light.illuminance) * alpha;
            }
            let wanted_shadows = outdoor_reachable && tgt.shadows && light.illuminance > 5.0;
            if light.shadow_maps_enabled != wanted_shadows {
                light.shadow_maps_enabled = wanted_shadows;
            }
            let c_cur = light.color.to_srgba();
            let c_tgt = tgt.colour.to_srgba();
            if (c_cur.red - c_tgt.red).abs()
                + (c_cur.green - c_tgt.green).abs()
                + (c_cur.blue - c_tgt.blue).abs()
                > 0.002
            {
                light.color = Color::srgb(
                    c_cur.red + (c_tgt.red - c_cur.red) * alpha,
                    c_cur.green + (c_tgt.green - c_cur.green) * alpha,
                    c_cur.blue + (c_tgt.blue - c_cur.blue) * alpha,
                );
            }
            let target_rot = light_transform(tgt.toward).rotation;
            if transform.rotation.angle_between(target_rot) > 0.001 {
                transform.rotation = transform.rotation.slerp(target_rot, alpha);
            }
        } else {
            if light.illuminance > 0.05 {
                light.illuminance *= 1.0 - alpha;
            } else if light.illuminance > 0.0 {
                light.illuminance = 0.0;
            }
            if light.shadow_maps_enabled {
                light.shadow_maps_enabled = false;
            }
        }
    }
    // Smoothly blend the strength of the bloom. The cut-off and strength of
    // highlights and glowing parts are in the lighting images, which
    // `sync_swtor_ramp` writes together with the fog.
    if let Some(mut bloom) = bloom {
        let wanted = viewer::swtor_bloom::SwtorBloomParams::for_room(
            air.bloom,
            bloom_light(),
            tune.bloom,
            tune.bloom_max,
        );
        if (bloom.intensity - wanted.intensity).abs() > 0.001 {
            bloom.intensity += (wanted.intensity - bloom.intensity) * alpha;
        }
        if bloom.hdr_share != wanted.hdr_share {
            bloom.hdr_share = wanted.hdr_share;
        }
    }

    // Smoothly adjust clear colour between indoor space and outdoor sky.
    let dark_sky = !outdoor_sun;
    let tgt_clear = if dark_sky {
        [0.02, 0.03, 0.05]
    } else {
        [0.52, 0.62, 0.72]
    };
    let cc = clear_color.0.to_srgba();
    if (cc.red - tgt_clear[0]).abs()
        + (cc.green - tgt_clear[1]).abs()
        + (cc.blue - tgt_clear[2]).abs()
        > 0.002
    {
        // Alpha stays 0 so the empty background never blooms.
        clear_color.0 = Color::srgba(
            cc.red + (tgt_clear[0] - cc.red) * alpha,
            cc.green + (tgt_clear[1] - cc.green) * alpha,
            cc.blue + (tgt_clear[2] - cc.blue) * alpha,
            0.0,
        );
    }
}

pub fn multiplier(name: &str) -> f32 {
    std::env::var(name)
        .ok()
        .and_then(|value| value.trim().parse().ok())
        .filter(|value: &f32| value.is_finite() && *value >= 0.0)
        .unwrap_or(1.0)
}

/// `OPENHERO_LIGHT_SCALE`: a multiplier on every light a room's profile
/// makes, so two runs can be compared without a build.
pub fn light_scale() -> f32 {
    static VAL: std::sync::OnceLock<f32> = std::sync::OnceLock::new();
    *VAL.get_or_init(|| {
        std::env::var("OPENHERO_LIGHT_SCALE")
            .ok()
            .and_then(|value| value.trim().parse().ok())
            .filter(|scale: &f32| scale.is_finite() && *scale >= 0.0)
            .unwrap_or(1.0)
    })
}

/// One room's profile as Bevy lights: its ambient fill and up to three
/// directional lights.
pub struct RoomLight {
    pub ambient: Color,
    pub brightness: f32,
    pub lights: Vec<OneLight>,
}

pub struct OneLight {
    pub colour: Color,
    pub illuminance: f32,
    /// Towards the light, in Bevy's axes.
    pub toward: Vec3,
    pub shadows: bool,
}

/// The darkest and brightest colours of a room's ramp, each scaled so the
/// ramp's brightest texel is full.
///
/// The texels are a gradient of hue and relative strength, not a light
/// level; the room's own intensity sets the level. `fill_warm_space` runs
/// from black to a warm grey, and the ship's interior ramp from a dark blue
/// to a lighter one. A room that names no ramp falls back to its front
/// colour, at a tenth of it for the dark end.
pub fn ramp_ends(ramp: Option<&[[f32; 3]]>, front: [f32; 3]) -> ([f32; 3], [f32; 3]) {
    let Some(ramp) = ramp.filter(|ramp| !ramp.is_empty()) else {
        return ([front[0] * 0.1, front[1] * 0.1, front[2] * 0.1], front);
    };
    let peak = ramp
        .iter()
        .flat_map(|colour| *colour)
        .fold(0.0f32, f32::max)
        .max(0.001);
    let scale = |colour: [f32; 3]| {
        [
            colour[0] / peak * front[0],
            colour[1] / peak * front[1],
            colour[2] / peak * front[2],
        ]
    };
    (scale(ramp[0]), scale(ramp[ramp.len() - 1]))
}

/// A light standing ten metres along `toward`, shining at the origin.
///
/// `looking_at` has no answer when the light looks straight along its up
/// axis, and a ceiling light does exactly that: its up is leaned onto z
/// first so the transform is a turn rather than a nan.
pub fn light_transform(toward: Vec3) -> Transform {
    let toward = toward.normalize_or(Vec3::Y);
    let up = if toward.y.abs() > 0.99 {
        Vec3::Z
    } else {
        Vec3::Y
    };
    Transform::from_translation(toward * 10.0).looking_at(Vec3::ZERO, up)
}

/// Computes a room's primary directional light direction (pointing toward the
/// light in Bevy space) and whether that room receives directional shadows.
/// Shared by [`room_light`] and [`build_zone_ramp_pixels`] so per-room ramp
/// shaders and Bevy's directional lights always agree.
pub fn primary_light_dir_and_shadows(lighting: &swtor_world::lighting::Lighting) -> (Vec3, bool) {
    let toward = viewer::dir_to_bevy(lighting.toward());
    if lighting.three_point() {
        let key = if toward.y < 0.08 {
            Vec3::new(toward.x, 0.08, toward.z).normalize_or(Vec3::Y)
        } else {
            toward.normalize_or(Vec3::Y)
        };
        (key, lighting.shadows)
    } else if has_outdoor_sun(lighting) {
        let toward = if toward.y < 0.0 { -toward } else { toward };
        let sun_dir = if toward.y < 0.35 {
            Vec3::new(toward.x, 0.55, toward.z).normalize_or(Vec3::new(0.4, 0.75, 0.5).normalize())
        } else {
            toward.normalize_or(Vec3::new(0.4, 0.75, 0.5).normalize())
        };
        (sun_dir, lighting.shadows)
    } else {
        (Vec3::new(0.25, 0.94, 0.22).normalize(), false)
    }
}

/// Turns a room's profile into the lights the viewer spawns.
///
/// A `three_point` room gets its key light along `light_azimuth`/
/// `light_polar`, a fill from the other side in the profile's side colour and
/// a rim in its back colour. A `textured` room gets no sun, because the game
/// shades it from the ramp its `illumination_map` names: its brightest end
/// lights the room from above and its darkest from below. Both get an ambient
/// fill mixed from the front and side colours, tinted the way the room is and
/// strong enough to carry an interior on its own.
pub fn room_light(
    lighting: &swtor_world::lighting::Lighting,
    ramp: Option<&[[f32; 3]]>,
    lamps: &[swtor_world::lighting::Lamp],
) -> RoomLight {
    let luma = |c: [f32; 3]| 0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2];
    let mix = |a: [f32; 3], b: [f32; 3], t: f32| {
        [
            a[0] + (b[0] - a[0]) * t,
            a[1] + (b[1] - a[1]) * t,
            a[2] + (b[2] - a[2]) * t,
        ]
    };
    let colour = |c: [f32; 3]| Color::srgb(c[0], c[1], c[2]);
    let ramp = ramp.filter(|_| lighting.takes_ramp());
    // An ambient and a diffuse colour can add up to more than white.
    let front = lighting.front.map(|channel| channel.min(1.0));
    let fill = mix(front, lighting.side, 0.5);
    // The ambient's colour carries the room's tint; its strength carries the
    // brightness, so a grey side light does not dim the tint as well.
    let brightest = fill[0].max(fill[1]).max(fill[2]).max(0.001);
    let tint = [
        fill[0] / brightest,
        fill[1] / brightest,
        fill[2] / brightest,
    ];
    let scale = light_scale();
    let tune = Lighting::current();
    let mut lights = Vec::new();
    let (primary_dir, primary_shadows) = primary_light_dir_and_shadows(lighting);
    if lighting.three_point() {
        lights.push(OneLight {
            colour: colour(front),
            illuminance: tune.key_light * lighting.intensity * luma(front),
            toward: primary_dir,
            shadows: primary_shadows,
        });
    } else if has_outdoor_sun(lighting) {
        let (_low, high) = ramp_ends(ramp, front);
        lights.push(OneLight {
            colour: colour(high),
            illuminance: tune.outdoor_sun * lighting.intensity,
            toward: primary_dir,
            shadows: primary_shadows,
        });
    } else {
        let (_low, high) = ramp_ends(ramp, front);
        lights.push(OneLight {
            colour: colour(high),
            illuminance: tune.ramp_high_light * lighting.intensity * ramp_light(),
            toward: primary_dir,
            shadows: primary_shadows,
        });
    }
    let _ = lamps;
    for light in &mut lights {
        light.illuminance *= scale;
    }
    RoomLight {
        ambient: colour(tint),
        brightness: scale * tune.ambient_fill * lighting.intensity * luma(fill),
        lights,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Reads the byte back as `swtor_shadow_tier` does in the shader.
    #[test]
    fn a_ramp_keeps_the_shadow_tier() {
        for tier in 0..6 {
            let byte = shadow_quality_row3_byte(tier);
            let code = (f32::from(byte) / 255.0 * 5.0).round() as u32;
            let quality = code % 3;
            let read = code - quality + if quality < 2 { 1 - quality } else { quality };
            assert_eq!(read, tier);
        }
        assert_eq!(shadow_quality_row3_byte(1), 0, "a new ramp is Medium");
    }

    #[test]
    fn a_lamp_for_walls_alone_is_listed_and_a_far_one_for_characters_is_not() {
        use viewer::swtor_lights::*;
        let walls = SWTOR_LIGHT_FLAG_DO_GRANNY;
        let people = SWTOR_LIGHT_FLAG_DO_CHARACTERS;
        assert!(lamp_listed(walls, 5.0, Some(500.0)));
        assert!(lamp_listed(SWTOR_LIGHT_FLAG_DO_HEIGHTMAPS, 5.0, Some(1.0)));
        assert!(lamp_listed(SWTOR_LIGHT_FLAG_DO_SPEED_TREE, 5.0, Some(1.0)));
        assert!(lamp_listed(SWTOR_LIGHT_FLAG_DO_WATER, 5.0, Some(1.0)));
        assert!(lamp_listed(people, 5.0, Some(84.0)));
        assert!(!lamp_listed(people, 5.0, Some(86.0)));
        assert!(lamp_listed(people, 5.0, None));
        assert!(!lamp_listed(0, 5.0, Some(1.0)));
    }

    /// A flat square 40 m wide at `height`, as one placed model.
    fn slab(height: f32) -> swtor_world::areas::Placed {
        use fmt_swtor::gr2;
        let corner = |x: f32, z: f32| gr2::Vertex {
            position: [x, 0.0, z],
            ..Default::default()
        };
        swtor_world::areas::Placed {
            room: String::new(),
            path: "slab.gr2".into(),
            position: [0.0, height, 0.0],
            scale: [1.0; 3],
            rotation: [0.0; 3],
            model: std::sync::Arc::new(gr2::Model {
                kind: gr2::Kind::Model,
                bounds: Default::default(),
                meshes: vec![gr2::Mesh {
                    name: "slab".into(),
                    vertex_size: 0,
                    vertices: vec![
                        corner(-2.0, -2.0),
                        corner(2.0, -2.0),
                        corner(2.0, 2.0),
                        corner(-2.0, 2.0),
                    ],
                    indices: vec![0, 1, 2, 0, 2, 3],
                    pieces: vec![],
                    bones: vec![],
                }],
                materials: vec![],
                skeleton: vec![],
                attachments: vec![],
            }),
            tint: None,
            env_blend: None,
            casts_sun_shadow: true,
            casts_lamp_shadow: true,
        }
    }

    #[test]
    fn open_ground_beats_the_box_of_a_room_below_it() {
        let outdoor = std::collections::HashSet::from(["valley".to_string()]);
        let at = |floors: &[(f32, &str)]| {
            let placed: Vec<_> = floors.iter().map(|(h, _)| slab(*h)).collect();
            let walk = viewer::state::Walk {
                collision: std::sync::Arc::new(swtor_world::collision::Collision::from_placed(
                    &placed,
                )),
                ..Default::default()
            };
            let rooms = FloorRooms {
                by_collider: floors.iter().map(|(_, r)| r.to_string()).collect(),
            };
            open_ground_at(
                Some(&walk),
                Some(&rooms),
                &outdoor,
                Vec3::new(1.0, 2.0, 3.0),
            )
        };
        assert!(at(&[(0.0, "valley"), (-9.0, "tomb")]));
        assert!(at(&[(0.0, "_everywhere_"), (-9.0, "tomb")]));
        assert!(!at(&[(0.0, "tomb"), (-9.0, "valley")]));
        assert!(!at(&[(0.0, "valley"), (9.0, "tomb")]), "under a roof");
        assert!(!at(&[(0.0, "valley"), (9.0, "valley")]), "inside a hull");
        assert!(
            at(&[(0.0, "_everywhere_"), (9.0, "valley")]),
            "under an arch"
        );
        assert!(!at(&[(9.0, "tomb")]), "nothing below");
    }

    #[test]
    fn a_lamp_cone_stays_narrow_enough_for_its_shadow_map() {
        assert_eq!(lamp_cone(1.3, 1.57), (1.3, LAMP_OUTER_ANGLE_MAX));
        assert_eq!(
            lamp_cone(1.5, 1.57),
            (LAMP_OUTER_ANGLE_MAX, LAMP_OUTER_ANGLE_MAX)
        );
        assert_eq!(lamp_cone(0.72, 1.15), (0.72, 1.15));
    }

    /// A lamp of brightness 1 with a reach of 10 m, `distance` metres from the
    /// camera and in front of it.
    fn shadow_candidate(bits: u64, distance: f32) -> LampShadowCandidate {
        LampShadowCandidate {
            entity: Entity::from_bits(bits),
            distance,
            range: 10.0,
            brightness: 1.0,
            behind: false,
            was_caster: false,
        }
    }

    #[test]
    fn a_lamp_casts_by_the_distance_from_its_box() {
        // The camera is 30 m outside a lamp's reach when the lamp is 30 m plus
        // 1.414 times that reach away.
        let edge = 30.0 + 10.0 * std::f32::consts::SQRT_2;
        let lamps = [
            shadow_candidate(1, edge - 0.1),
            shadow_candidate(2, edge + 1.0),
            shadow_candidate(3, 35.0),
        ];
        let chosen = select_lamp_shadow_casters(&lamps, 16, 30.0);
        assert_eq!(chosen, [Entity::from_bits(3), Entity::from_bits(1)]);
        // Without a limit the edge is exact.
        let past = [
            shadow_candidate(4, edge + 0.1),
            shadow_candidate(5, edge - 0.1),
        ];
        let chosen = select_lamp_shadow_casters(&past, EVERY_LAMP, 30.0);
        assert_eq!(chosen, [Entity::from_bits(5)]);
        assert!(select_lamp_shadow_casters(&lamps, 0, 30.0).is_empty());
        assert!(select_lamp_shadow_casters(&lamps, 16, 0.0).is_empty());
    }

    #[test]
    fn only_the_devices_layers_hold_back_an_unlimited_choice() {
        let lamps: Vec<_> = (1..=300)
            .map(|i| shadow_candidate(i, i as f32 * 0.1))
            .collect();
        let (all, short) = lamp_shadows_that_fit(&lamps, EVERY_LAMP, 30.0, usize::MAX);
        assert_eq!((all.len(), short), (300, false));
        // A device with 256 layers and one other spot.
        let layers = lamp_shadow_layers(256, 1, 2048);
        assert_eq!(layers, 255);
        let (fit, short) = lamp_shadows_that_fit(&lamps, EVERY_LAMP, 30.0, layers);
        assert_eq!((fit.len(), short), (255, true));
        assert_eq!(fit[0], Entity::from_bits(1), "the nearest lamp stays");
        assert!(!fit.contains(&Entity::from_bits(300)));
        // A smaller limit in the settings is not a shortage of layers.
        let (few, short) = lamp_shadows_that_fit(&lamps, 6, 30.0, layers);
        assert_eq!((few.len(), short), (6, false));
        assert_eq!(lamp_shadow_layers(4, 5, 2048), 0);
        // Past 2048 pixels four lamps have a layer each. The others share.
        assert_eq!(lamp_shadow_layers(256, 1, 4096), 4 + 251 * 4);
        assert_eq!(lamp_shadow_layers(3, 0, 4096), 3);
    }

    #[test]
    fn a_lamps_map_is_as_wide_as_the_picture_of_the_suns_cascades() {
        for (resolution, cascades, wanted) in [
            (512, 4, 1024),
            (1024, 3, 2048),
            (2048, 4, 4096),
            (4096, 4, 4096),
            (2048, 2, 2048),
            (4096, 1, 4096),
        ] {
            assert_eq!(spot_shadow_size(resolution, cascades), wanted);
        }
    }

    #[test]
    fn the_large_maps_stay_with_their_lamps() {
        let mut lamps: Vec<_> = (1..=6)
            .map(|i| shadow_candidate(i, 10.0 + i as f32))
            .collect();
        let casters: std::collections::HashSet<Entity> = lamps.iter().map(|l| l.entity).collect();
        let first_four: std::collections::HashSet<Entity> =
            lamps[..4].iter().map(|l| l.entity).collect();
        let mut large = std::collections::HashSet::new();
        choose_large_lamp_shadows(&lamps, &casters, 30.0, (6, 4096), &mut large);
        assert_eq!(large, first_four);
        // The camera turns away from one of them and comes a little nearer to
        // another lamp. Nothing changes.
        lamps[0].behind = true;
        lamps[4].distance = 13.5;
        for _ in 0..3 {
            choose_large_lamp_shadows(&lamps, &casters, 30.0, (6, 4096), &mut large);
            assert_eq!(large, first_four);
        }
        // A lamp that shows clearly more takes the place of the weakest one.
        lamps[4].distance = 4.0;
        choose_large_lamp_shadows(&lamps, &casters, 30.0, (6, 4096), &mut large);
        assert_eq!(large.len(), 4);
        assert!(large.contains(&lamps[4].entity) && !large.contains(&lamps[3].entity));
        // Up to 2048 pixels every caster has a whole layer, if there are enough.
        choose_large_lamp_shadows(&lamps, &casters, 30.0, (8, 2048), &mut large);
        assert_eq!(large, casters);
        choose_large_lamp_shadows(&lamps, &casters, 30.0, (4, 2048), &mut large);
        assert_eq!(large.len(), 3);
        assert!(large.contains(&lamps[4].entity));
    }

    #[test]
    fn many_lamps_share_the_layers_that_are_there() {
        for (size, layers, whole_at_most) in [(2048, 8, 8), (4096, 6, 4)] {
            assert_eq!(layers_for_lamps(size), layers);
            for casters in 0..=4 * layers {
                let whole = whole_layer_maps(casters, layers, size);
                let needed = whole + (casters - whole).div_ceil(4);
                assert!(needed <= layers, "{casters} lamps need {needed} layers");
                assert!(whole <= whole_at_most.min(casters));
                // One more whole map would not fit.
                if whole < whole_at_most.min(casters) {
                    assert!(whole + 1 + (casters - whole - 1).div_ceil(4) > layers);
                }
            }
            // No lamp loses its shadow. The texture grows for that many.
            assert_eq!(whole_layer_maps(4 * layers + 1, layers, size), 4);
        }
    }

    #[test]
    fn a_directional_lamps_view_volume_reaches_behind_the_lamp() {
        use viewer::swtor_lights::*;
        let mut lamp = make_test_local_light_source("room_a", 0.0);
        lamp.light_type = SWTOR_LIGHT_TYPE_DIRECTIONAL;
        lamp.half_extents = Vec3::new(2.0, 3.0, 5.0);
        (lamp.dir, lamp.proj_right, lamp.proj_up) = SwtorLocalLightSource::projection_basis(
            Quat::from_rotation_x(std::f32::consts::FRAC_PI_2),
        );
        let at = Vec3::new(7.0, 4.0, -3.0);
        let mut app = App::new();
        app.add_systems(Update, fit_lamp_frusta);
        let entity = app
            .world_mut()
            .spawn((
                lamp_shadow_light(&lamp),
                lamp.shadow_projection(at, true),
                Frustum::default(),
            ))
            .id();
        app.update();
        let frustum = app.world().get::<Frustum>(entity).unwrap();
        let holds = |offset: Vec3| {
            let ball = bevy::camera::primitives::Sphere {
                center: (at + offset).into(),
                radius: 0.1,
            };
            frustum.intersects_sphere(&ball, true)
        };
        assert!(holds(Vec3::Y * 4.5) && holds(Vec3::NEG_Y * 4.5));
        assert!(!holds(Vec3::Y * 5.5) && !holds(Vec3::NEG_Y * 5.5));
        assert!(holds(Vec3::X * 1.9) && !holds(Vec3::X * 2.5));
        assert!(holds(Vec3::Z * 2.9) && !holds(Vec3::Z * 3.5));
        // The light's range holds the whole box.
        assert!(lamp_shadow_light(&lamp).range >= lamp.half_extents.length());
    }

    #[test]
    fn the_lamps_whose_shadows_show_most_are_chosen() {
        let first = |lamps: &[LampShadowCandidate]| select_lamp_shadow_casters(lamps, 1, 30.0)[0];
        let plain = shadow_candidate(1, 12.0);
        let one = Entity::from_bits(1);
        let two = Entity::from_bits(2);
        // The nearer, the brighter and the larger lamp each win.
        let other = |change: fn(&mut LampShadowCandidate)| {
            let mut lamp = shadow_candidate(2, 12.0);
            change(&mut lamp);
            first(&[plain, lamp])
        };
        assert_eq!(other(|l| l.distance = 6.0), two);
        assert_eq!(other(|l| l.distance = 20.0), one);
        assert_eq!(other(|l| l.brightness = 2.0), two);
        assert_eq!(other(|l| l.brightness = 0.5), one);
        assert_eq!(other(|l| l.range = 20.0), two);
        // A bright lamp far away can matter more than a dim one close by.
        assert_eq!(
            other(|l| {
                l.distance = 20.0;
                l.brightness = 5.0;
            }),
            two
        );
        // A lamp that lights nothing in front of the camera comes last.
        assert_eq!(
            other(|l| {
                l.distance = 11.0;
                l.behind = true;
            }),
            one
        );
        // Shadows that have almost faded out are worth little.
        assert_eq!(
            other(|l| {
                l.distance = 44.0;
                l.brightness = 5.0;
            }),
            one
        );
    }

    #[test]
    fn a_lamp_keeps_its_shadow_until_another_is_clearly_better() {
        let mut first = shadow_candidate(1, 10.0);
        let mut second = shadow_candidate(2, 10.0);
        let pick = |a: LampShadowCandidate, b: LampShadowCandidate| {
            select_lamp_shadow_casters(&[a, b], 1, 30.0)[0]
        };
        first.was_caster = true;
        // The camera walks back and forth between the two lamps.
        for step in [0.0, 0.5, 1.0, 0.5, 0.0, -0.5, -1.0] {
            first.distance = 10.0 + step;
            second.distance = 10.0 - step;
            assert_eq!(pick(first, second), first.entity, "at {step} m");
        }
        first.distance = 14.0;
        second.distance = 6.0;
        assert_eq!(pick(first, second), second.entity);
        // The new lamp then keeps the map on the way back.
        first.was_caster = false;
        second.was_caster = true;
        first.distance = 9.5;
        second.distance = 10.5;
        assert_eq!(pick(first, second), second.entity);
    }

    #[test]
    fn cinematic_key_light_sits_upper_camera_left_and_ambient_lower_right() {
        // Camera at origin looking toward -Z: forward = -Z, back = +Z, right = +X, up = +Y.
        let cam = GlobalTransform::from(Transform::IDENTITY);
        let cine = CinematicLighting::default();
        let key =
            cinematic_light_direction(&cam, cine.key_horizontal_deg, cine.key_vertical_deg, false);
        assert!(key.z > 0.0, "key should shine from the camera's side");
        assert!(
            key.x < 0.0,
            "positive horizontal angle should sit camera-left"
        );
        assert!(key.y > 0.5, "positive vertical angle should sit above");

        let flipped =
            cinematic_light_direction(&cam, cine.key_horizontal_deg, cine.key_vertical_deg, true);
        assert!(
            flipped.x > 0.0,
            "flip_side should mirror horizontal angle to camera-right"
        );

        let amb = cinematic_light_direction(
            &cam,
            cine.ambient_horizontal_deg,
            cine.ambient_vertical_deg,
            false,
        );
        assert!(
            amb.z > 0.0,
            "ambient fill should shine from the camera's side"
        );
        assert!(
            amb.x > 0.0,
            "negative horizontal angle should sit camera-right"
        );
        assert!(
            amb.y < 0.0,
            "negative vertical angle should sit slightly below"
        );

        let clamped = clamp_character_light_elevation(Vec3::new(0.1, 0.99, 0.1).normalize());
        assert!(
            (clamped.y - CHARACTER_LIGHT_MAX_SIN_ELEVATION).abs() < 1e-4,
            "steep overhead room light should clamp to sin(40 deg)"
        );
    }

    #[test]
    fn indoor_zone_uniform_disables_directional_shadows_while_outdoor_keeps_them() {
        let profile = swtor_world::lighting::Profile::read(
            "interiorScheme",
            "~0|4|10|is_outdoor|5|false|24|cast_directional_shadows|5|false|18|static_light_model|8|textured|11|light_polar|3|179|",
        )
        .expect("valid profile");
        let mut indoor = swtor_world::lighting::Lighting::of(&profile);
        let indoor_u = build_zone_lighting_uniform(&indoor);
        assert_eq!(
            indoor_u.flags_and_sky_boost.x, 1.0,
            "use_room_dir flag should be set"
        );
        assert_eq!(
            indoor_u.room_light.w, 0.0,
            "indoor room should disable shadow sampling"
        );

        indoor.outdoor = true;
        indoor.shadows = true;
        indoor.polar = 139.0;
        let outdoor_u = build_zone_lighting_uniform(&indoor);
        assert_eq!(outdoor_u.flags_and_sky_boost.x, 1.0);
        assert_eq!(
            outdoor_u.room_light.w, 1.0,
            "outdoor sun room should enable shadow sampling"
        );
        assert_eq!(
            outdoor_u.shadow_override.x, 0.0,
            "default shadow override should respect per-room sample_shadows"
        );
    }

    #[test]
    fn studio_css_lighting_populates_warm_key_and_cool_ambient() {
        let css_studio = StudioLighting {
            active: true,
            facing: 0.0,
            css: Some(Vec3::NEG_Z),
        };
        let params = resolve_cinematic_params(Some(&css_studio), None, None, None, Vec3::Y);
        assert!(
            params.enabled,
            "Character Select CSS lighting must be enabled"
        );
        assert!(
            params.key_color[0] > params.key_color[2] && params.key_color[0] > 0.5,
            "Character Select key color should be warm"
        );
        assert!(
            params.ambient_color[2] > params.ambient_color[0] && params.ambient_color[2] > 0.2,
            "Character Select ambient fill should be cool blue"
        );
        assert!(params.use_char_light_dir);

        let mut uniform = viewer::uber::SwtorLightingUniform::from_room(
            [1.0, 1.0, 1.0],
            1.0,
            0.45,
            0.25,
            viewer::uber::SwtorFogParams::default(),
            viewer::uber::SwtorRoomLightParams::default(),
            true,
        );
        uniform.apply_cinematic(params);
        assert_eq!(uniform.css_key_dir.w, 1.0);
        assert!((uniform.css_key_color.x - params.key_color[0]).abs() < 1e-6);
        assert!((uniform.css_ambient_color.z - params.ambient_color[2]).abs() < 1e-6);

        let creator_studio = StudioLighting {
            active: true,
            facing: 0.4,
            css: None,
        };
        let creator_params =
            resolve_cinematic_params(Some(&creator_studio), None, None, None, Vec3::Y);
        assert!(creator_params.enabled);
        assert!(creator_params.key_color[0] > creator_params.key_color[2]);
        assert!(creator_params.ambient_color[2] > creator_params.ambient_color[0]);
    }

    #[test]
    fn cinematic_override_and_base_weight_above_one_retain_f32_precision() {
        let cam = GlobalTransform::from(Transform::IDENTITY);
        let cine = CinematicLighting {
            active: true,
            directional_intensity: 1.45,
            key_color: [0.625, 0.5125, 0.4125],
            ambient_color: [0.193, 0.211, 0.247],
            shadow_override: viewer::uber::SwtorShadowOverride::RoomDefault,
            ..Default::default()
        };
        let cine_params = resolve_cinematic_params(None, None, Some(&cine), Some(&cam), Vec3::Y);
        assert!(cine_params.enabled);
        assert!((cine_params.base_weight - 1.45).abs() < 1e-6);
        assert_eq!(
            cine_params.shadow_override,
            viewer::uber::SwtorShadowOverride::RoomDefault
        );

        let mut uniform = viewer::uber::SwtorLightingUniform::default();
        uniform.apply_cinematic(cine_params);
        assert!(
            (uniform.css_ambient_color.w - 1.45).abs() < 1e-6,
            "base_weight > 1.0 must not be clamped to 1.0"
        );
        assert!((uniform.css_key_color.x - 0.625).abs() < 1e-6);
        assert!((uniform.css_ambient_color.z - 0.247).abs() < 1e-6);
        assert_eq!(
            uniform.shadow_override.x, 0.0,
            "outdoor daytime cutscene should keep room shadow flag"
        );

        let ov = CinematicLightData {
            enabled: true,
            key_direction: Vec3::new(0.2, 0.8, 0.5).normalize(),
            key_color: [1.35, 1.15, 0.95],
            key_intensity: 1.75,
            ambient_color: [0.22, 0.26, 0.34],
            shadow_override: viewer::uber::SwtorShadowOverride::ForceOff,
            shadow_flags: CinematicShadowFlags {
                force_off: true,
                force_ambient_off: true,
                dither_cinematic_multiplier: 0.4,
                ..Default::default()
            },
        };
        let ov_params = resolve_cinematic_params(None, Some(&ov), Some(&cine), Some(&cam), Vec3::Y);
        assert!((ov_params.base_weight - 1.75).abs() < 1e-6);
        assert_eq!(ov_params.key_color, [1.35, 1.15, 0.95]);
        assert_eq!(
            ov_params.shadow_override,
            viewer::uber::SwtorShadowOverride::ForceOff
        );
        assert!(ov_params.force_ambient_off);
        assert!((ov_params.shadow_dither_mult - 0.4).abs() < 1e-6);
        uniform.apply_cinematic(ov_params);
        assert!((uniform.css_ambient_color.w - 1.75).abs() < 1e-6);
        assert_eq!(uniform.shadow_override.x, -1.0);
        assert_eq!(uniform.shadow_override.y, 1.0);
        assert!((uniform.cloud_flags.y - 0.4).abs() < 1e-6);

        let scrolling = swtor_world::lighting::ScrollingLight {
            enabled: true,
            tile_rate: 20.0,
            u_speed: 0.5,
            v_speed: -0.25,
            mask_tile_rate: 40.0,
            mask_u_speed: 0.1,
            mask_v_speed: 0.2,
            final_brightness: 0.6,
            final_contrast: 1.2,
            ..Default::default()
        };
        // The first step starts from the clock time (4 s), so the texture
        // offset is (2, -1) game units and the mask offset is (0.4, 0.8).
        let mut scroll = swtor_world::lighting::CloudScroll::default();
        scroll.advance(&scrolling, 4.0, 0.016);
        uniform.apply_cloud(cloud_params_for(&scrolling, Some(&scroll)));
        assert_eq!(uniform.cloud_flags.x, 1.0);
        assert!((uniform.cloud_offset.x - 2.0 / 20.0).abs() < 1e-6);
        assert!((uniform.cloud_offset.y + 1.0 / 20.0).abs() < 1e-6);
        assert!((uniform.cloud_offset.z - 0.4 / 40.0).abs() < 1e-6);
        assert!((uniform.cloud_offset.w - 0.8 / 40.0).abs() < 1e-6);
        assert!((uniform.cloud_params.x - 0.005).abs() < 1e-6);
        assert!((uniform.cloud_params.z - 1.2).abs() < 1e-6);
        assert!((uniform.cloud_params.w - 0.6).abs() < 1e-6);
        // Later steps add speed times the frame time.
        scroll.advance(&scrolling, 4.5, 0.5);
        assert!((scroll.offset[0] - 2.25).abs() < 1e-5);
        assert!((scroll.offset[1] + 1.125).abs() < 1e-5);
    }

    #[test]
    fn per_room_npc_ramp_assignment_uses_owning_room_instead_of_global_ramp() {
        let mut images = Assets::<Image>::default();

        let outdoor_profile = swtor_world::lighting::Profile::read(
            "outdoorScheme",
            "~0|4|10|is_outdoor|4|true|24|cast_directional_shadows|4|true|18|static_light_model|8|textured|11|light_polar|3|135|",
        )
        .expect("outdoor profile");
        let indoor_profile = swtor_world::lighting::Profile::read(
            "indoorScheme",
            "~0|4|10|is_outdoor|5|false|24|cast_directional_shadows|5|false|18|static_light_model|8|textured|11|light_polar|3|175|",
        )
        .expect("indoor profile");

        let outdoor_lighting = swtor_world::lighting::Lighting::of(&outdoor_profile);
        let indoor_lighting = swtor_world::lighting::Lighting::of(&indoor_profile);

        let area_lighting = AreaLighting {
            lighting: outdoor_lighting.clone(),
            lamps: Vec::new(),
            fx_lights: Vec::new(),
            ramp: None,
            ramp_shadow: None,
            environment: None,
            color_cube: None,
            identity_lut: Handle::default(),
            cloud_texture: None,
            cloud_mask_texture: None,
            zones: vec![
                LoadedZone {
                    zone: swtor_world::lighting::RoomZone {
                        room: "outdoor_plaza".to_string(),
                        min: [-50.0, -10.0, -50.0],
                        max: [50.0, 40.0, 50.0],
                        lighting: outdoor_lighting.clone(),
                    },
                    room: room_light(&outdoor_lighting, None, &[]),
                    ramp: None,
                    ramp_shadow: None,
                    lamps: Vec::new(),
                    environment: None,
                    color_cube: None,
                    cloud_texture: None,
                    cloud_mask_texture: None,
                },
                LoadedZone {
                    zone: swtor_world::lighting::RoomZone {
                        room: "cantina_interior".to_string(),
                        min: [10.0, 0.0, 10.0],
                        max: [25.0, 12.0, 25.0],
                        lighting: indoor_lighting.clone(),
                    },
                    room: room_light(&indoor_lighting, None, &[]),
                    ramp: None,
                    ramp_shadow: None,
                    lamps: Vec::new(),
                    environment: None,
                    color_cube: None,
                    cloud_texture: None,
                    cloud_mask_texture: None,
                },
            ],
            portals: std::collections::HashMap::new(),
            portal_quads: Vec::new(),
            sky_anchors: std::collections::HashMap::new(),
        };

        let room_ramps = build_room_ramps(&area_lighting, &mut images);
        let indoor_npc = resolve_npc_room_handle(
            None,
            Vec3::new(15.0, 2.0, 15.0),
            Some(&area_lighting),
            &room_ramps,
        );
        let outdoor_npc = resolve_npc_room_handle(
            None,
            Vec3::new(-20.0, 2.0, -20.0),
            Some(&area_lighting),
            &room_ramps,
        );

        assert_eq!(
            indoor_npc.ramp.id(),
            room_ramps.for_room("cantina_interior").ramp.id(),
            "NPC inside cantina should receive cantina ramp handle"
        );
        assert_eq!(
            indoor_npc.lighting.id(),
            room_ramps.for_room("cantina_interior").lighting.id(),
            "NPC inside cantina should receive cantina lighting buffer"
        );
        assert_eq!(
            outdoor_npc.ramp.id(),
            room_ramps.for_room("outdoor_plaza").ramp.id(),
            "NPC in plaza should receive outdoor plaza ramp handle"
        );
        assert_ne!(
            indoor_npc.ramp.id(),
            outdoor_npc.ramp.id(),
            "NPCs in different rooms must not share the same ramp handle"
        );
    }

    fn make_test_lighting(
        outdoor: bool,
        shadows: bool,
        polar: f32,
    ) -> swtor_world::lighting::Lighting {
        let profile = swtor_world::lighting::Profile::read(
            if outdoor { "outdoorTest" } else { "indoorTest" },
            &format!(
                "~0|4|10|is_outdoor|{}|24|cast_directional_shadows|{}|18|static_light_model|8|textured|11|light_polar|3|{polar}|",
                if outdoor { "4|true" } else { "5|false" },
                if shadows { "4|true" } else { "5|false" },
            ),
        )
        .expect("valid test profile");
        swtor_world::lighting::Lighting::of(&profile)
    }

    fn make_test_zone(
        room: &str,
        min: [f32; 3],
        max: [f32; 3],
        lighting: swtor_world::lighting::Lighting,
    ) -> LoadedZone {
        LoadedZone {
            zone: swtor_world::lighting::RoomZone {
                room: room.to_string(),
                min,
                max,
                lighting: lighting.clone(),
            },
            room: room_light(&lighting, None, &[]),
            ramp: None,
            ramp_shadow: None,
            lamps: Vec::new(),
            environment: None,
            color_cube: None,
            cloud_texture: None,
            cloud_mask_texture: None,
        }
    }

    fn make_test_lamp(room: &str, casts_shadows: bool) -> RoomLamp {
        RoomLamp {
            room: room.to_string(),
            strength: 1.0,
            restrict_to_room: true,
            casts_shadows,
            fade: 0.0,
            target_fade: 0.0,
        }
    }

    #[test]
    fn lamp_shadow_limit_overrides_tuning_default() {
        if std::env::var_os("OPENHERO_LAMP_SHADOWS").is_some() {
            return;
        }
        assert_eq!(
            lamp_shadow_count_with_limit(None),
            Lighting::current().lamp_shadows_near
        );
        assert_eq!(
            lamp_shadow_count_with_limit(Some(&LampShadowLimit(None))),
            Lighting::current().lamp_shadows_near
        );
        assert_eq!(
            lamp_shadow_count_with_limit(Some(&LampShadowLimit(Some(1)))),
            1
        );
        assert_eq!(
            lamp_shadow_count_with_limit(Some(&LampShadowLimit(Some(4)))),
            4
        );
    }

    #[test]
    fn lamps_rank_by_size_and_distance() {
        let box10 = Vec3::splat(10.0);
        // A larger and a closer lamp each rank higher.
        assert!(lamp_rank(box10 * 2.0, 10.0, false) > lamp_rank(box10, 10.0, false));
        assert!(lamp_rank(box10, 10.0, false) > lamp_rank(box10, 20.0, false));
        // The depth counts half.
        assert_eq!(
            lamp_rank(Vec3::new(1.0, 1.0, 20.0), 10.0, false),
            lamp_rank(Vec3::new(10.0, 1.0, 1.0), 10.0, false)
        );
        // The weight is 2 up to 80 metres and 1 from 120 metres.
        assert!((lamp_rank(box10, 80.0, false) - 0.25).abs() < 1e-5);
        assert!((lamp_rank(box10, 100.0, false) - 0.15).abs() < 1e-5);
        assert!((lamp_rank(box10, 200.0, false) - 0.05).abs() < 1e-5);
        // A lamp that the limit turned off has to be clearly better to return.
        assert!(lamp_rank(box10, 9.0, true) < lamp_rank(box10, 10.0, false));
        assert!(lamp_rank(box10, 0.0, false).is_finite());
    }

    #[test]
    fn a_lamp_past_the_lit_limit_keeps_its_shadow_until_it_is_dark() {
        use viewer::swtor_lights::SWTOR_LIGHT_TYPE_OMNI;
        if std::env::var_os("OPENHERO_LAMP_SHADOWS").is_some()
            || std::env::var_os("OPENHERO_LAMP_REACH").is_some()
        {
            return;
        }
        let mut app = lamp_shadow_app(EVERY_LAMP);
        app.insert_resource(make_test_area(Vec::new()));
        app.insert_resource(LitLampLimit(2)).insert_resource(
            bevy::time::TimeUpdateStrategy::ManualDuration(std::time::Duration::from_millis(100)),
        );
        let down = Quat::from_rotation_x(std::f32::consts::FRAC_PI_2);
        let near = spawn_test_lamp(
            &mut app,
            SWTOR_LIGHT_TYPE_OMNI,
            Vec3::new(0.0, 0.0, -2.0),
            down,
            true,
        );
        let far = spawn_test_lamp(
            &mut app,
            SWTOR_LIGHT_TYPE_OMNI,
            Vec3::new(0.0, 0.0, -8.0),
            down,
            true,
        );
        app.update();
        assert!(casts_now(&app, near) && casts_now(&app, far));

        app.world_mut().resource_mut::<LitLampLimit>().0 = 1;
        let fade = |app: &App| app.world().get::<RoomLamp>(far).unwrap().fade;
        for _ in 0..15 {
            app.update();
        }
        assert!((fade(&app) - 0.5).abs() < 0.06, "{}", fade(&app));
        assert!(casts_now(&app, far), "it still gives light");
        for _ in 0..18 {
            app.update();
        }
        assert_eq!(fade(&app), 0.0);
        assert!(!casts_now(&app, far));
        assert!(casts_now(&app, near));

        app.world_mut().resource_mut::<LitLampLimit>().0 = 2;
        for _ in 0..15 {
            app.update();
        }
        assert!((fade(&app) - 0.5).abs() < 0.06, "{}", fade(&app));
        assert!(casts_now(&app, far));
    }

    /// A lamp of the area at `at` that looks along `turn`'s +Z.
    fn spawn_test_lamp(
        app: &mut App,
        light_type: u32,
        at: Vec3,
        turn: Quat,
        casts: bool,
    ) -> Entity {
        use viewer::swtor_lights::SwtorLocalLightSource;
        let (dir, proj_right, proj_up) = SwtorLocalLightSource::projection_basis(turn);
        let source = SwtorLocalLightSource {
            light_type,
            dir,
            proj_right,
            proj_up,
            ..make_test_local_light_source("room_a", 0.0)
        };
        let placed = Transform::from_translation(at)
            .with_rotation(Quat::from_rotation_arc(Vec3::NEG_Z, dir));
        app.world_mut()
            .spawn((
                placed,
                GlobalTransform::from(placed),
                Visibility::Hidden,
                make_test_lamp("room_a", casts),
                source,
            ))
            .id()
    }

    /// The lamps are chosen for a camera at the origin that looks along -Z.
    fn lamp_shadow_app(limit: usize) -> App {
        Lighting::publish(Lighting::default());
        let mut app = App::new();
        app.add_plugins((MinimalPlugins, viewer::tune::TuningPlugin))
            .insert_resource(LightFocus(Some((Vec3::ZERO, false))))
            .insert_resource(LampShadowLimit(Some(limit)))
            .add_systems(Update, shadow_near_lamps);
        app.world_mut()
            .spawn((MainCamera, GlobalTransform::from(Transform::IDENTITY)));
        app
    }

    fn casts_now(app: &App, lamp: Entity) -> bool {
        app.world()
            .get::<SpotLight>(lamp)
            .is_some_and(|light| light.shadow_maps_enabled)
    }

    #[test]
    fn every_kind_of_casting_lamp_gets_a_map_up_to_the_limit() {
        use viewer::swtor_lights::*;
        if std::env::var_os("OPENHERO_LAMP_SHADOWS").is_some() {
            return;
        }
        let mut app = lamp_shadow_app(2);
        let down = Quat::from_rotation_x(std::f32::consts::FRAC_PI_2);
        let mut lamp = |light_type, distance: f32, casts| {
            let at = Vec3::new(0.0, 0.0, -distance);
            spawn_test_lamp(&mut app, light_type, at, down, casts)
        };
        let silent = lamp(SWTOR_LIGHT_TYPE_OMNI, 2.0, false);
        let omni = lamp(SWTOR_LIGHT_TYPE_OMNI, 4.0, true);
        let spot = lamp(SWTOR_LIGHT_TYPE_SPOT, 6.0, true);
        let directional = lamp(SWTOR_LIGHT_TYPE_DIRECTIONAL, 8.0, true);
        let projected = lamp(SWTOR_LIGHT_TYPE_PROJECTED, 10.0, true);
        let far = lamp(SWTOR_LIGHT_TYPE_OMNI, 50.0, true);
        let casting = [omni, spot, directional, projected];

        for limit in [2, 3, EVERY_LAMP, 1, 0] {
            app.world_mut().resource_mut::<LampShadowLimit>().0 = Some(limit);
            app.update();
            for (index, &lamp) in casting.iter().enumerate() {
                assert_eq!(casts_now(&app, lamp), index < limit, "{index} of {limit}");
            }
            assert!(!casts_now(&app, silent), "it does not cast in the game");
            assert!(!casts_now(&app, far), "the camera is over 30 m outside it");
        }
    }

    #[test]
    fn the_sun_takes_no_lamp_shadow_away() {
        if std::env::var_os("OPENHERO_LAMP_SHADOWS").is_some() {
            return;
        }
        let mut app = lamp_shadow_app(4);
        app.world_mut().spawn(DirectionalLight {
            shadow_maps_enabled: true,
            ..default()
        });
        let lamps = [2.0, 4.0, 6.0, 8.0].map(|distance: f32| {
            let at = Vec3::new(0.0, 0.0, -distance);
            let omni = viewer::swtor_lights::SWTOR_LIGHT_TYPE_OMNI;
            spawn_test_lamp(&mut app, omni, at, Quat::IDENTITY, true)
        });
        app.update();
        assert!(lamps.iter().all(|&lamp| casts_now(&app, lamp)));
    }

    #[test]
    fn a_lamps_shadow_light_looks_along_the_lamp_and_gives_no_light() {
        use viewer::swtor_lights::*;
        if std::env::var_os("OPENHERO_LAMP_SHADOWS").is_some() {
            return;
        }
        let mut app = lamp_shadow_app(4);
        let down = viewer::model::placement_rotation([90.0, -99.06, 0.0]);
        let at = Vec3::new(0.0, 5.0, -4.0);
        let lamp = spawn_test_lamp(&mut app, SWTOR_LIGHT_TYPE_OMNI, at, down, true);
        app.update();
        let world = app.world();
        let light = world.get::<SpotLight>(lamp).unwrap();
        let source = world.get::<SwtorLocalLightSource>(lamp).unwrap();
        let placed = world.get::<GlobalTransform>(lamp).unwrap();
        assert!(placed.forward().distance(source.dir) < 1e-5);
        assert!(placed.forward().distance(Vec3::NEG_Y) < 1e-5);
        assert_eq!(light.intensity, 0.0);
        assert_eq!(light.shadow_map_near_z, source.shadow_near());
        assert_eq!(
            (light.shadow_depth_bias, light.shadow_normal_bias),
            (0.0, 0.0)
        );
        let map = world.get::<SpotLightShadowProjection>(lamp).unwrap();
        assert_eq!(*map, source.shadow_projection(placed.translation(), true));
        // The camera sees the light wherever it sees a corner of the box.
        assert_eq!(light.range, source.half_extents.length());
        assert_eq!(
            light.outer_angle,
            source.shadow_cone_angle(LAMP_OUTER_ANGLE_MAX)
        );
        // Things the camera cannot see still cast.
        let layers = world
            .get::<bevy::camera::visibility::RenderLayers>(lamp)
            .unwrap();
        for layer in [0, SHADOW_ONLY_RENDER_LAYER] {
            assert!(layers.intersects(&bevy::camera::visibility::RenderLayers::layer(layer)));
        }
    }

    #[test]
    fn a_lamp_without_a_usable_angle_takes_no_map() {
        if std::env::var_os("OPENHERO_LAMP_SHADOWS").is_some() {
            return;
        }
        let mut app = lamp_shadow_app(1);
        let omni = viewer::swtor_lights::SWTOR_LIGHT_TYPE_OMNI;
        let mut lamp = |z: f32| {
            let at = Vec3::new(0.0, 0.0, z);
            spawn_test_lamp(&mut app, omni, at, Quat::IDENTITY, true)
        };
        let (flat, other) = (lamp(-2.0), lamp(-8.0));
        app.world_mut()
            .get_mut::<viewer::swtor_lights::SwtorLocalLightSource>(flat)
            .unwrap()
            .shadow_angle = std::f32::consts::FRAC_PI_2;
        app.update();
        assert!(!casts_now(&app, flat));
        assert!(casts_now(&app, other), "the map goes to the next lamp");
    }

    #[test]
    fn can_reach_outdoor_room_handles_direct_multihop_and_isolated_rooms() {
        let outdoor = make_test_lighting(true, true, 135.0);
        let indoor = make_test_lighting(false, false, 175.0);

        let mut area_lighting = AreaLighting {
            lighting: outdoor.clone(),
            lamps: Vec::new(),
            fx_lights: Vec::new(),
            ramp: None,
            ramp_shadow: None,
            environment: None,
            color_cube: None,
            identity_lut: Handle::default(),
            cloud_texture: None,
            cloud_mask_texture: None,
            zones: vec![
                make_test_zone(
                    "courtyard",
                    [-50.0, -5.0, -50.0],
                    [50.0, 20.0, 50.0],
                    outdoor,
                ),
                make_test_zone(
                    "foyer",
                    [60.0, -5.0, -10.0],
                    [80.0, 10.0, 10.0],
                    indoor.clone(),
                ),
                make_test_zone(
                    "hallway",
                    [85.0, -5.0, -10.0],
                    [105.0, 10.0, 10.0],
                    indoor.clone(),
                ),
                make_test_zone(
                    "office",
                    [110.0, -5.0, -10.0],
                    [130.0, 10.0, 10.0],
                    indoor.clone(),
                ),
                make_test_zone(
                    "bunker",
                    [200.0, -5.0, -10.0],
                    [220.0, 10.0, 10.0],
                    indoor.clone(),
                ),
                make_test_zone("vault", [225.0, -5.0, -10.0], [245.0, 10.0, 10.0], indoor),
            ],
            portals: std::collections::HashMap::new(),
            portal_quads: Vec::new(),
            sky_anchors: std::collections::HashMap::new(),
        };

        assert!(can_reach_outdoor_room(&area_lighting, "courtyard"));
        assert!(!can_reach_outdoor_room(&area_lighting, "foyer"));
        assert!(!can_reach_outdoor_room(&area_lighting, "bunker"));

        area_lighting.portals.insert(
            "Courtyard".to_string(),
            ["foyer".to_string()].into_iter().collect(),
        );
        area_lighting.portals.insert(
            "Foyer".to_string(),
            ["courtyard".to_string(), "Hallway".to_string()]
                .into_iter()
                .collect(),
        );
        area_lighting.portals.insert(
            "hallway".to_string(),
            ["foyer".to_string(), "office".to_string()]
                .into_iter()
                .collect(),
        );
        area_lighting.portals.insert(
            "office".to_string(),
            ["hallway".to_string()].into_iter().collect(),
        );
        area_lighting.portals.insert(
            "bunker".to_string(),
            ["vault".to_string()].into_iter().collect(),
        );
        area_lighting.portals.insert(
            "vault".to_string(),
            ["bunker".to_string()].into_iter().collect(),
        );

        assert!(can_reach_outdoor_room(&area_lighting, "courtyard"));
        assert!(can_reach_outdoor_room(&area_lighting, "foyer"));
        assert!(can_reach_outdoor_room(&area_lighting, "FOYER"));
        assert!(can_reach_outdoor_room(&area_lighting, "hallway"));
        // Three portals from the courtyard exceeds MAX_OUTDOOR_SHADOW_HOPS (2).
        assert!(!can_reach_outdoor_room(&area_lighting, "office"));
        assert!(!can_reach_outdoor_room(&area_lighting, "bunker"));
        assert!(!can_reach_outdoor_room(&area_lighting, "vault"));
    }

    #[test]
    fn update_room_lighting_disables_and_restores_directional_shadows_by_portal_reachability() {
        Lighting::publish(Lighting::default());

        let outdoor = make_test_lighting(true, true, 135.0);
        let indoor = make_test_lighting(false, false, 175.0);

        let mut portals = std::collections::HashMap::new();
        portals.insert(
            "courtyard".to_string(),
            ["foyer".to_string()].into_iter().collect(),
        );
        portals.insert(
            "foyer".to_string(),
            ["courtyard".to_string()].into_iter().collect(),
        );
        portals.insert(
            "bunker".to_string(),
            ["vault".to_string()].into_iter().collect(),
        );
        portals.insert(
            "vault".to_string(),
            ["bunker".to_string()].into_iter().collect(),
        );

        let area_lighting = AreaLighting {
            lighting: outdoor.clone(),
            lamps: Vec::new(),
            fx_lights: Vec::new(),
            ramp: None,
            ramp_shadow: None,
            environment: None,
            color_cube: None,
            identity_lut: Handle::default(),
            cloud_texture: None,
            cloud_mask_texture: None,
            zones: vec![
                make_test_zone(
                    "courtyard",
                    [-20.0, -5.0, -20.0],
                    [20.0, 20.0, 20.0],
                    outdoor,
                ),
                make_test_zone(
                    "foyer",
                    [40.0, -5.0, -10.0],
                    [60.0, 10.0, 10.0],
                    indoor.clone(),
                ),
                make_test_zone("bunker", [140.0, -5.0, -10.0], [160.0, 10.0, 10.0], indoor),
            ],
            portals,
            portal_quads: Vec::new(),
            sky_anchors: std::collections::HashMap::new(),
        };

        let mut app = App::new();
        app.add_plugins((MinimalPlugins, viewer::tune::TuningPlugin));
        app.insert_resource(ClearColor::default());
        app.insert_resource(LightFocus(Some((Vec3::new(50.0, 0.0, 0.0), false))));
        app.insert_resource(area_lighting);
        app.insert_resource(RoomTransition {
            active_zone: None,
            active_sky: None,
            lut_blend: 0.0,
            active_rim: 0.0,
        });
        app.add_systems(Update, update_room_lighting);

        app.world_mut().spawn((MainCamera, AmbientLight::default()));
        let dir_light = app
            .world_mut()
            .spawn((
                RoomLightSlot(0),
                DirectionalLight {
                    shadow_maps_enabled: false,
                    ..default()
                },
                Transform::default(),
            ))
            .id();

        app.update();
        assert!(
            app.world()
                .get::<DirectionalLight>(dir_light)
                .unwrap()
                .shadow_maps_enabled,
            "portal-connected indoor foyer should preserve outdoor sun shadow maps"
        );

        app.world_mut().resource_mut::<LightFocus>().0 = Some((Vec3::new(150.0, 0.0, 0.0), false));
        app.update();
        assert!(
            !app.world()
                .get::<DirectionalLight>(dir_light)
                .unwrap()
                .shadow_maps_enabled,
            "isolated indoor bunker must disable directional shadow maps"
        );

        app.world_mut().resource_mut::<LightFocus>().0 = Some((Vec3::new(0.0, 0.0, 0.0), false));
        app.update();
        assert!(
            app.world()
                .get::<DirectionalLight>(dir_light)
                .unwrap()
                .shadow_maps_enabled,
            "returning to the outdoor courtyard must restore directional shadow maps"
        );
    }

    fn make_test_portal(
        from: &str,
        to: &str,
        center: [f32; 3],
        half_w: f32,
        half_h: f32,
    ) -> swtor_world::lighting::RoomPortal {
        swtor_world::lighting::RoomPortal {
            from: from.to_string(),
            to: to.to_string(),
            center,
            corners: [
                [center[0] - half_w, center[1] - half_h, center[2]],
                [center[0] + half_w, center[1] - half_h, center[2]],
                [center[0] + half_w, center[1] + half_h, center[2]],
                [center[0] - half_w, center[1] + half_h, center[2]],
            ],
            normal: [0.0, 0.0, -1.0],
            axis_u: [1.0, 0.0, 0.0],
            axis_v: [0.0, 1.0, 0.0],
            half_extents_xz: [half_w, half_h],
        }
    }

    #[test]
    fn portal_crossing_switches_active_room_at_doorway_plane() {
        Lighting::publish(Lighting::default());
        let indoor = make_test_lighting(false, false, 150.0);
        let area_lighting = AreaLighting {
            lighting: indoor.clone(),
            lamps: Vec::new(),
            fx_lights: Vec::new(),
            ramp: None,
            ramp_shadow: None,
            environment: None,
            color_cube: None,
            identity_lut: Handle::default(),
            cloud_texture: None,
            cloud_mask_texture: None,
            zones: vec![
                // Overlapping bounds around z = -10 so box distance alone would not switch at z = -10.
                make_test_zone(
                    "room_a",
                    [-10.0, -5.0, -14.0],
                    [10.0, 10.0, 0.0],
                    indoor.clone(),
                ),
                make_test_zone("room_b", [-10.0, -5.0, -25.0], [10.0, 10.0, -6.0], indoor),
            ],
            portals: std::collections::HashMap::new(),
            portal_quads: vec![make_test_portal(
                "room_a",
                "room_b",
                [0.0, 1.0, -10.0],
                2.0,
                2.0,
            )],
            sky_anchors: std::collections::HashMap::new(),
        };

        let mut app = App::new();
        app.add_plugins((MinimalPlugins, viewer::tune::TuningPlugin));
        app.insert_resource(ClearColor::default());
        app.insert_resource(LightFocus(Some((Vec3::new(0.0, 1.0, -5.0), false))));
        app.insert_resource(area_lighting);
        app.insert_resource(RoomTransition {
            active_zone: None,
            active_sky: None,
            lut_blend: 0.0,
            active_rim: 0.0,
        });
        app.add_systems(Update, update_room_lighting);
        app.world_mut().spawn((MainCamera, AmbientLight::default()));

        app.update();
        assert_eq!(
            app.world().resource::<RoomTransition>().active_zone,
            Some(0)
        );

        // Walk up to just before the portal plane: stays in room_a.
        app.world_mut().resource_mut::<LightFocus>().0 = Some((Vec3::new(0.0, 1.0, -9.8), false));
        app.update();
        assert_eq!(
            app.world().resource::<RoomTransition>().active_zone,
            Some(0)
        );

        // Cross the portal plane at z = -10.0: switches to room_b immediately.
        app.world_mut().resource_mut::<LightFocus>().0 = Some((Vec3::new(0.0, 1.0, -10.2), false));
        app.update();
        assert_eq!(
            app.world().resource::<RoomTransition>().active_zone,
            Some(1)
        );
    }

    /// Ajunta Pall's tomb on Korriban lies under the outdoor room, whose box
    /// covers all of it. A walk in through the front keeps the tomb's own
    /// lighting in every room, and so does a walk that starts with the
    /// outdoor room still up.
    #[test]
    fn live_a_tomb_under_the_outdoor_room_is_lit_as_a_tomb() {
        let Some(install) = tor_vfs::Install::find().and_then(|r| tor_vfs::Install::open(&r).ok())
        else {
            return;
        };
        let parsed = swtor_world::areas::ParsedArea::read(&install, "4611686022825732973").unwrap();
        let portals = swtor_world::lighting::room_portal_quads_from(&parsed);
        let zones: Vec<LoadedZone> = swtor_world::lighting::room_zones_from(&parsed)
            .unwrap()
            .into_iter()
            .map(|z| {
                let mut zone = make_test_zone(&z.room, z.min, z.max, z.lighting.clone());
                zone.zone = z;
                zone
            })
            .collect();
        let sets = |outdoor: bool| -> std::collections::HashSet<String> {
            zones
                .iter()
                .filter(|z| z.zone.lighting.outdoor == outdoor)
                .map(|z| z.zone.room.to_ascii_lowercase())
                .collect()
        };
        let (outdoors, indoors) = (sets(true), sets(false));
        let outside = zones
            .iter()
            .position(|z| z.zone.room == "baseroom")
            .unwrap();
        // The same rule as `update_room_lighting` for a player on foot.
        let walk = |start: usize, path: &[Vec3]| -> Vec<String> {
            let mut tracker = swtor_world::lighting::RoomTracker {
                current_zone: Some(start),
                last_pos: path.first().map(|p| p.to_array()),
            };
            let mut rooms = vec![zones[start].zone.room.clone()];
            for leg in path.windows(2) {
                let steps = (leg[0].distance(leg[1]) / 0.12).ceil() as usize;
                for i in 0..steps {
                    let pos = leg[0].lerp(leg[1], (i + 1) as f32 / steps as f32);
                    let cur = tracker
                        .update(
                            &zones,
                            |z| &z.zone,
                            &portals,
                            &outdoors,
                            &indoors,
                            pos.to_array(),
                            None,
                            false,
                        )
                        .unwrap();
                    if rooms.last() != Some(&zones[cur].zone.room) {
                        rooms.push(zones[cur].zone.room.clone());
                    }
                }
            }
            rooms
        };
        let v = Vec3::new;
        let hall = [
            v(-117.0, -30.0, 73.3),
            v(-117.0, -30.0, 140.0),
            v(-117.0, -25.0, 188.0),
            v(-77.0, -25.0, 188.0),
        ];
        let entrance = [
            v(-125.0, -6.0, -2.5),
            v(-97.0, -6.0, -2.5),
            v(-97.0, -15.0, -37.0),
            v(-97.0, -25.0, -67.0),
            v(-60.0, -28.0, -67.0),
            v(-60.0, -28.0, 38.0),
            v(-110.0, -26.0, 38.0),
            v(-117.0, -26.0, 60.0),
        ];
        let walked_in: Vec<Vec3> = entrance.iter().chain(&hall).copied().collect();
        let rooms = walk(outside, &walked_in);
        assert_eq!(rooms[0], "baseroom");
        assert!(
            rooms[1..].iter().all(|r| r.starts_with("tomb_01_new")),
            "{rooms:?}"
        );
        assert!(rooms.len() > 8, "{rooms:?}");
        // The save this was reported from stands between two rooms' boxes.
        let stuck = walk(outside, &hall);
        assert!(stuck.len() > 3, "{stuck:?}");
        assert!(
            stuck[1..].iter().all(|r| r.starts_with("tomb_01_new")),
            "{stuck:?}"
        );
        // On the ground above the tomb it is still outdoors.
        let above = walk(outside, &[v(-60.0, 5.0, -60.0), v(-60.0, 5.0, 60.0)]);
        assert_eq!(above, ["baseroom"]);
    }

    #[test]
    fn shadow_near_lamps_lights_four_hops_through_open_doorways_and_culls_behind_camera() {
        Lighting::publish(Lighting::default());
        let indoor = make_test_lighting(false, false, 150.0);
        let portal_quads = vec![
            make_test_portal("r0", "r1", [0.0, 1.0, -10.0], 2.0, 2.0),
            make_test_portal("r1", "r2", [0.0, 1.0, -20.0], 2.0, 2.0),
            make_test_portal("r2", "r3", [0.0, 1.0, -30.0], 2.0, 2.0),
            make_test_portal("r3", "r4", [0.0, 1.0, -40.0], 2.0, 2.0),
        ];
        let area_lighting = AreaLighting {
            lighting: indoor.clone(),
            lamps: Vec::new(),
            fx_lights: Vec::new(),
            ramp: None,
            ramp_shadow: None,
            environment: None,
            color_cube: None,
            identity_lut: Handle::default(),
            cloud_texture: None,
            cloud_mask_texture: None,
            zones: vec![
                make_test_zone(
                    "r0",
                    [-10.0, -5.0, -10.0],
                    [10.0, 10.0, 10.0],
                    indoor.clone(),
                ),
                make_test_zone(
                    "r1",
                    [-10.0, -5.0, -20.0],
                    [10.0, 10.0, -10.0],
                    indoor.clone(),
                ),
                make_test_zone(
                    "r2",
                    [-10.0, -5.0, -30.0],
                    [10.0, 10.0, -20.0],
                    indoor.clone(),
                ),
                make_test_zone(
                    "r3",
                    [-10.0, -5.0, -40.0],
                    [10.0, 10.0, -30.0],
                    indoor.clone(),
                ),
                make_test_zone("r4", [-10.0, -5.0, -50.0], [10.0, 10.0, -40.0], indoor),
            ],
            portals: std::collections::HashMap::new(),
            portal_quads,
            sky_anchors: std::collections::HashMap::new(),
        };

        let mut app = App::new();
        app.add_plugins((MinimalPlugins, viewer::tune::TuningPlugin));
        app.insert_resource(LightFocus(Some((Vec3::new(0.0, 1.0, 0.0), false))));
        app.insert_resource(area_lighting);
        app.insert_resource(RoomTransition {
            active_zone: Some(0),
            active_sky: None,
            lut_blend: 0.0,
            active_rim: 0.0,
        });
        app.add_systems(Update, shadow_near_lamps);

        let cam_tf =
            Transform::from_xyz(0.0, 1.0, 0.0).looking_at(Vec3::new(0.0, 1.0, -10.0), Vec3::Y);
        let cam = app
            .world_mut()
            .spawn((MainCamera, cam_tf, GlobalTransform::from(cam_tf)))
            .id();

        let lamp = app
            .world_mut()
            .spawn((
                RoomLamp {
                    strength: 100.0,
                    room: "r4".to_string(),
                    restrict_to_room: true,
                    casts_shadows: false,
                    fade: 0.0,
                    target_fade: 0.0,
                },
                Visibility::Hidden,
                GlobalTransform::from(Transform::from_xyz(0.0, 2.0, -45.0)),
            ))
            .id();

        app.update();
        assert!(
            app.world().get::<RoomLamp>(lamp).unwrap().target_fade > 0.5,
            "lamp 4 portal hops away should be lit when looking down the open doorway chain"
        );

        // Turn camera around (+Z): portals are behind the camera so r4 is culled.
        let away_tf =
            Transform::from_xyz(0.0, 1.0, 0.0).looking_at(Vec3::new(0.0, 1.0, 10.0), Vec3::Y);
        *app.world_mut().get_mut::<Transform>(cam).unwrap() = away_tf;
        *app.world_mut().get_mut::<GlobalTransform>(cam).unwrap() = GlobalTransform::from(away_tf);
        app.update();
        assert_eq!(
            app.world().get::<RoomLamp>(lamp).unwrap().target_fade,
            0.0,
            "lamp 4 portal hops away should turn off when looking away from the doorway"
        );
    }

    #[test]
    fn empty_outdoor_rooms_cache_is_not_rebuilt_every_frame() {
        let indoor = make_test_lighting(false, false, 175.0);
        let al = AreaLighting {
            lighting: indoor.clone(),
            lamps: Vec::new(),
            fx_lights: Vec::new(),
            ramp: None,
            ramp_shadow: None,
            environment: None,
            color_cube: None,
            identity_lut: Handle::default(),
            cloud_texture: None,
            cloud_mask_texture: None,
            zones: vec![make_test_zone(
                "indoor_a",
                [-10.0, -5.0, -10.0],
                [10.0, 10.0, 10.0],
                indoor,
            )],
            portals: Default::default(),
            portal_quads: Default::default(),
            sky_anchors: Default::default(),
        };
        let mut cached = std::collections::HashSet::new();
        let mut built = false;

        // First frame builds the cache even though there are zero outdoor rooms.
        assert!(sync_cached_outdoor_rooms(
            Some(&al),
            false,
            &mut cached,
            &mut built
        ));
        assert!(built);
        assert!(cached.is_empty());

        // Subsequent frames reuse the empty cache instead of rebuilding.
        assert!(!sync_cached_outdoor_rooms(
            Some(&al),
            false,
            &mut cached,
            &mut built
        ));
        assert!(built);

        // An area change forces a rebuild.
        assert!(sync_cached_outdoor_rooms(
            Some(&al),
            true,
            &mut cached,
            &mut built
        ));
        assert!(built);

        // Unloading the area clears the built flag so the next area rebuilds.
        assert!(!sync_cached_outdoor_rooms(
            None,
            false,
            &mut cached,
            &mut built
        ));
        assert!(!built);
    }

    fn make_test_local_light_source(
        room: &str,
        fade: f32,
    ) -> viewer::swtor_lights::SwtorLocalLightSource {
        let (dir, right, up) =
            viewer::swtor_lights::SwtorLocalLightSource::projection_basis(Quat::IDENTITY);
        viewer::swtor_lights::SwtorLocalLightSource {
            light_type: viewer::swtor_lights::SWTOR_LIGHT_TYPE_OMNI,
            color: [1.0, 0.8, 0.6],
            intensity: 2.0,
            range: 10.0,
            half_extents: Vec3::splat(10.0),
            inv_rear_falloff: 1.0,
            dir,
            proj_right: right,
            proj_up: up,
            inner_angle: 0.5,
            outer_angle: 0.8,
            shadow_angle: 1.0,
            shadow_dead_zone: 0.05,
            shadow_depth_bias: 0.0,
            range_factor: 1.0,
            flags: viewer::swtor_lights::SWTOR_LIGHT_FLAG_DO_CHARACTERS
                | viewer::swtor_lights::SWTOR_LIGHT_FLAG_DO_GRANNY,
            gobo_uv_rect: [0.0; 4],
            falloff_v: -1.0,
            ramp_v: -1.0,
            room: room.to_string(),
            restrict_to_room: false,
            fade,
            target_fade: fade,
        }
    }

    fn read_uploaded_light_count(app: &App, handle: &Handle<Image>) -> f32 {
        let images = app.world().resource::<Assets<Image>>();
        let image = images.get(handle).expect("lights image present");
        let data = image.data.as_ref().expect("lights image bytes present");
        let offset = 9 * viewer::swtor_lights::MAX_LOCAL_LIGHTS * 16;
        f32::from_le_bytes(data[offset..offset + 4].try_into().unwrap())
    }

    #[test]
    fn local_lights_skip_steady_state_and_update_on_fx_spawn_and_despawn() {
        let mut app = App::new();
        let mut images = Assets::<Image>::default();
        let lights_handle = images.add(viewer::swtor_lights::GpuSwtorLocalLights::empty_image());
        let gobo_handle = images.add(Image::default());
        let falloff_handle = images.add(Image::default());

        app.insert_resource(images);
        app.insert_resource(viewer::swtor_lights::SwtorLocalLightsResource {
            lights: lights_handle.clone(),
            gobo_atlas: gobo_handle,
            falloff_ramp_atlas: falloff_handle,
            gobo_rects: Default::default(),
            falloff_rows: Default::default(),
            ramp_rows: Default::default(),
            falloff_ramp_height: 1,
        });
        app.init_resource::<StudioLighting>();
        app.init_resource::<SwtorLocalLightsUploadState>();
        app.add_systems(
            Update,
            (
                sync_swtor_local_lights,
                upload_swtor_local_lights.run_if(swtor_local_lights_pending_upload),
            )
                .chain(),
        );

        let cam = app
            .world_mut()
            .spawn((MainCamera, GlobalTransform::from_xyz(0.0, 2.0, 0.0)))
            .id();

        // First frame uploads empty list (0 lights) and clears pending_upload.
        app.update();
        assert_eq!(read_uploaded_light_count(&app, &lights_handle), 0.0);
        assert!(
            !app.world()
                .resource::<SwtorLocalLightsUploadState>()
                .pending_upload
        );

        // Steady-state frame: no changes, pending_upload remains false.
        app.update();
        assert!(
            !app.world()
                .resource::<SwtorLocalLightsUploadState>()
                .pending_upload
        );

        // Dynamic FxAreaLamp spawn updates the uploaded image on the same frame.
        let fx_entity = app
            .world_mut()
            .spawn((
                GlobalTransform::from_xyz(1.0, 1.0, 1.0),
                FxAreaLamp {
                    room: "room_a".to_string(),
                    base_intensity: 2.0,
                    fade: 1.0,
                },
                make_test_local_light_source("room_a", 1.0),
            ))
            .id();
        app.update();
        assert_eq!(read_uploaded_light_count(&app, &lights_handle), 1.0);
        assert!(
            !app.world()
                .resource::<SwtorLocalLightsUploadState>()
                .pending_upload
        );

        // Steady-state frame after spawn does not re-upload.
        app.update();
        assert!(
            !app.world()
                .resource::<SwtorLocalLightsUploadState>()
                .pending_upload
        );

        // Small camera jitter below 0.2m threshold does not trigger rebuild.
        *app.world_mut().get_mut::<GlobalTransform>(cam).unwrap() =
            GlobalTransform::from_xyz(0.05, 2.0, 0.0);
        app.update();
        assert!(
            !app.world()
                .resource::<SwtorLocalLightsUploadState>()
                .pending_upload
        );

        // StudioLighting activation clears uploaded lights; deactivation restores them.
        app.world_mut().resource_mut::<StudioLighting>().active = true;
        app.update();
        assert_eq!(read_uploaded_light_count(&app, &lights_handle), 0.0);
        app.world_mut().resource_mut::<StudioLighting>().active = false;
        app.update();
        assert_eq!(read_uploaded_light_count(&app, &lights_handle), 1.0);

        // Despawning the FxAreaLamp updates the uploaded image on the same frame.
        app.world_mut().entity_mut(fx_entity).despawn();
        app.update();
        assert_eq!(read_uploaded_light_count(&app, &lights_handle), 0.0);
    }

    fn make_test_area(zones: Vec<LoadedZone>) -> AreaLighting {
        AreaLighting {
            lighting: make_test_lighting(true, true, 135.0),
            lamps: Vec::new(),
            fx_lights: Vec::new(),
            ramp: None,
            ramp_shadow: None,
            environment: None,
            color_cube: None,
            identity_lut: Handle::default(),
            cloud_texture: None,
            cloud_mask_texture: None,
            zones,
            portals: Default::default(),
            portal_quads: Vec::new(),
            sky_anchors: Default::default(),
        }
    }

    /// The number of the room a ramp image tells world surfaces they are in.
    fn ramp_room_number(images: &Assets<Image>, ramp: &Handle<Image>) -> u32 {
        let data = images.get(ramp).and_then(|i| i.data.as_ref()).unwrap();
        let texel = (3 * viewer::uber::RAMP_WIDTH + 8) * 4;
        u32::from(u16::from_le_bytes([data[texel], data[texel + 1]]))
    }

    /// A scheme that names a red ramp, with the given name and light model.
    fn red_ramp_lighting(name: &str, model: &str) -> swtor_world::lighting::Lighting {
        let blob = format!(
            "~0|7|10|is_outdoor|4|true|24|cast_directional_shadows|4|true|18|static_light_model|{}|{model}|11|light_polar|3|179|16|illumination_map|22|/art/lights/red_ramp_d|18|static_light_front|8|#1,1,1,1|17|static_light_side|17|#0.15,0.15,0.15,1|",
            model.len()
        );
        swtor_world::lighting::Lighting::of(
            &swtor_world::lighting::Profile::read(name, &blob).expect("profile"),
        )
    }

    #[test]
    fn a_three_point_room_leaves_the_ramp_it_names_alone() {
        let red = [[1.0, 0.0, 0.0]; 64];
        let lit_end = (2 * viewer::uber::RAMP_WIDTH + viewer::uber::RAMP_WIDTH - 1) * 4;
        let end_of = |model: &str| {
            let lighting = red_ramp_lighting("Area", model);
            let pixels = build_zone_ramp_pixels(&lighting, Some(&red), Some(&red));
            [pixels[lit_end], pixels[lit_end + 1], pixels[lit_end + 2]]
        };
        assert_eq!(end_of("textured"), [255, 0, 0]);
        let [r, g, b] = end_of("three_point");
        assert!(r == g && g == b, "the colours are grey: {r} {g} {b}");
        // Halfway between the side colour and the front colour.
        assert!((i32::from(g) - 147).abs() <= 2, "{g}");
    }

    #[test]
    fn a_room_lit_by_the_areas_scheme_does_not_stand_for_the_area() {
        let area = red_ramp_lighting("Area", "three_point");
        let bridge = make_test_lighting(false, false, 175.0);
        let zone = |room: &str, lighting: &swtor_world::lighting::Lighting| {
            make_test_zone(room, [-500.0; 3], [500.0; 3], lighting.clone())
        };
        let picked = |zones: Vec<LoadedZone>| {
            let area = make_test_area(zones);
            outdoor_zone(&area).map(|zone| zone.zone.room.clone())
        };
        assert_eq!(
            picked(vec![
                zone("bridge", &bridge),
                zone("audio_regions", &area),
                zone("Area", &area),
            ])
            .as_deref(),
            Some("Area")
        );
        // A room with a sun of its own comes first, and an area without any
        // sun is lit by its own scheme.
        let sunny = make_test_lighting(true, true, 135.0);
        assert_eq!(
            picked(vec![zone("plaza", &sunny), zone("Area", &area)]).as_deref(),
            Some("plaza")
        );
        assert_eq!(
            picked(vec![zone("bridge", &bridge), zone("Area", &bridge)]).as_deref(),
            Some("Area")
        );
    }

    #[test]
    fn a_console_takes_the_light_of_the_room_it_stands_in() {
        let area = red_ramp_lighting("Area", "three_point");
        let deck = make_test_lighting(false, false, 175.0);
        assert!(!deck.is_area_scheme());
        let lighting = make_test_area(vec![
            make_test_zone("spawners", [-5.0; 3], [5.0; 3], area.clone()),
            make_test_zone("bridge", [-30.0; 3], [30.0; 3], deck),
            make_test_zone("Area", [-500.0; 3], [500.0; 3], area),
        ]);
        let mut images = Assets::<Image>::default();
        let ramps = build_room_ramps(&lighting, &mut images);
        let at = |hint: Option<&str>, x: f32| {
            resolve_placeable_room_handle(hint, Vec3::new(x, 0.0, 0.0), Some(&lighting), &ramps)
                .ramp
                .id()
        };
        let bridge = ramps.for_room("bridge").ramp.id();
        // The room that places the console has no light of its own.
        assert_eq!(at(Some("spawners"), 1.0), bridge);
        assert_eq!(at(None, 1.0), bridge);
        // A console just past the edge still belongs to the room.
        assert_eq!(at(None, 30.3), bridge);
        // A room that names a scheme keeps what it places.
        assert_eq!(at(Some("bridge"), 200.0), bridge);
        assert_eq!(at(None, 200.0), ramps.for_room("Area").ramp.id());
    }

    #[test]
    fn fleet_lamps_carry_the_number_their_rooms_surfaces_carry() -> Result<(), String> {
        let Some(root) = tor_vfs::Install::find() else {
            return Ok(());
        };
        let install = tor_vfs::Install::open(&root).map_err(|error| error.to_string())?;
        let parsed = swtor_world::areas::ParsedArea::read(&install, "4611686198204660000")?;
        let zones = swtor_world::lighting::room_zones_from(&parsed)?;
        let area = make_test_area(
            zones
                .into_iter()
                .map(|z| make_test_zone(&z.room, z.min, z.max, z.lighting))
                .collect(),
        );
        let mut images = Assets::<Image>::default();
        let ramps = build_room_ramps(&area, &mut images);
        assert_eq!(ramp_room_number(&images, &ramps.outdoor.ramp), 0);
        let mut numbers = std::collections::HashSet::new();
        for (room, handle) in &ramps.by_room {
            let number = ramp_room_number(&images, &handle.ramp);
            assert!(number > 0 && numbers.insert(number), "{room} has {number}");
            assert_eq!(
                ramps.by_room_uniform[room].diffuse_tint.w,
                1.0 + number as f32
            );
        }

        let mut app = App::new();
        let lights = images.add(viewer::swtor_lights::GpuSwtorLocalLights::empty_image());
        app.insert_resource(viewer::swtor_lights::SwtorLocalLightsResource {
            lights,
            gobo_atlas: Handle::default(),
            falloff_ramp_atlas: Handle::default(),
            gobo_rects: Default::default(),
            falloff_rows: Default::default(),
            ramp_rows: Default::default(),
            falloff_ramp_height: 1,
        });
        app.init_resource::<SwtorLocalLightsUploadState>();
        app.add_systems(Update, sync_swtor_local_lights);
        // The authored lamps, brought next to each other so all are in reach.
        let lamps = swtor_world::lighting::lamps_from(&parsed);
        let restricted = lamps.iter().filter(|l| l.restrict_to_room).take(150);
        let free = lamps.iter().filter(|l| !l.restrict_to_room).take(50);
        let mut wanted = std::collections::HashMap::new();
        for lamp in restricted.chain(free) {
            let room = lamp.room.to_ascii_lowercase();
            let mut source = make_test_local_light_source(&room, 1.0);
            source.restrict_to_room = lamp.restrict_to_room;
            let number = match ramps.by_room.get(&room) {
                _ if !lamp.restrict_to_room => 0,
                Some(handle) => ramp_room_number(&images, &handle.ramp),
                None => viewer::swtor_lights::ROOM_WITHOUT_ZONE,
            };
            let entity = app.world_mut().spawn((GlobalTransform::IDENTITY, source));
            wanted.insert(entity.id(), number);
        }
        app.insert_resource(ramps);
        app.update();
        let state = app.world().resource::<SwtorLocalLightsUploadState>();
        assert_eq!(state.gpu_lights.len(), wanted.len());
        assert!(wanted.values().any(|n| *n > 0) && wanted.values().any(|n| *n == 0));
        for (entity, light) in state.gpu_entities.iter().zip(&state.gpu_lights) {
            assert_eq!(light.meta.x >> 3, wanted[entity]);
            assert_eq!(
                light.meta.x & 7,
                viewer::swtor_lights::SWTOR_LIGHT_TYPE_OMNI
            );
        }
        Ok(())
    }

    #[test]
    fn a_camera_in_empty_space_takes_the_room_of_its_stage() {
        let plain = || make_test_lighting(true, true, 135.0);
        let zones = [
            make_test_zone("Area", [-900.0; 3], [900.0; 3], plain()),
            make_test_zone(
                "Soundstage",
                [-222.1, -356.9, 41.3],
                [-135.5, -356.6, 41.8],
                plain(),
            ),
            make_test_zone("lounge", [-10.0; 3], [10.0; 3], plain()),
        ];
        let stage = |room: &str, position| swtor_story::cutscene::PlacedStage {
            fqn: "stg.test".into(),
            room: room.into(),
            position,
            rotation: fmt_swtor::math::Quat::IDENTITY,
        };
        let stages = [
            stage("lounge", [0.0, 0.0, 20.0]),
            stage("soundstage", [-222.1, -356.6, 41.4]),
        ];
        let at = |pos: [f32; 3]| stage_zone_at(&zones, &stages, Vec3::from_array(pos));
        // The first camera of the exterior shot on the Esseles.
        assert_eq!(at([-222.9, -325.6, 41.3]), Some(1));
        // A camera in a room keeps that room, and one far from every stage is
        // left to the other rules.
        assert_eq!(at([0.0, 0.0, 9.0]), None);
        assert_eq!(at([0.0, 500.0, 0.0]), None);
    }

    fn with_clouds(
        mut lighting: swtor_world::lighting::Lighting,
        u_speed: f32,
    ) -> swtor_world::lighting::Lighting {
        lighting.scrolling = swtor_world::lighting::ScrollingLight {
            enabled: true,
            u_speed,
            ..Default::default()
        };
        lighting
    }

    #[test]
    fn each_scheme_with_clouds_is_listed_once_under_its_lower_case_name() {
        let plain = || make_test_lighting(true, true, 135.0);
        let zone = |room, lighting| make_test_zone(room, [-1.0; 3], [1.0; 3], lighting);
        let mut area = make_test_area(vec![
            zone("Plaza", plain()),
            zone("PLAZA", with_clouds(plain(), 0.5)),
            zone("plaza", with_clouds(plain(), 2.0)),
            zone("Cave", plain()),
        ]);
        area.lighting.scrolling.enabled = false;
        let plaza = || CloudScheme {
            key: "plaza".to_string(),
            zone: Some(1),
        };
        assert_eq!(cloud_schemes(&area), [plaza()]);
        area.lighting = with_clouds(plain(), 1.0);
        let whole_area = CloudScheme {
            key: String::new(),
            zone: None,
        };
        assert_eq!(cloud_schemes(&area), [whole_area, plaza()]);
    }

    /// A program that only keeps the lighting of a plaza with these clouds and
    /// of a cave without any. Each of its frames takes a tenth of a second.
    /// The pictures of numbers of the two rooms come with it.
    fn plaza_and_cave(clouds: swtor_world::lighting::ScrollingLight) -> (App, [Handle<Image>; 2]) {
        let plain = || make_test_lighting(true, true, 135.0);
        let zone = |room, lighting| make_test_zone(room, [-1.0; 3], [1.0; 3], lighting);
        let mut plaza = plain();
        plaza.scrolling = clouds;
        let mut area = make_test_area(vec![zone("Plaza", plaza), zone("Cave", plain())]);
        area.lighting.scrolling.enabled = false;
        let mut images = Assets::<Image>::default();
        let ramps = build_room_ramps(&area, &mut images);
        let rooms = ["plaza", "cave"].map(|room| ramps.by_room[room].lighting.clone());
        let shared = viewer::uber::SwtorRampTexture {
            handle: images.add(viewer::uber::default_ramp_image()),
            lighting: images.add(viewer::uber::SwtorLightingUniform::default().to_image()),
            cloud_texture: images.add(viewer::uber::default_cloud_image()),
            cloud_mask_texture: images.add(viewer::uber::default_cloud_image()),
            local_lights: Handle::default(),
            gobo_atlas: Handle::default(),
            falloff_ramp_atlas: Handle::default(),
        };
        let mut app = App::new();
        app.add_plugins(MinimalPlugins)
            .insert_resource(bevy::time::TimeUpdateStrategy::ManualDuration(
                std::time::Duration::from_millis(100),
            ))
            .insert_resource(images)
            .insert_resource(area)
            .insert_resource(ramps)
            .insert_resource(shared)
            .insert_resource(RoomTransition {
                active_zone: Some(1),
                active_sky: None,
                lut_blend: 0.0,
                active_rim: 0.0,
            })
            .add_systems(Update, sync_swtor_ramp);
        (app, rooms)
    }

    /// Draws one frame and returns the numbers of each room.
    fn next_numbers(app: &mut App, rooms: &[Handle<Image>; 2]) -> [Vec<u8>; 2] {
        app.update();
        let images = app.world().resource::<Assets<Image>>();
        rooms
            .clone()
            .map(|room| images.get(&room).unwrap().data.clone().unwrap())
    }

    /// Where the shaders put a room's clouds in this frame, in tiles.
    fn clouds_in_the_shaders(app: &App, numbers: &[u8]) -> [f64; 4] {
        let clock = f64::from(app.world().resource::<Time>().elapsed_secs_wrapped());
        let number = |texel: usize, i: usize| {
            let at = texel * 16 + i * 4;
            f64::from(f32::from_le_bytes(numbers[at..at + 4].try_into().unwrap()))
        };
        std::array::from_fn(|i| number(14, i) + number(18, i) * clock)
    }

    /// How many tiles two places are apart. The shaders repeat the clouds
    /// every 16 tiles.
    fn tiles_apart(a: f64, b: f64) -> f64 {
        let apart = (a - b) / 16.0;
        ((apart - apart.round()) * 16.0).abs()
    }

    #[test]
    fn clouds_move_in_their_own_room_without_new_numbers() {
        let clouds = swtor_world::lighting::ScrollingLight {
            enabled: true,
            tile_rate: 20.0,
            u_speed: 0.5,
            v_speed: -0.25,
            mask_tile_rate: 40.0,
            mask_u_speed: 0.1,
            mask_v_speed: 0.2,
            ..Default::default()
        };
        let (mut app, rooms) = plaza_and_cave(clouds);
        // The first frames set everything up.
        next_numbers(&mut app, &rooms);
        let [plaza, cave] = next_numbers(&mut app, &rooms);
        let speeds = [0.5 / 20.0, -0.25 / 20.0, 0.1 / 40.0, 0.2 / 40.0];
        for _ in 0..3_000 {
            let [plaza_later, cave_later] = next_numbers(&mut app, &rooms);
            assert!(plaza == plaza_later, "the shaders move the clouds");
            assert!(cave == cave_later, "the cave has no clouds");
            let now = app.world().resource::<Time>().elapsed_secs_f64();
            let drawn = clouds_in_the_shaders(&app, &plaza);
            for (i, speed) in speeds.into_iter().enumerate() {
                let apart = tiles_apart(drawn[i], speed * now);
                assert!(apart < 2e-5, "offset {i} is {apart} tiles away at {now} s");
            }
        }

        // A setting that every room takes still reaches both.
        app.insert_resource(ShadowQualityTier(2));
        let [plaza_other, cave_other] = next_numbers(&mut app, &rooms);
        assert!(plaza_other != plaza, "the plaza takes the shadow quality");
        assert!(cave_other != cave, "the cave takes the shadow quality");
    }

    #[test]
    fn swinging_clouds_get_new_numbers_before_it_can_be_seen() {
        let clouds = swtor_world::lighting::ScrollingLight {
            enabled: true,
            tile_rate: 20.0,
            u_speed: 0.1,
            ping_pong_time: 3.0,
            ping_pong_speed: [0.2, -0.2],
            ..Default::default()
        };
        let (mut app, rooms) = plaza_and_cave(clouds.clone());
        // The clock of the shaders starts again after an hour. The clouds have
        // to stay in place then too, so the area comes ten seconds before it.
        let area = app.world_mut().remove_resource::<AreaLighting>().unwrap();
        app.world_mut()
            .resource_mut::<Time<Virtual>>()
            .set_max_delta(std::time::Duration::MAX);
        for seconds in [0.0, 3_590.0, 1.0 / 45.0] {
            app.update();
            app.insert_resource(bevy::time::TimeUpdateStrategy::ManualDuration(
                std::time::Duration::from_secs_f64(seconds),
            ));
        }
        app.insert_resource(area);
        let mut scroll = swtor_world::lighting::CloudScroll::default();
        let (mut before, mut written) = (Vec::new(), 0);
        for frame in 0..1_000 {
            let [plaza, _] = next_numbers(&mut app, &rooms);
            let time = app.world().resource::<Time>();
            scroll.advance(&clouds, time.elapsed_secs_f64(), time.delta_secs_f64());
            let drawn = clouds_in_the_shaders(&app, &plaza);
            let tiles = [20.0, 20.0, 5.0, 5.0];
            for (i, tile) in tiles.into_iter().enumerate() {
                let apart = tiles_apart(drawn[i], f64::from(scroll.offset[i]) / tile);
                assert!(
                    apart < viewer::uber::CLOUD_STEP + 2e-5,
                    "offset {i} is {apart} tiles away in frame {frame}"
                );
            }
            written += usize::from(plaza != before);
            before = plaza;
        }
        let time = app.world().resource::<Time>();
        assert!(time.elapsed_secs() > 3_600.0 && time.elapsed_secs_wrapped() < 60.0);
        assert!(written < 200, "{written} of 1000 frames had new numbers");
    }

    #[test]
    fn an_environment_region_changes_every_rooms_fog_and_lets_go_again() {
        let area = make_test_area(vec![
            make_test_zone(
                "plaza",
                [-50.0; 3],
                [50.0; 3],
                make_test_lighting(true, true, 135.0),
            ),
            make_test_zone(
                "cave",
                [60.0; 3],
                [90.0; 3],
                make_test_lighting(false, false, 175.0),
            ),
        ]);
        let mut images = Assets::<Image>::default();
        let ramps = build_room_ramps(&area, &mut images);
        let shared = viewer::uber::SwtorRampTexture {
            handle: images.add(viewer::uber::default_ramp_image()),
            lighting: images.add(viewer::uber::SwtorLightingUniform::default().to_image()),
            cloud_texture: images.add(viewer::uber::default_cloud_image()),
            cloud_mask_texture: images.add(viewer::uber::default_cloud_image()),
            local_lights: Handle::default(),
            gobo_atlas: Handle::default(),
            falloff_ramp_atlas: Handle::default(),
        };
        let handles = [
            (
                ramps.by_room["plaza"].ramp.clone(),
                ramps.by_room["plaza"].lighting.clone(),
            ),
            (
                ramps.by_room["cave"].ramp.clone(),
                ramps.by_room["cave"].lighting.clone(),
            ),
            (ramps.outdoor.ramp.clone(), ramps.outdoor.lighting.clone()),
            (shared.handle.clone(), shared.lighting.clone()),
        ];
        let bytes = |app: &App| -> Vec<(Vec<u8>, Vec<u8>)> {
            let images = app.world().resource::<Assets<Image>>();
            let data = |handle: &Handle<Image>| images.get(handle).unwrap().data.clone().unwrap();
            handles.iter().map(|(r, l)| (data(r), data(l))).collect()
        };
        let mut region = SceneAir::of(&area.lighting);
        region.near = [1.0, 0.0, 0.0];
        region.max = 1.0;
        region.min = 0.5;
        region.emissive_bloom = 3.0;

        let mut app = App::new();
        app.add_plugins(MinimalPlugins);
        app.insert_resource(images)
            .insert_resource(area)
            .insert_resource(ramps)
            .insert_resource(shared)
            .insert_resource(RoomTransition {
                active_zone: Some(1),
                active_sky: None,
                lut_blend: 0.0,
                active_rim: 0.0,
            })
            .init_resource::<RegionBlend>()
            .add_systems(Update, sync_swtor_ramp);
        app.update();
        app.update();
        let before = bytes(&app);

        app.insert_resource(RegionBlend {
            region: Some(0),
            step: 256,
            air: Some(region),
            sky_tint: [0.0; 4],
        });
        app.update();
        let near = (3 * viewer::uber::RAMP_WIDTH + 2) * 4;
        for (index, (ramp, lighting)) in bytes(&app).iter().enumerate() {
            assert_eq!(ramp[near..near + 3], [255, 0, 0], "ramp {index}");
            // The room number and the shading rows stay as they were.
            assert_eq!(ramp[near + 24..], before[index].0[near + 24..]);
            assert_eq!(ramp[..near], before[index].0[..near]);
            let number = |texel: usize| {
                let at = texel * 16;
                f32::from_le_bytes(lighting[at..at + 4].try_into().unwrap())
            };
            assert_eq!(number(4), 1.0, "fog colour of lighting {index}");
            assert_eq!(number(17), 3.0, "emissive bloom of lighting {index}");
        }

        app.insert_resource(RegionBlend::default());
        app.update();
        assert!(bytes(&app) == before, "the room schemes must come back");
    }

    #[test]
    fn cutscene_camera_pan_along_room_boundary_does_not_flicker_and_hard_cut_snaps() {
        Lighting::publish(Lighting::default());
        let indoor = make_test_lighting(false, false, 150.0);
        let area_lighting = AreaLighting {
            lighting: indoor.clone(),
            lamps: Vec::new(),
            fx_lights: Vec::new(),
            ramp: None,
            ramp_shadow: None,
            environment: None,
            color_cube: None,
            identity_lut: Handle::default(),
            cloud_texture: None,
            cloud_mask_texture: None,
            zones: vec![
                make_test_zone(
                    "room_a",
                    [-10.0, 0.0, -5.0],
                    [0.0, 4.0, 5.0],
                    indoor.clone(),
                ),
                make_test_zone("room_b", [0.0, 0.0, -5.0], [10.0, 4.0, 5.0], indoor),
            ],
            portals: Default::default(),
            portal_quads: Vec::new(),
            sky_anchors: Default::default(),
        };

        let mut app = App::new();
        app.add_plugins((MinimalPlugins, viewer::tune::TuningPlugin));
        app.insert_resource(ClearColor::default());
        app.insert_resource(LightFocus(Some((Vec3::new(-0.3, 1.5, 0.0), true))));
        app.insert_resource(area_lighting);
        app.insert_resource(RoomTransition {
            active_zone: None,
            active_sky: None,
            lut_blend: 0.0,
            active_rim: 0.0,
        });
        app.add_systems(Update, update_room_lighting);
        app.world_mut().spawn((MainCamera, AmbientLight::default()));

        app.update();
        assert_eq!(
            app.world().resource::<RoomTransition>().active_zone,
            Some(0)
        );

        // Smooth cutscene camera pan oscillating 0.3 m across the x=0 room boundary
        // stays sticky in room_a without flickering.
        for x in [0.1, -0.1, 0.25, -0.05, 0.3] {
            app.world_mut().resource_mut::<LightFocus>().0 = Some((Vec3::new(x, 1.5, 0.0), true));
            app.update();
            assert_eq!(
                app.world().resource::<RoomTransition>().active_zone,
                Some(0),
                "cutscene camera panning at x={x} should not flicker across boundary"
            );
        }

        // Hard camera cut (> 2.5 m jump into room_b) snaps immediately.
        app.world_mut().resource_mut::<LightFocus>().0 = Some((Vec3::new(5.0, 1.5, 0.0), true));
        app.update();
        assert_eq!(
            app.world().resource::<RoomTransition>().active_zone,
            Some(1),
            "hard cutscene camera cut must snap immediately to room_b"
        );
    }

    #[test]
    fn shadow_near_lamps_keeps_one_hop_spill_lamp_when_looking_away_and_blocks_wall_bleed() {
        Lighting::publish(Lighting::default());
        let indoor = make_test_lighting(false, false, 150.0);
        let portal_quads = vec![
            make_test_portal("r0", "r1", [0.0, 1.0, -10.0], 2.0, 2.0),
            // walled_room is in the portal graph (connected to r2), NOT to r0.
            make_test_portal("walled_room", "r2", [20.0, 1.0, 0.0], 2.0, 2.0),
        ];
        let area_lighting = AreaLighting {
            lighting: indoor.clone(),
            lamps: Vec::new(),
            fx_lights: Vec::new(),
            ramp: None,
            ramp_shadow: None,
            environment: None,
            color_cube: None,
            identity_lut: Handle::default(),
            cloud_texture: None,
            cloud_mask_texture: None,
            zones: vec![
                make_test_zone(
                    "r0",
                    [-10.0, -5.0, -10.0],
                    [10.0, 10.0, 10.0],
                    indoor.clone(),
                ),
                make_test_zone(
                    "r1",
                    [-10.0, -5.0, -20.0],
                    [10.0, 10.0, -10.0],
                    indoor.clone(),
                ),
                make_test_zone(
                    "walled_room",
                    [2.0, -5.0, -5.0],
                    [15.0, 10.0, 5.0],
                    indoor.clone(),
                ),
                make_test_zone(
                    "unportalized_alcove",
                    [-15.0, -5.0, -5.0],
                    [-5.0, 10.0, 5.0],
                    indoor,
                ),
            ],
            portals: Default::default(),
            portal_quads,
            sky_anchors: Default::default(),
        };

        let mut app = App::new();
        app.add_plugins((MinimalPlugins, viewer::tune::TuningPlugin));
        app.insert_resource(LightFocus(Some((Vec3::new(0.0, 1.0, -5.0), false))));
        app.insert_resource(area_lighting);
        app.insert_resource(RoomTransition {
            active_zone: Some(0),
            active_sky: None,
            lut_blend: 0.0,
            active_rim: 0.0,
        });
        app.add_systems(Update, shadow_near_lamps);

        // Camera in r0 looking AWAY (+Z) from the r0->r1 doorway at z=-10.
        let away_tf =
            Transform::from_xyz(0.0, 1.0, -5.0).looking_at(Vec3::new(0.0, 1.0, 10.0), Vec3::Y);
        app.world_mut()
            .spawn((MainCamera, away_tf, GlobalTransform::from(away_tf)));

        // Non-restricted 1-hop lamp in r1 whose 15 m range reaches through the portal at z=-10.
        let spill_lamp = app
            .world_mut()
            .spawn((
                RoomLamp {
                    room: "r1".to_string(),
                    restrict_to_room: false,
                    ..make_test_lamp("r1", false)
                },
                PointLight {
                    range: 15.0,
                    ..default()
                },
                Visibility::Hidden,
                GlobalTransform::from(Transform::from_xyz(0.0, 2.0, -12.0)),
            ))
            .id();

        // Room-restricted 1-hop lamp in r1: must stay off when looking away from doorway.
        let restricted_lamp = app
            .world_mut()
            .spawn((
                make_test_lamp("r1", false),
                PointLight {
                    range: 15.0,
                    ..default()
                },
                Visibility::Hidden,
                GlobalTransform::from(Transform::from_xyz(0.0, 2.0, -12.0)),
            ))
            .id();

        // Lamp behind solid wall in walled_room (only 3 m away, no portal to r0): must stay off.
        let walled_lamp = app
            .world_mut()
            .spawn((
                RoomLamp {
                    room: "walled_room".to_string(),
                    restrict_to_room: false,
                    ..make_test_lamp("walled_room", false)
                },
                PointLight {
                    range: 15.0,
                    ..default()
                },
                Visibility::Hidden,
                GlobalTransform::from(Transform::from_xyz(3.0, 2.0, -5.0)),
            ))
            .id();

        // Global _everywhere_ lamp: must stay lit in portalized areas.
        let global_lamp = app
            .world_mut()
            .spawn((
                RoomLamp {
                    room: "_everywhere_".to_string(),
                    restrict_to_room: false,
                    ..make_test_lamp("_everywhere_", false)
                },
                PointLight {
                    range: 12.0,
                    ..default()
                },
                Visibility::Hidden,
                GlobalTransform::from(Transform::from_xyz(0.0, 3.0, -4.0)),
            ))
            .id();

        // Unportalized cave alcove lamp (not in portal graph, !restrict_to_room): proximity fallback.
        let alcove_lamp = app
            .world_mut()
            .spawn((
                RoomLamp {
                    room: "unportalized_alcove".to_string(),
                    restrict_to_room: false,
                    ..make_test_lamp("unportalized_alcove", false)
                },
                PointLight {
                    range: 10.0,
                    ..default()
                },
                Visibility::Hidden,
                GlobalTransform::from(Transform::from_xyz(-4.0, 2.0, -5.0)),
            ))
            .id();

        app.update();

        assert!(
            app.world().get::<RoomLamp>(spill_lamp).unwrap().target_fade > 0.5,
            "1-hop non-restricted lamp reaching doorway must stay lit when looking away"
        );
        assert_eq!(
            app.world()
                .get::<RoomLamp>(restricted_lamp)
                .unwrap()
                .target_fade,
            0.0,
            "1-hop room-restricted lamp should cull when doorway is behind camera"
        );
        assert_eq!(
            app.world()
                .get::<RoomLamp>(walled_lamp)
                .unwrap()
                .target_fade,
            0.0,
            "lamp behind solid bulkhead must stay culled (no wall bleed)"
        );
        assert!(
            app.world()
                .get::<RoomLamp>(global_lamp)
                .unwrap()
                .target_fade
                > 0.5,
            "_everywhere_ lamp must remain active in portalized areas"
        );
        assert!(
            app.world()
                .get::<RoomLamp>(alcove_lamp)
                .unwrap()
                .target_fade
                > 0.5,
            "nearby lamp in an unportalized cave alcove must not go dark"
        );
    }

    #[test]
    fn a_cave_keeps_the_areas_sky_while_a_deep_one_disables_the_sun() {
        Lighting::publish(Lighting::default());
        let mut outdoor = make_test_lighting(true, true, 135.0);
        outdoor.skyscene_room = Some("sky_day".to_string());
        let indoor = make_test_lighting(false, false, 175.0);

        let mut portals = std::collections::HashMap::new();
        portals.insert(
            "outside".into(),
            ["cave_mouth".into()].into_iter().collect(),
        );
        portals.insert(
            "cave_mouth".into(),
            ["outside".into(), "cave_mid".into()].into_iter().collect(),
        );
        portals.insert(
            "cave_mid".into(),
            ["cave_mouth".into(), "cave_deep".into()]
                .into_iter()
                .collect(),
        );
        portals.insert(
            "cave_deep".into(),
            ["cave_mid".into()].into_iter().collect(),
        );

        let area_lighting = AreaLighting {
            lighting: outdoor.clone(),
            lamps: Vec::new(),
            fx_lights: Vec::new(),
            ramp: None,
            ramp_shadow: None,
            environment: None,
            color_cube: None,
            identity_lut: Handle::default(),
            cloud_texture: None,
            cloud_mask_texture: None,
            zones: vec![
                make_test_zone("outside", [-20.0, -5.0, -20.0], [20.0, 20.0, 20.0], outdoor),
                make_test_zone(
                    "cave_mouth",
                    [30.0, -5.0, -10.0],
                    [50.0, 10.0, 10.0],
                    indoor.clone(),
                ),
                make_test_zone(
                    "cave_mid",
                    [60.0, -5.0, -10.0],
                    [80.0, 10.0, 10.0],
                    indoor.clone(),
                ),
                make_test_zone(
                    "cave_deep",
                    [100.0, -5.0, -10.0],
                    [120.0, 10.0, 10.0],
                    indoor,
                ),
            ],
            portals,
            portal_quads: Vec::new(),
            sky_anchors: Default::default(),
        };

        let mut app = App::new();
        app.add_plugins((MinimalPlugins, viewer::tune::TuningPlugin));
        app.insert_resource(ClearColor::default());
        app.insert_resource(LightFocus(Some((Vec3::new(40.0, 0.0, 0.0), false))));
        app.insert_resource(area_lighting);
        app.insert_resource(RoomTransition {
            active_zone: None,
            active_sky: None,
            lut_blend: 0.0,
            active_rim: 0.0,
        });
        app.add_systems(Update, update_room_lighting);
        app.world_mut().spawn((MainCamera, AmbientLight::default()));
        let dir_light = app
            .world_mut()
            .spawn((
                RoomLightSlot(0),
                DirectionalLight {
                    shadow_maps_enabled: false,
                    ..default()
                },
                Transform::default(),
            ))
            .id();

        // Cave mouth (1 hop from outside): keeps outdoor skyscene and sun shadows.
        app.update();
        assert_eq!(
            app.world()
                .resource::<RoomTransition>()
                .active_sky
                .as_deref(),
            Some("sky_day")
        );
        assert!(
            app.world()
                .get::<DirectionalLight>(dir_light)
                .unwrap()
                .shadow_maps_enabled
        );

        // Deep cave (3 hops from outside): the room names no sky, so the
        // area's own stays, and the sun's cascades are off.
        app.world_mut().resource_mut::<LightFocus>().0 = Some((Vec3::new(110.0, 0.0, 0.0), false));
        app.update();
        assert_eq!(
            app.world()
                .resource::<RoomTransition>()
                .active_sky
                .as_deref(),
            Some("sky_day")
        );
        assert!(
            !app.world()
                .get::<DirectionalLight>(dir_light)
                .unwrap()
                .shadow_maps_enabled
        );
    }

    /// Six faces of 2 by 2 bright texels, each with a dark smaller level.
    fn faces_with_a_level() -> Vec<u8> {
        let face = [[200u8, 200, 200, 255]; 4]
            .into_iter()
            .chain([[10, 10, 10, 255]])
            .flatten();
        let face: Vec<u8> = face.collect();
        face.repeat(6)
    }

    #[test]
    fn a_rooms_cubemap_is_reflected_with_the_levels_its_file_stores() {
        let faces = faces_with_a_level();
        // The smaller levels do not count towards the light it holds.
        let plain = mean_radiance(2, &[200u8, 200, 200, 255].repeat(24));
        assert!((mean_radiance(2, &faces) - plain).abs() < 1e-6);
        let own = cube_image(2, faces.clone());
        assert_eq!(own.texture_descriptor.mip_level_count, 2);
        assert_eq!(own.data.as_ref(), Some(&faces));

        let mut images = Assets::<Image>::default();
        let filtered = images.add(Image::default());
        let mut light = bevy::light::EnvironmentMapLight {
            diffuse_map: filtered.clone(),
            specular_map: filtered.clone(),
            intensity: 3.0,
            ..default()
        };
        // Without levels of its own it keeps what Bevy filtered.
        let single = cube_image(2, vec![128u8; 6 * 2 * 2 * 4]);
        let single_handle = images.add(single.clone());
        reflect_own_levels(&mut light, &single_handle, &single);
        assert_eq!(light.specular_map, filtered);
        let handle = images.add(own.clone());
        reflect_own_levels(&mut light, &handle, &own);
        assert_eq!(light.specular_map, handle);
        assert_eq!((light.diffuse_map, light.intensity), (filtered, 3.0));
    }

    #[test]
    fn a_cubemap_lights_a_room_after_the_renderer_took_its_texels() {
        use bevy::light::{EnvironmentMapLight, GeneratedEnvironmentMapLight};
        use bevy::render::render_asset::RenderAsset;
        use bevy::render::render_resource::TextureViewDimension;
        use bevy::render::texture::GpuImage;

        let mut own = cube_image(2, faces_with_a_level());
        assert_eq!(
            own.asset_usage,
            bevy::asset::RenderAssetUsages::RENDER_WORLD
        );
        let taken = GpuImage::take_gpu_data(&mut own, None).unwrap();
        assert_eq!(taken.data, Some(faces_with_a_level()));
        assert!(own.data.is_none());

        let mut app = App::new();
        app.add_plugins(MinimalPlugins)
            .insert_resource(Assets::<Image>::default())
            .insert_resource(viewer::drawn::DrawnFrames::default())
            .add_systems(
                Update,
                (
                    bevy::pbr::generate::generate_environment_map_light,
                    settle_environment_map,
                )
                    .chain(),
            );
        let handle = app
            .world_mut()
            .resource_mut::<Assets<Image>>()
            .add(own.clone());
        let camera = app
            .world_mut()
            .spawn((
                MainCamera,
                GeneratedEnvironmentMapLight {
                    environment_map: handle.clone(),
                    ..default()
                },
            ))
            .id();
        app.update();
        let light = app.world().get::<EnvironmentMapLight>(camera).unwrap();
        let images = app.world().resource::<Assets<Image>>();
        let filtered = images.get(&light.specular_map).unwrap();
        assert_eq!(filtered.width(), 2);
        assert_ne!(light.specular_map, handle);

        // The filter ran for a few frames. The room's own levels come next.
        for _ in 0..=ENVIRONMENT_SETTLE_FRAMES {
            app.update();
            let drawn = app.world().resource::<viewer::drawn::DrawnFrames>();
            drawn.add_one();
        }
        app.update();
        let light = app.world().get::<EnvironmentMapLight>(camera).unwrap();
        assert_eq!(light.specular_map, handle);
        assert!(
            app.world()
                .get::<GeneratedEnvironmentMapLight>(camera)
                .is_none()
        );
        let cube = taken
            .texture_view_descriptor
            .and_then(|view| view.dimension);
        assert_eq!(cube, Some(TextureViewDimension::Cube));
    }
}
