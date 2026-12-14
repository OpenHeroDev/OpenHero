use bevy::prelude::*;
use swtor_world::fx::EmitterShape;


pub(super) fn rot_deg_yxz(deg: [f32; 3]) -> Quat {
    crate::fx_eval::rot_deg_yxz(deg)
}

/// How high above a character's feet the viewer draws its nameplate, in
/// metres (the HUD's floating name and health bar).
pub const NAMEPLATE_HEIGHT: f32 = 2.15;

/// How far above the nameplate an effect on the `nameplate` bone hangs: SWTOR
/// draws its mission markers there, over the name.
pub const ABOVE_NAMEPLATE: f32 = 0.75;

pub(super) fn fx_hash_f32(seed: u32, salt: u32) -> f32 {
    let mut x = seed ^ salt.wrapping_mul(0x9e37_79b9);
    x ^= x >> 16;
    x = x.wrapping_mul(0x7feb_352d);
    x ^= x >> 15;
    x = x.wrapping_mul(0x846c_a68b);
    x ^= x >> 16;
    (x >> 8) as f32 / ((1u32 << 24) as f32)
}

#[allow(clippy::too_many_arguments)]
pub(super) fn shape_offset_and_vel(
    shape: EmitterShape,
    radius: [f32; 3],
    within_radius: bool,
    capsule_pos_z: f32,
    capsule_neg_z: f32,
    capsule_dome: f32,
    shell_thickness: f32,
    spray_angle: f32,
    speed: f32,
    i: u32,
    count: u32,
) -> (Vec3, Vec3) {
    crate::fx_eval::eval_emitter_shape(
        shape,
        radius,
        within_radius,
        capsule_pos_z,
        capsule_neg_z,
        capsule_dome,
        shell_thickness,
        spray_angle,
        speed,
        count.wrapping_mul(31) ^ i,
        i,
    )
}

pub(super) fn try_add_child(commands: &mut Commands, parent: Entity, child: Entity) {
    commands.queue(move |world: &mut World| {
        if world.get_entity(parent).is_ok() && world.get_entity(child).is_ok() {
            world.entity_mut(parent).add_child(child);
        }
    });
}


pub(super) fn fx_log_enabled() -> bool {
    static ENABLED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ENABLED.get_or_init(|| std::env::var("OPENHERO_FX_LOG").is_ok_and(|v| v == "1"))
}


