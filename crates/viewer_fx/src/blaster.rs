//! Dedicated batched blaster bolt fast path.
//!
//! Instead of spawning individual capsule entities or generic particle emitters
//! per blaster shot, this system registers reusable visual configurations and
//! submits all active bolts sharing a configuration into a single dynamic mesh
//! batch rendered with the `blaster_bolt.wgsl` three-stop hue-ramp shader.

use std::collections::HashMap;
use std::hash::{Hash, Hasher};

use bevy::light::NotShadowCaster;
use bevy::mesh::MeshVertexBufferLayoutRef;
use bevy::pbr::{
    ExtendedMaterial, MaterialExtension, MaterialExtensionKey, MaterialExtensionPipeline,
    MeshPipelineKey,
};
use bevy::prelude::*;
use bevy::render::render_resource::{
    AsBindGroup, BlendComponent, BlendFactor, BlendOperation, BlendState, RenderPipelineDescriptor,
    ShaderType, SpecializedMeshPipelineError,
};
use bevy::shader::{ShaderDefVal, ShaderRef};
use play::{AbilityId, EntityId};
use viewer::bindless::Bindless;
use viewer::state::FreeShot;

use crate::projectile_oracle::{
    FlightEnd, FlightPath, ProjectileOracle, ProjectileTransactionId, Seen,
};
use crate::skin_hit::{AimPoint, Sight};

/// The projectile name of every bolt this batch flies.
pub const BATCHED_BOLT: &str = "blaster_bolt";

/// Default visual configuration ID for standard red blaster bolts.
pub use viewer_bodies::fx::DEFAULT_BLASTER_CONFIG_ID;
/// Visual configuration ID for blue/ion/Republic blaster bolts.
pub const BLUE_BLASTER_CONFIG_ID: u64 = 2;
/// Visual configuration ID for green/toxic blaster bolts.
pub const GREEN_BLASTER_CONFIG_ID: u64 = 3;
/// Visual configuration ID for yellow/gold blaster bolts.
pub const YELLOW_BLASTER_CONFIG_ID: u64 = 4;

/// Extended material combining Bevy's unlit additive pipeline with the
/// three-stop GPU hue-ramp blaster bolt shader.
pub type BlasterBoltMaterial = ExtendedMaterial<StandardMaterial, Bindless<BlasterBoltExt>>;

#[derive(ShaderType, Reflect, Debug, Clone, Copy)]
pub struct BlasterBoltUniform {
    pub hue0: Vec4,
    pub hue1: Vec4,
    pub hue2: Vec4,
    pub bloom_gain: f32,
    pub alpha_cutoff: f32,
    pub use_procedural: u32,
    pub _pad: u32,
}

#[derive(Asset, AsBindGroup, Reflect, Debug, Clone)]
#[data(100, BlasterBoltUniform, binding_array(102))]
#[bindless(index_table(range(100..101), binding(101)))]
pub struct BlasterBoltExt {
    pub hue0: Vec4,
    pub hue1: Vec4,
    pub hue2: Vec4,
    pub bloom_gain: f32,
    pub alpha_cutoff: f32,
    pub use_procedural: u32,
}

impl From<&BlasterBoltExt> for BlasterBoltUniform {
    fn from(ext: &BlasterBoltExt) -> Self {
        Self {
            hue0: ext.hue0,
            hue1: ext.hue1,
            hue2: ext.hue2,
            bloom_gain: ext.bloom_gain,
            alpha_cutoff: ext.alpha_cutoff,
            use_procedural: ext.use_procedural,
            _pad: 0,
        }
    }
}

impl MaterialExtension for BlasterBoltExt {
    fn fragment_shader() -> ShaderRef {
        "embedded://viewer_fx/blaster_bolt.wgsl".into()
    }

    fn enable_prepass() -> bool {
        false
    }

    fn enable_shadows() -> bool {
        false
    }

    /// Replaces Bevy's additive blend state and strips premultiply defs so
    /// `(One, One)` additive bolts do not square `base.a`.
    fn specialize(
        _pipeline: &MaterialExtensionPipeline,
        descriptor: &mut RenderPipelineDescriptor,
        _layout: &MeshVertexBufferLayoutRef,
        key: MaterialExtensionKey<Self>,
    ) -> Result<(), SpecializedMeshPipelineError> {
        if !key
            .mesh_key
            .contains(MeshPipelineKey::BLEND_PREMULTIPLIED_ALPHA)
        {
            viewer::upgrades::effect_alpha_channel_blend(descriptor);
            return Ok(());
        }
        let add = BlendComponent {
            src_factor: BlendFactor::One,
            dst_factor: BlendFactor::One,
            operation: BlendOperation::Add,
        };
        descriptor
            .vertex
            .shader_defs
            .retain(|def| !is_premultiply_def(def));
        if let Some(fragment) = descriptor.fragment.as_mut() {
            fragment.shader_defs.retain(|def| !is_premultiply_def(def));
            if let Some(Some(target)) = fragment.targets.first_mut() {
                target.blend = Some(BlendState {
                    color: add,
                    alpha: add,
                });
            }
        }
        // The shader puts the bloom in the colour itself.
        viewer::upgrades::effect_alpha_channel_blend(descriptor);
        Ok(())
    }
}

fn is_premultiply_def(def: &ShaderDefVal) -> bool {
    matches!(
        def,
        ShaderDefVal::Bool(name, true)
            if name == "PREMULTIPLY_ALPHA" || name == "BLEND_PREMULTIPLIED_ALPHA"
    )
}

/// Selects a built-in blaster visual configuration ID from an ability or
/// projectile name (blue/ion, green/acid, yellow/gold, or default red).
pub fn config_id_from_name(name: &str) -> u64 {
    let lower = name.to_ascii_lowercase();
    if lower.contains("ion")
        || lower.contains("cryo")
        || lower.contains("blue")
        || lower.contains("pulse")
        || lower.contains("republic")
    {
        BLUE_BLASTER_CONFIG_ID
    } else if lower.contains("acid")
        || lower.contains("poison")
        || lower.contains("corrosive")
        || lower.contains("green")
    {
        GREEN_BLASTER_CONFIG_ID
    } else if lower.contains("yellow") || lower.contains("gold") || lower.contains("solar") {
        YELLOW_BLASTER_CONFIG_ID
    } else {
        DEFAULT_BLASTER_CONFIG_ID
    }
}

/// A check for development. OpenHero's plain bolt shows neon pink, whatever the
/// colour of the weapon, because it flies only when an attack starts none of
/// SWTOR's own bolts. `None` gives it the colour of the weapon again.
/// `STAND_IN_COLOR` in `swtor_combat_data` is the same check for a projectile
/// whose effect could not be read.
const PLAIN_BOLT_CHECK: Option<Vec3> = Some(Vec3::new(1.0, 0.0, 0.55));

