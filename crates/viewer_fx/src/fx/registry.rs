use bevy::prelude::*;

pub use viewer_bodies::fx::{
    AbilityProjectileMeta, ActiveShake, AttenuatedSoundEvent, FxAreaWind, FxCameraShake, FxCue,
    FxCues, FxLookStops, FxSoundQueue, FxStops, HitPart, ability_launches_projectile,
    ability_projectile_meta, ability_scripts, push_body_notes, set_ability_scripts,
    step_shake_instance, take_body_notes,
};

pub(super) static CAST_COUNTER: std::sync::atomic::AtomicU32 =
    std::sync::atomic::AtomicU32::new(1);

/// Applies active `epp::CAMERA_SHAKE` impulses on the active 3D camera.
pub fn apply_camera_shake(
    time: Res<Time>,
    mut shake: ResMut<FxCameraShake>,
    mut cams: Query<(&mut Transform, Has<viewer::MainCamera>), With<Camera3d>>,
) {
    let dt = time.delta_secs().min(0.05);
    let prev = shake.last_offset;
    let mut offset = Vec3::ZERO;
    shake.active.retain_mut(|s| {
        let delta = step_shake_instance(s, dt);
        offset += delta;
        s.age < s.duration
    });
    // The player's view; with portrait cameras about there is more than one.
    if let Some(mut cam_tf) = super::view_camera(cams.iter_mut()) {
        cam_tf.translation += offset - prev;
    }
    shake.last_offset = offset;
}
