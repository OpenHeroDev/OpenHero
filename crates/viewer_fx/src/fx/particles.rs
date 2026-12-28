use bevy::prelude::*;
use fmt_swtor::fxspec::Curve;

use super::*;

pub use viewer_bodies::fx::FxNode;

/// An active 3D `.gr2` effect model or ground projector animation.
#[derive(Component)]
pub struct FxTimedMesh {
    pub(super) age: f32,
    pub(super) delay: f32,
    pub(super) duration: f32,
    pub(super) base_pos: Vec3,
    pub(super) base_scale: Vec3,
    pub(super) animated_position: Option<Curve<[f32; 3]>>,
    pub(super) animated_scale: Option<Curve<[f32; 3]>>,
    pub(super) animated_rotation: Option<Curve<f32>>,
    pub(super) animated_full_rotation_deg: Option<Curve<[f32; 3]>>,
    pub(super) base_rot: Quat,
    pub(super) fade_in: Option<Curve<f32>>,
    pub(super) fade_out: Option<Curve<f32>>,
    pub(super) fade_out_secs: f32,
    pub(super) fade_out_on_fx_stop: bool,
    pub(super) how_to_stop: String,
    pub(super) stopping: bool,
    pub(super) stop_age: f32,
    pub(super) color: Option<Curve<[f32; 4]>>,
    pub(super) tint: [f32; 4],
    pub(super) u_scroll: f32,
    pub(super) v_scroll: f32,
    pub(super) u_tile: f32,
    pub(super) v_tile: f32,
    pub(super) is_opaque: bool,
    pub(super) additive: bool,
    pub(super) material: Option<Handle<StandardMaterial>>,
    pub(super) anim_vfx_material: Option<Handle<viewer::animated_vfx::AnimatedVfxMaterial>>,
    pub(super) anim_uv_material: Option<Handle<viewer::animated_uv::AnimatedUvMaterial>>,
    pub(super) anim_flipbook_material:
        Option<Handle<viewer::animated_flipbook::AnimatedFlipbookMaterial>>,
    pub(super) decal_material: Option<Handle<ProjectorDecalMaterial>>,
}

/// An active temporary point light from `_fxLightList`.
#[derive(Component)]
pub struct FxPointLight {
    pub(super) age: f32,
    pub(super) delay: f32,
    pub(super) duration: f32,
    pub(super) base_intensity: f32,
    pub(super) base_swtor_intensity: f32,
    pub(super) zero_intensity_curve: bool,
    /// Lower values take priority when the active FX light cap is reached
    /// (`0` for character/combat-attached lights such as lightsabers, `1` for
    /// ambient world FX lights).
    pub(super) priority: u8,
    pub(super) intensity_curve: Curve<f32>,
    pub(super) color_curve: Curve<[f32; 4]>,
    pub(super) fade_in: Option<Curve<f32>>,
    pub(super) fade_out: Option<Curve<f32>>,
    pub(super) fade_out_secs: f32,
    pub(super) how_to_stop: String,
    pub(super) stopping: bool,
    pub(super) stop_age: f32,
}

/// A running lightning node and the mesh entity that draws its bolt.
#[derive(Component)]
pub struct FxBeam {
    /// The node's spec. The simulation starts from it on the first frame.
    pub(super) spec: fmt_swtor::fxlightning::LightningSpec,
    pub(super) sim: Option<super::lightning::LightningSim>,
    pub(super) seed: u32,
    /// The node's placed entity, where the bolt starts.
    pub(super) from_entity: Entity,
    /// The object the bolt ends at, or `None` for a fixed point.
    pub(super) to_entity: Option<Entity>,
    pub(super) to_pos: Vec3,
    pub(super) linked_light: Option<Entity>,
    pub(super) mesh: Handle<Mesh>,
    pub(super) material: Handle<SoftParticleMaterial>,
    pub(super) batch_key: super::particle_sim::BillboardBatchKey,
    pub(super) vert_count: usize,
}

impl FxBeam {
    /// Whether the bolt has put any vertices into its batch so far.
    pub fn has_drawn(&self) -> bool {
        self.vert_count > 0
    }

    /// The material of the batch that draws the bolt.
    pub fn material(&self) -> &Handle<SoftParticleMaterial> {
        &self.material
    }
}