/// Reusable visual configuration for a class of blaster bolts.
#[derive(Debug, Clone)]
pub struct BlasterVisualConfig {
    /// Outer halo hue stop (`.w` = luminance position, typically `0.0`).
    pub hue0: Vec4,
    /// Mid-body hue stop (`.w` = luminance position, typically `0.5`).
    pub hue1: Vec4,
    /// Hot plasma core hue stop (`.w` = luminance position, typically `1.0`).
    pub hue2: Vec4,
    /// Emissive bloom multiplier.
    pub bloom_gain: f32,
    /// Visual length of one bolt in metres.
    pub length_m: f32,
    /// Visual half-width of one bolt in metres.
    pub width_m: f32,
    /// Default bolt travel speed in metres per second.
    pub speed_m: f32,
    /// Optional diffuse bolt texture (uses procedural plasma profile when `None`).
    pub texture: Option<Handle<Image>>,
}

impl BlasterVisualConfig {
    /// The three hue stops the bolt is drawn with.
    fn drawn_hues(&self) -> [Vec4; 3] {
        let own = [self.hue0, self.hue1, self.hue2];
        // The core has the same colour, so that no part of the bolt is white.
        PLAIN_BOLT_CHECK.map_or(own, |pink| own.map(|hue| pink.extend(hue.w)))
    }

    /// Standard red/orange blaster bolt preset.
    pub fn red_default() -> Self {
        Self {
            hue0: Vec4::new(0.85, 0.08, 0.04, 0.0),
            hue1: Vec4::new(1.00, 0.32, 0.12, 0.55),
            hue2: Vec4::new(1.00, 0.96, 0.90, 0.95),
            bloom_gain: 4.5,
            length_m: 1.85,
            width_m: 0.18,
            speed_m: 40.0,
            texture: None,
        }
    }

    /// Blue/cyan Republic or ion blaster bolt preset.
    pub fn blue_ion() -> Self {
        Self {
            hue0: Vec4::new(0.05, 0.30, 0.95, 0.0),
            hue1: Vec4::new(0.25, 0.72, 1.00, 0.55),
            hue2: Vec4::new(0.92, 0.98, 1.00, 0.95),
            bloom_gain: 4.5,
            length_m: 1.85,
            width_m: 0.18,
            speed_m: 40.0,
            texture: None,
        }
    }

    /// Green blaster bolt preset.
    pub fn green() -> Self {
        Self {
            hue0: Vec4::new(0.06, 0.75, 0.15, 0.0),
            hue1: Vec4::new(0.35, 1.00, 0.28, 0.55),
            hue2: Vec4::new(0.92, 1.00, 0.92, 0.95),
            bloom_gain: 4.2,
            length_m: 1.85,
            width_m: 0.18,
            speed_m: 40.0,
            texture: None,
        }
    }

    /// Yellow/gold blaster bolt preset.
    pub fn yellow() -> Self {
        Self {
            hue0: Vec4::new(0.95, 0.55, 0.05, 0.0),
            hue1: Vec4::new(1.00, 0.85, 0.22, 0.55),
            hue2: Vec4::new(1.00, 0.98, 0.88, 0.95),
            bloom_gain: 4.5,
            length_m: 1.85,
            width_m: 0.18,
            speed_m: 40.0,
            texture: None,
        }
    }

    /// Builds a blaster bolt configuration from an `fxhuecolors.tbl` entry or
    /// weapon crystal name (`saber_colour_from_name` / color bucket).
    pub fn from_crystal_or_hue(
        name: &str,
        hue_table: Option<&swtor_combat_data::fx_hue::FxHueTable>,
        speed_m: Option<f32>,
    ) -> Self {
        let mut cfg = if let Some(curve) = hue_table.and_then(|t| t.get(name)) {
            let stops = swtor_combat_data::fx_hue::gradient_to_particle_hues(curve);
            Self {
                hue0: Vec4::from_array(stops[0]),
                hue1: Vec4::from_array(stops[1]),
                hue2: Vec4::from_array(stops[2]),
                bloom_gain: 4.5,
                length_m: 1.85,
                width_m: 0.18,
                speed_m: 40.0,
                texture: None,
            }
        } else if let Some([r, g, b]) = swtor_world::appearance::saber_colour_from_name(name) {
            Self {
                hue0: Vec4::new(r * 0.78, g * 0.78, b * 0.78, 0.0),
                hue1: Vec4::new(
                    (r * 0.85 + 0.15).min(1.0),
                    (g * 0.85 + 0.15).min(1.0),
                    (b * 0.85 + 0.15).min(1.0),
                    0.55,
                ),
                hue2: Vec4::new(
                    1.0 - (1.0 - r) * 0.12,
                    1.0 - (1.0 - g) * 0.12,
                    1.0 - (1.0 - b) * 0.12,
                    0.95,
                ),
                bloom_gain: 4.5,
                length_m: 1.85,
                width_m: 0.18,
                speed_m: 40.0,
                texture: None,
            }
        } else {
            let lower = name.trim().to_ascii_lowercase();
            if lower.contains("blue") || lower.contains("ion") || lower.contains("cyan") {
                Self::blue_ion()
            } else if lower.contains("green")
                || lower.contains("viridian")
                || lower.contains("mint")
            {
                Self::green()
            } else if lower.contains("yellow")
                || lower.contains("gold")
                || lower.contains("orange")
                || lower.contains("amber")
            {
                Self::yellow()
            } else if lower.contains("purple")
                || lower.contains("violet")
                || lower.contains("magenta")
                || lower.contains("pink")
            {
                Self {
                    hue0: Vec4::new(0.55, 0.12, 0.90, 0.0),
                    hue1: Vec4::new(0.80, 0.35, 1.00, 0.55),
                    hue2: Vec4::new(0.98, 0.90, 1.00, 0.95),
                    ..Self::red_default()
                }
            } else if lower.contains("white") || lower.contains("silver") {
                Self {
                    hue0: Vec4::new(0.75, 0.82, 0.92, 0.0),
                    hue1: Vec4::new(0.92, 0.95, 1.00, 0.55),
                    hue2: Vec4::new(1.00, 1.00, 1.00, 0.95),
                    ..Self::red_default()
                }
            } else {
                Self::red_default()
            }
        };
        if let Some(spd) = speed_m.filter(|s| s.is_finite() && *s > 0.0) {
            cfg.speed_m = spd;
        }
        cfg
    }
}

/// One blaster bolt waiting to leave a weapon muzzle or actively flying.
#[derive(Debug, Clone)]
pub struct ActiveBlasterBolt {
    /// Its own number among the bolts of this program run.
    id: u64,
    pub config_id: u64,
    pub muzzle: Option<Entity>,
    pub from: Vec3,
    pub to: Vec3,
    pub wait_secs: f32,
    pub launched: bool,
    pub travelled: f32,
    pub speed_m: f32,
    pub tx_id: Option<ProjectileTransactionId>,
    pub oracle_meta: Option<(EntityId, Option<EntityId>, AbilityId, f32)>,
    /// Set for a shot without a target (see [`BlasterBatchSystem::mark_free`]).
    pub free: Option<FreeShot>,
    /// The name of its hue (see [`BlasterBatchSystem::mark_hue`]).
    pub hue: Option<String>,
    /// Whether it goes where the crosshair points when it leaves the gun (see
    /// [`BlasterBatchSystem::follow_crosshair`]).
    pub crosshair: bool,
    /// The place on a body that it follows.
    pub aim: Option<AimPoint>,
    /// It flies without being drawn (see [`BlasterBatchSystem::hide`]).
    pub unseen: bool,
}

impl ActiveBlasterBolt {
    /// Whether it has left the gun and is drawn.
    fn is_drawn(&self) -> bool {
        self.launched && !self.unseen
    }

    /// Where it is drawn now.
    fn streak(&self) -> Streak {
        let total = self.from.distance(self.to).max(0.001);
        let way = (self.to - self.from) / total;
        Streak {
            at: self.from + way * self.travelled,
            way,
            behind: self.travelled,
            before: (total - self.travelled).max(0.05),
        }
    }

    /// Where [`BlasterBatchSystem::step`] draws it next, when that step comes
    /// `dt` seconds after the last one. `None` when the step will take it away.
    /// The oracle must have flown the bolt already in this frame.
    fn ahead(&self, oracle: &ProjectileOracle, dt: f32) -> Option<Vec3> {
        let (to, travelled) = match self.tx_id {
            Some(tx) => {
                let (at, to) = oracle.flight(tx)?;
                let travelled = self.from.distance(at) + self.speed_m * dt;
                (to, travelled.min(self.from.distance(to)))
            }
            None => (self.to, self.travelled + self.speed_m * dt),
        };
        let lands = self.tx_id.is_none() && travelled >= self.from.distance(to);
        (!lands).then(|| self.from + (to - self.from).normalize_or_zero() * travelled)
    }

    /// Sends the bolt, which has just left the gun, to the place under the
    /// crosshair.
    fn send(
        &mut self,
        sight: Option<Sight>,
        places: &Query<&GlobalTransform>,
        oracle: &mut ProjectileOracle,
    ) {
        let (Some(sight), Some(tx), Some((_, target, ..))) = (sight, self.tx_id, self.oracle_meta)
        else {
            return;
        };
        let (aim, to, path) = sight.course(self.from, self.speed_m, sight.on == target, places);
        let reaches = if target.is_none() {
            Some(f32::INFINITY)
        } else {
            (sight.on != target).then(|| self.from.distance(self.to))
        };
        let seen = Seen {
            on: sight.on,
            spot: sight.spot,
            reaches,
            scattered: false,
        };
        self.aim = aim;
        self.to = to;
        oracle.steer(tx, to, path, seen);
        if self.free.is_some() {
            let shot = FreeShot {
                point: to,
                surface: path
                    == FlightPath::Fixed {
                        end: FlightEnd::Wall,
                    },
            };
            self.free = Some(shot);
            oracle.mark_free(tx, shot);
        }
    }
}

/// Where a bolt is drawn.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Streak {
    at: Vec3,
    /// The way it flies, one metre long.
    way: Vec3,
    /// How far it reaches at most behind and before its middle, in metres.
    behind: f32,
    before: f32,
}

struct BlasterBatch {
    entity: Entity,
    mesh: Handle<Mesh>,
    material: Handle<BlasterBoltMaterial>,
    config: BlasterVisualConfig,
    was_visible: bool,
}

/// Formats the canonical blaster material name (`BlasterMaterial_%d_%.1f`,
/// fallback `BlasterMaterial_errorMaterial`).
pub fn blaster_material_name(config_id: u64, speed_he: f32) -> String {
    if config_id == 0 {
        "BlasterMaterial_errorMaterial".to_string()
    } else {
        format!("BlasterMaterial_{config_id}_{speed_he:.1}")
    }
}

/// Debug toggles matching SWTOR's `BlastersDrawErrorMaterial`,
/// `BlastersDrawMuzzleLocators`, and `BlastersPause`.
#[derive(Debug, Clone, Copy, Default)]
pub struct BlasterDebugFlags {
    pub draw_error_material: bool,
    pub draw_muzzle_locators: bool,
    pub pause: bool,
}

/// Pooled batched blaster bolt renderer and flight manager.
#[derive(Resource, Default)]
pub struct BlasterBatchSystem {
    configs: HashMap<u64, BlasterVisualConfig>,
    batches: HashMap<u64, BlasterBatch>,
    bolts: Vec<ActiveBlasterBolt>,
    /// How many bolts have been fired. It numbers them.
    fired: u64,
    pub debug: BlasterDebugFlags,
    /// Where the camera is. Every bolt faces it.
    pub eye: Option<Vec3>,
    /// Where the camera is, while the Rounded Blaster Bolts option is on. It
    /// gives the bolts a round shape and turns SWTOR's own strips to the camera.
    pub round_from: Option<Vec3>,
    /// The place under the player's crosshair in this frame.
    pub sight: Option<Sight>,
}

/// Follows the Rounded Blaster Bolts option and the camera. Runs before the
/// bolts are drawn.
pub fn watch_round_bolts(
    game: Option<Res<viewer::Game>>,
    cameras: Query<(&GlobalTransform, Has<viewer::MainCamera>), With<Camera3d>>,
    mut blasters: ResMut<BlasterBatchSystem>,
) {
    let Some(game) = game else {
        return;
    };
    let eye = cameras
        .iter()
        .find(|(_, main)| *main)
        .or_else(|| cameras.iter().next())
        .map(|(at, _)| at.translation());
    blasters.eye = eye;
    blasters.round_from = eye.filter(|_| game.menu.gameplay.round_bolts);
}

/// Turns a flat bolt around its own length until it faces a camera at `eye`.
/// `long` goes from its middle `at` to its front end and `wide` is half its
/// width. Answers the new `long` and the way to its side.
///
/// Seen from its front, a flat bolt is a thin line. It is then drawn as high
/// as it is wide, so it never gets thinner than that.
pub(crate) fn face(at: Vec3, long: Vec3, wide: f32, eye: Vec3) -> (Vec3, Vec3) {
    let to_eye = (eye - at).normalize_or(Vec3::Y);
    let side = long
        .cross(to_eye)
        .try_normalize()
        .filter(|_| long.cross(to_eye).length() > long.length() * 1e-3)
        .unwrap_or_else(|| to_eye.any_orthonormal_vector());
    let seen = long.reject_from_normalized(to_eye).length();
    let up = to_eye.cross(side);
    (long + up * (wide - seen).max(0.0), side * wide)
}

impl BlasterBatchSystem {
    /// Resolves and caches a configuration ID from an optional crystal/hue name,
    /// projectile name, and optional speed override (`PlayProjectile`).
    pub fn config_for_crystal(
        &mut self,
        crystal_or_hue: Option<&str>,
        projectile_name: Option<&str>,
        speed_m: Option<f32>,
        hue_table: Option<&swtor_combat_data::fx_hue::FxHueTable>,
    ) -> u64 {
        self.ensure_default_configs();
        let speed_bits = speed_m
            .filter(|s| s.is_finite() && *s > 0.0)
            .map(f32::to_bits);
        if let Some(name) = crystal_or_hue.map(str::trim).filter(|s| !s.is_empty()) {
            let mut h = std::collections::hash_map::DefaultHasher::new();
            name.to_ascii_lowercase().hash(&mut h);
            speed_bits.hash(&mut h);
            let cfg_id = h.finish() | 0x8000_0000_0000_0000;
            self.configs.entry(cfg_id).or_insert_with(|| {
                BlasterVisualConfig::from_crystal_or_hue(name, hue_table, speed_m)
            });
            return cfg_id;
        }
        if let Some(pname) = projectile_name.map(str::trim).filter(|s| !s.is_empty()) {
            let base_id = config_id_from_name(pname);
            if speed_bits.is_none() {
                return base_id;
            }
            let mut h = std::collections::hash_map::DefaultHasher::new();
            base_id.hash(&mut h);
            speed_bits.hash(&mut h);
            let cfg_id = h.finish() | 0x8000_0000_0000_0000;
            let mut cfg = self
                .configs
                .get(&base_id)
                .cloned()
                .unwrap_or_else(BlasterVisualConfig::red_default);
            if let Some(spd) = speed_m.filter(|s| s.is_finite() && *s > 0.0) {
                cfg.speed_m = spd;
            }
            self.configs.entry(cfg_id).or_insert(cfg);
            return cfg_id;
        }
        DEFAULT_BLASTER_CONFIG_ID
    }

    /// Registers or updates a reusable blaster visual configuration.
    pub fn update_visual_config(
        &mut self,
        config_id: u64,
        config: BlasterVisualConfig,
        materials: Option<&mut Assets<BlasterBoltMaterial>>,
    ) {
        if let Some(batch) = self.batches.get_mut(&config_id) {
            batch.config = config.clone();
            if let Some(mats) = materials
                && let Some(mut mat) = mats.get_mut(&batch.material)
            {
                mat.base.base_color_texture = config.texture.clone();
                let [hue0, hue1, hue2] = config.drawn_hues();
                mat.extension.hue0 = hue0;
                mat.extension.hue1 = hue1;
                mat.extension.hue2 = hue2;
                let (base_w, bloom_w) = crate::fx::pack_bloom_material_params(3, true);
                mat.extension.bloom_gain = config.bloom_gain * (base_w + bloom_w * 0.5);
                mat.extension.use_procedural = u32::from(config.texture.is_none());
            }
        }
        self.configs.insert(config_id, config);
    }

    /// Removes a visual configuration and despawns its pooled batch entity.
    pub fn delete_visual_config(&mut self, config_id: u64, commands: &mut Commands) {
        self.configs.remove(&config_id);
        if let Some(batch) = self.batches.remove(&config_id) {
            commands.entity(batch.entity).try_despawn();
        }
    }

    /// Queues a blaster bolt into the dedicated batched fast path.
    #[allow(clippy::too_many_arguments)]
    pub fn fire_bolt(
        &mut self,
        config_id: u64,
        muzzle: Option<Entity>,
        fallback_from: Vec3,
        to: Vec3,
        wait_secs: f32,
        speed_override: Option<f32>,
        oracle_meta: Option<(EntityId, Option<EntityId>, AbilityId, f32)>,
        oracle: Option<&mut ProjectileOracle>,
    ) {
        self.ensure_default_configs();
        let speed_m = speed_override
            .filter(|s| s.is_finite() && *s > 0.0)
            .unwrap_or_else(|| self.configs.get(&config_id).map_or(40.0, |c| c.speed_m));
        let tx_id = if wait_secs <= 0.0 {
            register_bolt_oracle(oracle, oracle_meta, fallback_from, to, speed_m)
        } else {
            None
        };
        self.fired += 1;
        self.bolts.push(ActiveBlasterBolt {
            id: self.fired,
            config_id,
            muzzle,
            from: fallback_from,
            to,
            wait_secs: wait_secs.max(0.0),
            launched: wait_secs <= 0.0,
            travelled: 0.0,
            speed_m,
            tx_id,
            oracle_meta,
            free: None,
            hue: None,
            crosshair: false,
            aim: None,
            unseen: false,
        });
    }

    /// Lets the bolt that [`Self::fire_bolt`] queued last go where the crosshair
    /// points. A bolt that still waits reads [`Self::sight`] when it leaves.
    pub fn follow_crosshair(
        &mut self,
        places: &Query<&GlobalTransform>,
        oracle: &mut ProjectileOracle,
    ) {
        let sight = self.sight;
        let Some(bolt) = self.bolts.last_mut() else {
            return;
        };
        bolt.crosshair = true;
        if bolt.launched {
            bolt.send(sight, places, oracle);
        }
    }

    /// Whether a bolt that follows the crosshair leaves within `dt` seconds.
    pub(crate) fn leaves_along_crosshair(&self, dt: f32) -> bool {
        self.bolts
            .iter()
            .any(|b| b.crosshair && !b.launched && b.wait_secs <= dt)
    }

    /// Stops the bolt that [`Self::fire_bolt`] queued last from being drawn. It
    /// still flies and lands.
    pub fn hide(&mut self) {
        if let Some(bolt) = self.bolts.last_mut() {
            bolt.unseen = true;
        }
    }

    /// Every bolt to draw now, with its visual configuration.
    fn streaks(&self) -> impl Iterator<Item = (u64, Streak)> + '_ {
        self.bolts
            .iter()
            .filter(|b| b.is_drawn())
            .map(|bolt| (bolt.config_id, bolt.streak()))
    }

    /// Every bolt that is drawn now and in the next frame: its number, the place
    /// of its middle in the next frame and the colour of its body. The next frame
    /// is taken to last `dt` seconds. Each bolt keeps its number for as long as it
    /// flies.
    pub(crate) fn bolts_ahead(
        &self,
        oracle: &ProjectileOracle,
        dt: f32,
    ) -> impl Iterator<Item = (u64, Vec3, Vec3)> {
        self.bolts
            .iter()
            .filter(|b| b.is_drawn())
            .filter_map(move |bolt| {
                // A paused bolt stays where it is.
                let at = if self.debug.pause {
                    bolt.streak().at
                } else {
                    bolt.ahead(oracle, dt)?
                };
                let [_, body, _] = self.configs.get(&bolt.config_id).map_or_else(
                    || BlasterVisualConfig::red_default().drawn_hues(),
                    BlasterVisualConfig::drawn_hues,
                );
                Some((bolt.id, at, body.truncate()))
            })
    }

    /// Marks the bolt that [`Self::fire_bolt`] queued last as a shot without a
    /// target. Its arrival is then no hit on a body.
    pub fn mark_free(&mut self, shot: FreeShot, oracle: &mut ProjectileOracle) {
        let Some(bolt) = self.bolts.last_mut() else {
            return;
        };
        bolt.free = Some(shot);
        if let Some(tx) = bolt.tx_id {
            oracle.mark_free(tx, shot);
        }
    }

    /// Names the hue of the bolt that [`Self::fire_bolt`] queued last, for the
    /// marks it leaves where it lands.
    pub fn mark_hue(&mut self, hue: Option<String>, oracle: &mut ProjectileOracle) {
        let Some(bolt) = self.bolts.last_mut() else {
            return;
        };
        if let Some(tx) = bolt.tx_id {
            oracle.mark_hue(tx, hue.clone());
        }
        bolt.hue = hue;
    }

    /// Returns whether any queued or in-flight bolt belongs to `(caster, target, ability)`.
    pub fn has_active_for(&self, caster: EntityId, target: EntityId, ability: AbilityId) -> bool {
        self.bolts.iter().any(|b| {
            // The oracle knows whether a shot along the crosshair, once it has
            // left, still brings something to the target.
            let brings = !b.crosshair || b.tx_id.is_none();
            b.free.is_none()
                && brings
                && b.oracle_meta.is_some_and(|(c, t, a, _)| {
                    c == caster && a == ability && (t.is_none() || t == Some(target))
                })
        })
    }

    /// Returns the number of active and queued bolts.
    pub fn active_count(&self) -> usize {
        self.bolts.len()
    }

    fn ensure_default_configs(&mut self) {
        self.configs
            .entry(DEFAULT_BLASTER_CONFIG_ID)
            .or_insert_with(BlasterVisualConfig::red_default);
        self.configs
            .entry(BLUE_BLASTER_CONFIG_ID)
            .or_insert_with(BlasterVisualConfig::blue_ion);
        self.configs
            .entry(GREEN_BLASTER_CONFIG_ID)
            .or_insert_with(BlasterVisualConfig::green);
        self.configs
            .entry(YELLOW_BLASTER_CONFIG_ID)
            .or_insert_with(BlasterVisualConfig::yellow);
    }

    /// Steps every active blaster bolt and rebuilds the pooled batch
    /// meshes in one pass per visual configuration.
    pub fn step(
        &mut self,
        dt: f32,
        places: &Query<&GlobalTransform>,
        mut oracle: Option<&mut ProjectileOracle>,
        commands: &mut Commands,
        meshes: &mut Assets<Mesh>,
        materials: &mut Assets<BlasterBoltMaterial>,
    ) {
        self.ensure_default_configs();
        // A change of area takes every drawn entity away, these too. A batch
        // whose entity is gone is made again for its next bolt.
        self.batches
            .retain(|_, batch| places.contains(batch.entity));
        if self.debug.pause {
            return;
        }

        // Advance bolts and drop any that have reached their target.
        let sight = self.sight;
        self.bolts.retain_mut(|bolt| {
            if !bolt.launched {
                bolt.wait_secs -= dt;
                if bolt.wait_secs > 0.0 {
                    return true;
                }
                bolt.launched = true;
                if let Some(m) = bolt.muzzle
                    && let Ok(xf) = places.get(m)
                {
                    bolt.from = xf.translation();
                }
                if bolt.tx_id.is_none() {
                    bolt.tx_id = register_bolt_oracle(
                        oracle.as_deref_mut(),
                        bolt.oracle_meta,
                        bolt.from,
                        bolt.to,
                        bolt.speed_m,
                    );
                    if let (Some(tx), Some(orc)) = (bolt.tx_id, oracle.as_deref_mut()) {
                        orc.mark_hue(tx, bolt.hue.clone());
                        if let Some(shot) = bolt.free {
                            orc.mark_free(tx, shot);
                        }
                        if bolt.crosshair {
                            bolt.send(sight, places, orc);
                        }
                    }
                }
            }
            // The oracle flies the bolt. It knows where the target is now and
            // whether a wall has stopped the bolt. It moves the bolt later in
            // this frame, so the bolt is drawn where that takes it.
            if let (Some(tx), Some(orc)) = (bolt.tx_id, oracle.as_deref_mut()) {
                if let Some(to) = bolt.aim.and_then(|aim| aim.place(places)) {
                    orc.set_destination(tx, to);
                }
                let Some((at, to)) = orc.flight(tx) else {
                    return false;
                };
                bolt.to = to;
                bolt.travelled =
                    (bolt.from.distance(at) + bolt.speed_m * dt).min(bolt.from.distance(to));
                return true;
            }
            bolt.travelled += bolt.speed_m * dt;
            let total = bolt.from.distance(bolt.to);
            bolt.travelled < total
        });

        // Group the bolts to draw by visual config ID.
        let mut by_cfg: HashMap<u64, Vec<Streak>> = HashMap::new();
        for (config_id, streak) in self.streaks() {
            by_cfg.entry(config_id).or_default().push(streak);
        }

        // Ensure a pooled batch entity exists for every active config.
        for &cfg_id in by_cfg.keys() {
            if !self.batches.contains_key(&cfg_id) {
                let cfg = self
                    .configs
                    .get(&cfg_id)
                    .cloned()
                    .unwrap_or_else(BlasterVisualConfig::red_default);
                let mut mesh = Mesh::new(
                    bevy::mesh::PrimitiveTopology::TriangleList,
                    bevy::asset::RenderAssetUsages::MAIN_WORLD
                        | bevy::asset::RenderAssetUsages::RENDER_WORLD,
                );
                // Seed with one degenerate triangle so Bevy's MeshAllocator never sees a 0-byte slab.
                mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, vec![[0.0f32; 3]; 3]);
                mesh.insert_attribute(Mesh::ATTRIBUTE_NORMAL, vec![[0.0, 1.0, 0.0]; 3]);
                mesh.insert_attribute(Mesh::ATTRIBUTE_UV_0, vec![[0.0f32; 2]; 3]);
                mesh.insert_attribute(Mesh::ATTRIBUTE_UV_1, vec![[0.0f32; 2]; 3]);
                mesh.insert_indices(bevy::mesh::Indices::U32(vec![0, 0, 0]));
                let mesh_handle = meshes.add(mesh);
                let [hue0, hue1, hue2] = cfg.drawn_hues();
                let mat_handle = materials.add(BlasterBoltMaterial {
                    base: StandardMaterial {
                        base_color: Color::WHITE,
                        base_color_texture: cfg.texture.clone(),
                        emissive: LinearRgba::BLACK,
                        unlit: true,
                        alpha_mode: AlphaMode::Add,
                        cull_mode: None,
                        ..default()
                    },
                    extension: Bindless(BlasterBoltExt {
                        hue0,
                        hue1,
                        hue2,
                        bloom_gain: {
                            let (base_w, bloom_w) = crate::fx::pack_bloom_material_params(3, true);
                            cfg.bloom_gain * (base_w + bloom_w * 0.5)
                        },
                        alpha_cutoff: 0.0079,
                        use_procedural: u32::from(cfg.texture.is_none()),
                    }),
                });
                let entity = commands
                    .spawn((
                        Mesh3d(mesh_handle.clone()),
                        MeshMaterial3d(mat_handle.clone()),
                        Transform::IDENTITY,
                        Visibility::Visible,
                        NotShadowCaster,
                        bevy::camera::visibility::NoFrustumCulling,
                    ))
                    .id();
                self.batches.insert(
                    cfg_id,
                    BlasterBatch {
                        entity,
                        mesh: mesh_handle,
                        material: mat_handle,
                        config: cfg,
                        was_visible: true,
                    },
                );
            }
        }

        // Reuse scratch buffers across batches to avoid per-frame allocations.
        let mut positions: Vec<[f32; 3]> = Vec::new();
        let mut normals: Vec<[f32; 3]> = Vec::new();
        let mut uvs: Vec<[f32; 2]> = Vec::new();
        // How many times longer than wide each round bolt looks, or 0 for a
        // flat one.
        let mut shapes: Vec<[f32; 2]> = Vec::new();
        let mut tris: Vec<u32> = Vec::new();

        // Rebuild the geometry of each pooled batch.
        for (&cfg_id, batch) in &mut self.batches {
            let Some(streaks) = by_cfg.get(&cfg_id) else {
                if batch.was_visible {
                    commands.entity(batch.entity).try_insert(Visibility::Hidden);
                    batch.was_visible = false;
                }
                continue;
            };
            if !batch.was_visible {
                commands
                    .entity(batch.entity)
                    .try_insert(Visibility::Visible);
                batch.was_visible = true;
            }
            // Each bolt is 2 quads in the same place (8 vertices, 12 indices).
            // Both face the camera, so a bolt never shows as crossed planes.
            positions.clear();
            normals.clear();
            uvs.clear();
            shapes.clear();
            tris.clear();
            positions.reserve(streaks.len() * 8);
            normals.reserve(streaks.len() * 8);
            uvs.reserve(streaks.len() * 8);
            shapes.reserve(streaks.len() * 8);
            tris.reserve(streaks.len() * 12);

            let half_len = batch.config.length_m * 0.5;
            let half_w = batch.config.width_m * 0.5;

            for bolt in streaks {
                let dir = bolt.way;
                let tail = bolt.at - dir * half_len.min(bolt.behind);
                let head = bolt.at + dir * half_len.min(bolt.before);

                let up_ref = if dir.y.abs() > 0.95 { Vec3::X } else { Vec3::Y };
                let right = dir.cross(up_ref).normalize_or_zero();
                let up = right.cross(dir).normalize_or_zero();

                // The light of the two quads adds up to the bolt's brightness.
                let mut planes = [(right, up); 2];
                let (mut tail, mut head, mut shape) = (tail, head, 0.0);
                if let Some(eye) = self.eye {
                    let middle = (tail + head) * 0.5;
                    let (long, side) = face(middle, (head - tail) * 0.5, half_w, eye);
                    (tail, head) = (middle - long, middle + long);
                    let to_eye = (eye - middle).normalize_or(Vec3::Y);
                    planes = [(side.normalize_or_zero(), to_eye); 2];
                    if self.round_from.is_some() {
                        shape = long.reject_from_normalized(to_eye).length() / half_w;
                    }
                }

                for (axis, norm) in planes {
                    let base_v = positions.len() as u32;
                    let off = axis * half_w;
                    positions.push((tail - off).to_array());
                    positions.push((tail + off).to_array());
                    positions.push((head + off).to_array());
                    positions.push((head - off).to_array());
                    let n = norm.to_array();
                    normals.extend_from_slice(&[n, n, n, n]);
                    uvs.extend_from_slice(&[[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]]);
                    shapes.extend_from_slice(&[[shape, 0.0]; 4]);
                    tris.extend_from_slice(&[
                        base_v,
                        base_v + 1,
                        base_v + 2,
                        base_v,
                        base_v + 2,
                        base_v + 3,
                    ]);
                }
            }

            let vert_count = positions.len();
            if vert_count == 0 {
                if batch.was_visible {
                    commands.entity(batch.entity).try_insert(Visibility::Hidden);
                    batch.was_visible = false;
                }
                continue;
            }
            if let Some(mut mesh) = meshes.get_mut(&batch.mesh) {
                if let Some(bevy::mesh::VertexAttributeValues::Float32x3(dst)) =
                    mesh.attribute_mut(Mesh::ATTRIBUTE_POSITION)
                {
                    dst.clear();
                    dst.extend_from_slice(&positions);
                } else {
                    mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, positions.clone());
                }
                if let Some(bevy::mesh::VertexAttributeValues::Float32x3(dst)) =
                    mesh.attribute_mut(Mesh::ATTRIBUTE_NORMAL)
                {
                    dst.clear();
                    dst.extend_from_slice(&normals);
                } else {
                    mesh.insert_attribute(Mesh::ATTRIBUTE_NORMAL, normals.clone());
                }
                if let Some(bevy::mesh::VertexAttributeValues::Float32x2(dst)) =
                    mesh.attribute_mut(Mesh::ATTRIBUTE_UV_0)
                {
                    dst.clear();
                    dst.extend_from_slice(&uvs);
                } else {
                    mesh.insert_attribute(Mesh::ATTRIBUTE_UV_0, uvs.clone());
                }
                if let Some(bevy::mesh::VertexAttributeValues::Float32x2(dst)) =
                    mesh.attribute_mut(Mesh::ATTRIBUTE_UV_1)
                {
                    dst.clear();
                    dst.extend_from_slice(&shapes);
                } else {
                    mesh.insert_attribute(Mesh::ATTRIBUTE_UV_1, shapes.clone());
                }
                if let Some(bevy::mesh::Indices::U32(dst)) = mesh.indices_mut() {
                    dst.clear();
                    dst.extend_from_slice(&tris);
                } else {
                    mesh.insert_indices(bevy::mesh::Indices::U32(tris.clone()));
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_configs_exist_and_fire_queues_bolt() {
        let mut sys = BlasterBatchSystem::default();
        sys.fire_bolt(
            DEFAULT_BLASTER_CONFIG_ID,
            None,
            Vec3::ZERO,
            Vec3::new(0.0, 0.0, 20.0),
            0.0,
            None,
            None,
            None,
        );
        assert_eq!(sys.active_count(), 1);
    }

    #[test]
    fn config_for_crystal_maps_crystal_color_and_speed_override() {
        let mut sys = BlasterBatchSystem::default();
        let id_green = sys.config_for_crystal(Some("GREEN"), None, Some(55.0), None);
        let id_purple = sys.config_for_crystal(Some("PURPLE"), None, None, None);
        assert_ne!(id_green, id_purple);
        assert!((sys.configs.get(&id_green).unwrap().speed_m - 55.0).abs() < 1e-5);
        assert!(sys.configs.get(&id_green).unwrap().hue1.y > 0.8);
        assert!(sys.configs.get(&id_purple).unwrap().hue0.z > 0.7);
    }

    #[test]
    fn a_round_bolt_faces_the_camera_and_never_gets_thin() {
        let (at, eye) = (Vec3::new(3.0, 1.0, -5.0), Vec3::new(-2.0, 4.0, 6.0));
        let to_eye = (eye - at).normalize();
        for long in [
            Vec3::X * 0.9,
            Vec3::new(0.3, 0.1, -0.8),
            to_eye * 0.9,
            to_eye * -0.9,
            Vec3::ZERO,
        ] {
            let (seen, side) = face(at, long, 0.09, eye);
            assert!((side.length() - 0.09).abs() < 1e-4, "{long}");
            assert!(side.dot(to_eye).abs() < 1e-4, "{long}");
            assert!(side.dot(seen).abs() < 1e-3, "{long}");
            let across = seen.reject_from_normalized(to_eye).length();
            assert!(across > 0.089, "{long} looks {across} m long");
            assert!(side.cross(seen).dot(to_eye) > 0.0, "{long} shows its front");
        }
        // Seen from the side, it keeps its own length.
        let still = face(Vec3::ZERO, Vec3::X * 0.9, 0.09, Vec3::Z * 9.0).0;
        assert!(still.distance(Vec3::X * 0.9) < 1e-5);
    }

    #[test]
    fn a_shot_without_a_target_flies_from_the_muzzle_to_its_point() {
        let mut world = World::new();
        let muzzle = world
            .spawn(GlobalTransform::from(Transform::from_xyz(1.0, 1.5, 0.0)))
            .id();
        let mut sys = BlasterBatchSystem::default();
        let mut oracle = ProjectileOracle::default();
        let mut meshes = Assets::<Mesh>::default();
        let mut mats = Assets::<BlasterBoltMaterial>::default();
        let shot = FreeShot {
            point: Vec3::new(1.0, 21.5, 0.0),
            surface: false,
        };
        // Two shots of a volley. The second one waits for its moment.
        for wait in [0.0, 0.1] {
            sys.fire_bolt(
                DEFAULT_BLASTER_CONFIG_ID,
                Some(muzzle),
                Vec3::new(1.0, 1.5, 0.0),
                shot.point,
                wait,
                Some(40.0),
                Some((EntityId(1), None, AbilityId(7), 0.0)),
                Some(&mut oracle),
            );
            sys.mark_free(shot, &mut oracle);
        }
        assert!(!sys.has_active_for(EntityId(1), EntityId(2), AbilityId(7)));
        let mut places = world.query::<&GlobalTransform>();
        let mut queue = bevy::ecs::world::CommandQueue::default();
        let mut ends = Vec::new();
        for _ in 0..40 {
            let mut commands = Commands::new(&mut queue, &world);
            sys.step(
                0.02,
                &places.query(&world),
                Some(&mut oracle),
                &mut commands,
                &mut meshes,
                &mut mats,
            );
            assert!(
                sys.bolts
                    .iter()
                    .all(|b| b.from == Vec3::new(1.0, 1.5, 0.0) && b.to == shot.point)
            );
            oracle.step(0.02, |_| None, |_, _| None);
            ends.extend(oracle.drain_events());
        }
        assert_eq!(ends.len(), 2, "each shot has its own bolt");
        for end in &ends {
            assert_eq!(end.free, Some(shot));
            assert_eq!(end.position, shot.point);
        }
        assert!(oracle.drain_impacts().is_empty());
        assert_eq!((sys.active_count(), oracle.active_count()), (0, 0));
    }

    #[test]
    fn delayed_bolt_registers_with_oracle_on_launch() {
        let mut world = World::new();
        let muzzle = world
            .spawn(GlobalTransform::from(Transform::from_xyz(1.0, 2.0, 3.0)))
            .id();
        let mut sys = BlasterBatchSystem::default();
        let mut oracle = ProjectileOracle::default();
        let mut meshes = Assets::<Mesh>::default();
        let mut mats = Assets::<BlasterBoltMaterial>::default();

        sys.fire_bolt(
            DEFAULT_BLASTER_CONFIG_ID,
            Some(muzzle),
            Vec3::ZERO,
            Vec3::new(1.0, 2.0, 23.0),
            0.1,
            Some(40.0),
            Some((EntityId(1), Some(EntityId(2)), AbilityId(7), 1.5)),
            Some(&mut oracle),
        );
        assert!(!oracle.has_active_for(EntityId(1), EntityId(2), AbilityId(7)));
        assert!(sys.has_active_for(EntityId(1), EntityId(2), AbilityId(7)));

        let mut places = world.query::<&GlobalTransform>();
        let mut queue = bevy::ecs::world::CommandQueue::default();
        let mut commands = Commands::new(&mut queue, &world);
        sys.step(
            0.12,
            &places.query(&world),
            Some(&mut oracle),
            &mut commands,
            &mut meshes,
            &mut mats,
        );
        assert!(oracle.has_active_for(EntityId(1), EntityId(2), AbilityId(7)));
        assert_eq!(sys.bolts[0].from, Vec3::new(1.0, 2.0, 3.0));
    }

    #[test]
    fn a_bolt_stops_with_its_flight_and_keeps_its_hue() {
        let mut world = World::new();
        let mut sys = BlasterBatchSystem::default();
        let mut oracle = ProjectileOracle::default();
        let mut meshes = Assets::<Mesh>::default();
        let mut mats = Assets::<BlasterBoltMaterial>::default();
        sys.fire_bolt(
            DEFAULT_BLASTER_CONFIG_ID,
            None,
            Vec3::ZERO,
            Vec3::new(0.0, 0.0, 20.0),
            0.0,
            Some(40.0),
            Some((EntityId(1), Some(EntityId(2)), AbilityId(7), 0.0)),
            Some(&mut oracle),
        );
        sys.mark_hue(Some("GREEN".into()), &mut oracle);
        let mut places = world.query::<&GlobalTransform>();
        let mut queue = bevy::ecs::world::CommandQueue::default();
        // The target walks away, and the bolt follows it past its first point.
        let runs_to = Vec3::new(0.0, 0.0, 24.0);
        let mut ends = Vec::new();
        for _ in 0..40 {
            let mut commands = Commands::new(&mut queue, &world);
            sys.step(
                0.02,
                &places.query(&world),
                Some(&mut oracle),
                &mut commands,
                &mut meshes,
                &mut mats,
            );
            assert_eq!(sys.active_count(), oracle.active_count());
            oracle.step(0.02, |_| Some(runs_to), |_, _| None);
            ends.extend(oracle.drain_events());
        }
        assert_eq!(ends.len(), 1);
        assert_eq!(ends[0].position, runs_to);
        assert_eq!(ends[0].shot.hue.as_deref(), Some("GREEN"));
        assert_eq!(sys.active_count(), 0);
    }

    /// Steps the bolts and then the oracle, as a frame does.
    fn frame(
        world: &mut World,
        sys: &mut BlasterBatchSystem,
        oracle: &mut ProjectileOracle,
        dt: f32,
    ) {
        let mut meshes = Assets::<Mesh>::default();
        let mut mats = Assets::<BlasterBoltMaterial>::default();
        let mut places = world.query::<&GlobalTransform>();
        let mut queue = bevy::ecs::world::CommandQueue::default();
        let mut commands = Commands::new(&mut queue, world);
        sys.step(
            dt,
            &places.query(world),
            Some(oracle),
            &mut commands,
            &mut meshes,
            &mut mats,
        );
        queue.apply(world);
        oracle.step(dt, |_| None, |_, _| None);
    }

    #[test]
    fn a_bolt_never_shows_as_crossed_planes() {
        let eye = Vec3::new(4.0, 3.0, 6.0);
        for round in [None, Some(eye)] {
            let mut world = World::new();
            let mut meshes = Assets::<Mesh>::default();
            let mut mats = Assets::<BlasterBoltMaterial>::default();
            let mut sys = BlasterBatchSystem {
                eye: Some(eye),
                round_from: round,
                ..default()
            };
            let id = DEFAULT_BLASTER_CONFIG_ID;
            let to = Vec3::X * 20.0;
            sys.fire_bolt(id, None, Vec3::ZERO, to, 0.0, Some(40.0), None, None);
            let mut places = world.query::<&GlobalTransform>();
            let mut queue = bevy::ecs::world::CommandQueue::default();
            let mut commands = Commands::new(&mut queue, &world);
            let places = places.query(&world);
            sys.step(0.1, &places, None, &mut commands, &mut meshes, &mut mats);
            let mesh = meshes.get(&sys.batches[&id].mesh).unwrap();
            let Some(bevy::mesh::VertexAttributeValues::Float32x3(at)) =
                mesh.attribute(Mesh::ATTRIBUTE_POSITION)
            else {
                panic!("the bolt has corners");
            };
            assert_eq!(at.len(), 8);
            assert_eq!(at[..4], at[4..], "both quads lie in the same place");
            let [a, b, c] = [at[0], at[1], at[2]].map(Vec3::from);
            let front = (b - a).cross(c - a).normalize();
            let to_eye = (eye - (a + c) * 0.5).normalize();
            assert!(front.dot(to_eye).abs() > 0.99, "it faces the camera");
            if let Some(pink) = PLAIN_BOLT_CHECK {
                let look = &mats.get(&sys.batches[&id].material).unwrap().extension;
                for hue in [look.hue0, look.hue1, look.hue2] {
                    assert_eq!(hue.truncate(), pink);
                }
            }
        }
    }

    #[test]
    fn an_unseen_bolt_lands_and_is_not_drawn() {
        let mut world = World::new();
        let mut sys = BlasterBatchSystem::default();
        let mut oracle = ProjectileOracle::default();
        sys.fire_bolt(
            DEFAULT_BLASTER_CONFIG_ID,
            None,
            Vec3::ZERO,
            Vec3::X * 20.0,
            0.0,
            Some(200.0),
            Some((EntityId(1), Some(EntityId(2)), AbilityId(7), 1.5)),
            Some(&mut oracle),
        );
        sys.hide();
        for _ in 0..20 {
            frame(&mut world, &mut sys, &mut oracle, 0.02);
            assert_eq!(sys.streaks().count(), 0);
            assert_eq!(sys.bolts_ahead(&oracle, 0.02).count(), 0);
        }
        assert!(sys.batches.is_empty());
        assert_eq!(oracle.drain_impacts().len(), 1);
    }

    #[test]
    fn a_drawn_bolt_tells_its_next_place_and_its_own_colour() {
        // The oracle flies the first bolt, and the batch flies the second one.
        let shot = (EntityId(1), Some(EntityId(2)), AbilityId(7), 0.0);
        for meta in [Some(shot), None] {
            let mut world = World::new();
            let mut sys = BlasterBatchSystem::default();
            let mut oracle = ProjectileOracle::default();
            let green = sys.config_for_crystal(Some("GREEN"), None, None, None);
            // The second bolt still waits for its moment.
            for (id, wait) in [(green, 0.0), (DEFAULT_BLASTER_CONFIG_ID, 9.0)] {
                let (to, speed) = (Vec3::X * 20.0, Some(40.0));
                let oracle = Some(&mut oracle);
                sys.fire_bolt(id, None, Vec3::ZERO, to, wait, speed, meta, oracle);
            }
            let mut ahead: Vec<(u64, Vec3, Vec3)> = Vec::new();
            for step in 0..30 {
                frame(&mut world, &mut sys, &mut oracle, 0.02);
                let drawn: Vec<Vec3> = sys.streaks().map(|(_, s)| s.at).collect();
                if step > 0 {
                    assert_eq!(drawn.len(), ahead.len(), "step {step}");
                }
                for (at, (number, told, colour)) in drawn.iter().zip(&ahead) {
                    assert!(at.distance(*told) < 1e-3, "step {step}: {at} {told}");
                    assert_eq!(*number, sys.bolts[0].id, "a bolt keeps its number");
                    assert_eq!(*colour, sys.configs[&green].drawn_hues()[1].truncate());
                }
                ahead = sys.bolts_ahead(&oracle, 0.02).collect();
            }
            assert!(ahead.is_empty(), "the bolt has landed");
        }
    }

    #[test]
    fn bolts_are_drawn_again_after_a_change_of_area() {
        let mut world = World::new();
        let mut sys = BlasterBatchSystem::default();
        let mut oracle = ProjectileOracle::default();
        let mut shoot = |world: &mut World| {
            sys.fire_bolt(
                DEFAULT_BLASTER_CONFIG_ID,
                None,
                Vec3::ZERO,
                Vec3::X * 10.0,
                0.0,
                Some(40.0),
                None,
                None,
            );
            frame(world, &mut sys, &mut oracle, 0.01);
            sys.batches[&DEFAULT_BLASTER_CONFIG_ID].entity
        };
        let first = shoot(&mut world);
        assert!(world.get::<Mesh3d>(first).is_some());
        world.despawn(first);
        let second = shoot(&mut world);
        assert!(world.get::<Mesh3d>(second).is_some());
    }

    #[test]
    fn each_bolt_of_a_burst_reads_the_crosshair_when_it_leaves() {
        let mut world = World::new();
        let mut sys = BlasterBatchSystem::default();
        let mut oracle = ProjectileOracle::default();
        let wall = |at| {
            Some(Sight {
                on: None,
                spot: None,
                at,
                way: Vec3::ZERO,
                surface: true,
            })
        };
        let (first, second) = (Vec3::new(20.0, 0.0, 5.0), Vec3::new(20.0, 0.0, -5.0));
        sys.sight = wall(first);
        for wait in [0.0, 0.1] {
            sys.fire_bolt(
                DEFAULT_BLASTER_CONFIG_ID,
                None,
                Vec3::ZERO,
                Vec3::X * 10.0,
                wait,
                Some(40.0),
                Some((EntityId(1), Some(EntityId(2)), AbilityId(7), 1.5)),
                Some(&mut oracle),
            );
            let mut places = world.query::<&GlobalTransform>();
            sys.follow_crosshair(&places.query(&world), &mut oracle);
        }
        sys.sight = wall(second);
        frame(&mut world, &mut sys, &mut oracle, 0.12);
        assert_eq!((sys.bolts[0].to, sys.bolts[1].to), (first, second));
        for _ in 0..40 {
            frame(&mut world, &mut sys, &mut oracle, 0.05);
        }
        // Both went to the wall, and each brought its blow to the target once.
        let brought = oracle.drain_impacts();
        assert_eq!(brought.len(), 2);
        assert!(brought.iter().all(|ev| ev.target == Some(EntityId(2))));
        assert_eq!(oracle.active_count(), 0);
    }
}

fn register_bolt_oracle(
    oracle: Option<&mut ProjectileOracle>,
    oracle_meta: Option<(EntityId, Option<EntityId>, AbilityId, f32)>,
    from: Vec3,
    to: Vec3,
    speed_m: f32,
) -> Option<ProjectileTransactionId> {
    let (Some((caster, target, ability, near_m)), Some(orc)) = (oracle_meta, oracle) else {
        return None;
    };
    let timeout_secs = if speed_m > 0.01 {
        (from.distance(to) / speed_m + 0.5).min(5.0)
    } else {
        5.0
    };
    // The oracle counts the near event in seconds.
    let near_secs = near_m / speed_m.max(0.01);
    Some(orc.register(
        caster,
        target,
        ability,
        BATCHED_BOLT,
        from,
        to,
        speed_m,
        near_secs,
        timeout_secs,
    ))
}
