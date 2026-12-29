//! The viewer's sets of settings, one file each in `data/tuning`.
//!
//! The defaults here are the values the viewer used before they moved into
//! files. The environment variables that already scaled some of them
//! (`OPENHERO_LAMP_LIGHT`, `OPENHERO_LIGHT_SCALE` and the others) still
//! multiply on top of these values.

crate::tunables! {
    /// How the viewer turns a room's lighting profile into Bevy lights.
    ///
    /// Light levels are calibrated for Bevy's default camera exposure
    /// (`EV100 = 9.7`), where 1,000 lux on a white surface facing the light
    /// gives about 0.32 linear brightness.
    pub struct Lighting in "lighting.txt" {
        /// The key light of a room lit by a three-point profile, in lux.
        key_light: f32 = 1_800.0,
        /// The fill light of a three-point profile, in lux.
        fill_light: f32 = 550.0,
        /// The rim light of a three-point profile, in lux.
        rim_light: f32 = 350.0,
        /// The upper light a `textured` room's illumination ramp makes, in lux.
        /// Such a room has no sun, because the game shades it from its baked
        /// ramp and its placed lamps.
        ramp_high_light: f32 = 260.0,
        /// The lower light a `textured` room's ramp makes, in lux.
        ramp_low_light: f32 = 50.0,
        /// The light a room's placed lamps add to it from above, in lux per
        /// unit of the lamps' mean strength.
        lamp_room_fill: f32 = 420.0,
        /// The flat ambient fill of a room with no environment cubemap, in
        /// candela per square metre.
        ambient_fill: f32 = 110.0,
        /// The share of the flat ambient fill a room keeps when it has an
        /// environment cubemap.
        environment_ambient: f32 = 0.45,
        /// The strength of a room's environment cubemap. It is divided by the
        /// cubemap's mean brightness, so dim cubemaps still light the room.
        environment_light: f32 = 300.0,
        /// The share of its cubemap an interior room is lit by. Indoors the
        /// cubemap is mostly a reflection probe.
        environment_light_interior: f32 = 0.55,
        /// The share of the flat ambient fill an interior room keeps.
        ambient_interior: f32 = 0.14,
        /// The camera-facing rim light on characters, in lux, before the
        /// room's own rim strength multiplies it.
        character_rim_light: f32 = 160.0,
        /// How bright one unit of a placed lamp's strength is, in lumens, at
        /// an 8-metre reach. It is large because a room's other fill is small.
        lamp_lumens: f32 = 900_000.0,
        /// The angle from a lamp's axis where its cone starts to fade, in
        /// radians.
        lamp_inner_angle: f32 = 1.16,
        /// The angle from a lamp's axis where its cone ends, in radians.
        /// The viewer holds it to at most 1.4, because a directional lamp's
        /// shadow map is this wide.
        lamp_outer_angle: f32 = 1.4,
        /// How many lamps cast shadows at once, when the Shadow Quality option
        /// does not say. Each one is a shadow map redrawn every frame.
        /// `OPENHERO_LAMP_SHADOWS` overrides it.
        lamp_shadows_near: usize = 6,
        /// How far the camera may be outside a lamp's reach for the lamp to
        /// cast a shadow, in metres. The game's lamp shadows have faded out
        /// at 30.
        lamp_shadow_reach: f32 = 30.0,
        /// How far the camera's light clusters reach, in metres.
        cluster_far: f32 = 250.0,
        /// How fast lights ease toward a new room's levels. Higher is faster;
        /// at 2.5 the ease is about two-thirds done after 0.4 seconds.
        room_blend_rate: f32 = 2.5,
        /// How fast the colour grading fades to a new room's, in fades per
        /// second.
        colour_cube_blend_rate: f32 = 1.4,
        /// How strongly colour brighter than white blooms. 0 turns the bloom off.
        bloom: f32 = 0.14,
        /// The most bloom any room gets. A room's own bloom setting is capped at
        /// this number divided by `bloom`.
        bloom_max: f32 = 0.45,
        /// The sun of the practice arena, which has no lighting profile, in lux.
        arena_sun: f32 = 2_400.0,
        /// The ambient fill of the practice arena.
        arena_ambient: f32 = 260.0,
        /// The sun of an outdoor `textured` room (Tython), in lux, in the
        /// sunlit end of its ramp.
        outdoor_sun: f32 = 2_300.0,
        /// The fill from the sun's opposite side in such a room, in lux, in
        /// the dark end of its ramp.
        outdoor_fill: f32 = 900.0,
        /// A multiplier on an outdoor room's environment light, which is
        /// what lights the shade.
        outdoor_environment: f32 = 1.7,
        /// Post-tonemapping colour saturation across the 3D scene (`1.0` keeps
        /// full PBR saturation, `0.0` is greyscale).
        saturation: f32 = 0.90,
        /// Combat FX relevance quality tier (`0` unlimited through `4` very high).
        fx_relevance_tier: f32 = 4.0,
        /// Target active combat FX cap for the PD feedback budget controller (`5` to `50`).
        fx_limit: f32 = 25.0,
    }
}

crate::tunables! {
    /// Animation timings for cutscene gestures and the player's aim.
    pub struct Animation in "animation.txt" {
        /// How long a cutscene gesture or posture takes to blend in or out,
        /// in seconds.
        gesture_crossfade: f32 = 0.6,
        /// How long a finished gesture holds its last frame before it lets
        /// go, in seconds.
        gesture_hold: f32 = 1.0,
        /// How long a held gesture takes to fade back to the base pose, in
        /// seconds.
        gesture_release: f32 = 1.2,
        /// How long the pose from before a camera cut takes to fade out, in
        /// seconds.
        pose_snapshot: f32 = 0.35,
        /// Whether cutscene blends are eased (1) or change at a steady rate
        /// (0). Eased blends start and end gently.
        gesture_ease: f32 = 1.0,
        /// How far the player's chest turns toward a target before it stops,
        /// in degrees.
        aim_limit_degrees: f32 = 60.0,
    }
}

crate::tunables! {
    /// Conversations and interacting with characters.
    pub struct Talk in "talk.txt" {
        /// How long a line without voice-over stays up before the
        /// conversation moves on, in seconds.
        unvoiced_line_seconds: f32 = 2.0,
        /// How near the player must be to a character to start a conversation,
        /// in metres.
        interact_reach: f32 = 4.0,
        /// How far below each actor's head bone an over-the-shoulder conversation
        /// shot is measured from, in metres. A larger number puts both the
        /// camera and the point it looks at lower. The value 0.25 was matched
        /// to a recording of the game.
        camera_anchor_drop: f32 = 0.25,
        /// How much the sideways offset of an over-the-shoulder camera is
        /// scaled by. A larger number moves the camera further to the side,
        /// which pushes the listener toward the edge of the frame. The value
        /// 2 was matched to four shots of a recording of the game.
        ots_side_scale: f32 = 2.0,
    }
}

crate::tunables! {
    /// Area music.
    pub struct Music in "music.txt" {
        /// Music volume, from 0 (silent) to 1. `OPENHERO_MUSIC_VOLUME`
        /// overrides it.
        volume: f32 = 0.35,
        /// The share of the volume music keeps while a conversation plays.
        talk_share: f32 = 0.45,
        /// How long music takes to fade from silent to full volume, in
        /// seconds.
        fade_seconds: f32 = 1.2,
        /// Ability and weapon sound volume, from 0 (silent) to 1, for a
        /// sound right beside the camera.
        effects_volume: f32 = 0.25,
        /// How far away, in metres, an ability's sound fades to silence.
        effects_reach: f32 = 40.0,
        /// Multiplier on locomotion footsteps and armor foley loudness (0 to 2).
        footstep_volume: f32 = 1.0,
        /// How far away, in metres, footsteps and armor foley fade to silence.
        footstep_reach: f32 = 14.0,
        /// Interface sound volume, from 0 (silent) to 1, for button clicks
        /// and window sounds.
        interface_volume: f32 = 0.5,
    }
}

crate::tunables! {
    /// How the player moves: SWTOR's keyboard turning, backpedal and Sprint.
    pub struct Movement in "movement.txt" {
        /// How fast the turn keys turn the player in the classic camera, in
        /// degrees a second ([verify]: not read from the game yet).
        keyboard_turn_degrees: f32 = 180.0,
        /// The share of the run speed the player keeps while moving
        /// backward. The humanoid character specification gives a back
        /// speed of 0.36 against a run speed of 0.6, which is 60%.
        backpedal_share: f32 = 0.6,
        /// The share of the run speed Sprint gives out of combat. The
        /// Sprint ability's movement multiplier is 1.35.
        sprint_share: f32 = 1.35,
        /// How much faster the run clip plays at Sprint speed, from 0 (the
        /// clip's own pace) to 1 (as much faster as the player moves).
        sprint_clip_speedup: f32 = 1.0,
        /// How fast the classic camera swings back behind a running
        /// character, as a rate a second. 0 leaves the camera where the
        /// player put it.
        camera_follow_rate: f32 = 2.0,
        /// The nearest the mouse wheel brings the camera, in metres (restored to `1.5`;
        /// binary pass used `0.0`).
        camera_zoom_min: f32 = 1.5,
        /// The farthest the mouse wheel takes the camera, in metres (restored to `12.0`;
        /// binary pass used `25.0`).
        camera_zoom_max: f32 = 12.0,
        /// How much one wheel notch changes the camera's distance, as a
        /// share of it.
        camera_zoom_step: f32 = 0.15,
        /// How fast the camera eases to the distance the wheel asked for,
        /// as a rate a second. 0 jumps there at once.
        camera_zoom_rate: f32 = 12.0,
        /// 1: Smart Camera swings behind the character when moving without a
        /// mouse button held. 0: camera yaw stays where the player placed it.
        smart_camera: f32 = 1.0,
        /// 1: in the classic camera the body turns to the way it moves, as
        /// SWTOR's does (a strafe runs sideways, a back-diagonal backs away).
        /// 0 (and the Action camera): the lower body clamps its bearing to
        /// `aim_limit_degrees` and the spine counter-twists forward.
        strafe_body_turn: f32 = 1.0,
        /// How fast the locomotion bearing ramps toward its target, in degrees
        /// a second (matches SWTOR's 700 deg/s linear ramp).
        body_turn_rate: f32 = 700.0,
        /// Upward speed a jump leaves the feet with, in metres a second.
        jump_speed: f32 = 10.5,
        /// Gravity, in metres a second squared (`-2.5` world units/s^2).
        gravity: f32 = 25.0,
        /// Ability queue window in milliseconds (SWTOR supports 0, 250, 500, 750, 1000).
        ability_queue_ms: f32 = 500.0,
        /// 1: activating an ability automatically faces the target.
        auto_face_target: f32 = 1.0,
        /// 1: activating an offensive ability with no target acquires the
        /// closest living hostile in range.
        auto_target_closest: f32 = 1.0,
    }
}

crate::tunables! {
    /// The action camera's field of view, reticle, attack timing and impact
    /// feedback. The combat rules themselves are constants in `sim::action`,
    /// because every peer in a shared game must use the same numbers.
    pub struct ActionMode in "action.txt" {
        /// How fast the active shoulder offset eases toward the target side, per second.
        shoulder_swap_rate: f32 = 10.0,
        /// Base vertical field of view in Action Mode, in degrees.
        base_fov_degrees: f32 = 50.0,
        /// Additional vertical field of view during Action Sprint, in degrees.
        sprint_fov_offset: f32 = 4.0,
        /// Additional vertical field of view during Roll Dodge, in degrees.
        dodge_fov_offset: f32 = 5.0,
        /// Duration over which dynamic field-of-view kicks ease back to base, in seconds.
        fov_ease_seconds: f32 = 0.25,

        /// Maximum distance in metres for reticle-driven world interaction highlights.
        interact_reach: f32 = 6.0,
        /// Distance in metres within which reticle-driven interaction is at full reach.
        interact_near_reach: f32 = 4.0,
        /// Enemy bounding capsule width in metres for Stage 1 reticle raycasts.
        capsule_width: f32 = 0.8,
        /// Enemy bounding capsule height in metres for Stage 1 reticle raycasts.
        capsule_height: f32 = 1.9,
        /// Stage 2 soft-target magnetism cone half-angle, in radians.
        magnetism_cone_rad: f32 = 0.18,
        /// Grace window in milliseconds before a soft target drops after leaving the cone.
        soft_target_grace_ms: usize = 400,

        /// Maximum tap hold time in milliseconds for a Light Attack.
        light_tap_threshold_ms: usize = 250,
        /// Dedicated Light Attack cooldown in milliseconds (independent of GCD).
        light_attack_cooldown_ms: usize = 900,
        /// Minimum hold time in milliseconds for a Medium Attack release.
        medium_attack_min_ms: usize = 400,
        /// Full Heavy Attack charge duration for melee weapons, in milliseconds.
        heavy_melee_charge_ms: usize = 1200,
        /// Full Heavy Attack charge duration for ranged weapons, in milliseconds.
        heavy_ranged_charge_ms: usize = 1400,

        /// Cooldown in milliseconds between Dual 5+1 bar swaps.
        bar_swap_cooldown_ms: usize = 250,
        /// Animation hitstop pause duration in milliseconds on impactful counters.
        hitstop_ms: usize = 35,
        /// Damped camera kick angle in degrees on impactful counters.
        hitstop_camera_kick_deg: f32 = 1.5,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Tunable, parse};

    fn checked_in<T: Tunable>() -> (T, String) {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../data/tuning")
            .join(T::FILE);
        let text = std::fs::read_to_string(&path)
            .unwrap_or_else(|e| panic!("{} cannot be read: {e}", path.display()));
        let (values, problems) = parse::<T>(&text);
        assert!(problems.is_empty(), "{}: {problems:?}", T::FILE);
        (values, text)
    }

    /// Every checked-in file reads without a problem and names every setting,
    /// so the files show everything there is to tune.
    fn complete<T: Tunable>() {
        let (_, text) = checked_in::<T>();
        for key in T::KEYS {
            let named = text
                .lines()
                .any(|line| line.split_whitespace().next() == Some(key));
            assert!(named, "{} does not name `{key}`", T::FILE);
        }
    }

    #[test]
    fn the_checked_in_files_name_every_setting() {
        complete::<Lighting>();
        complete::<Animation>();
        complete::<Talk>();
        complete::<Music>();
        complete::<Movement>();
        complete::<ActionMode>();
    }

    #[test]
    fn action_mode_defaults_match_checked_in_file() {
        let defaults = ActionMode::default();
        let (checked_in_values, _) = checked_in::<ActionMode>();
        assert_eq!(defaults, checked_in_values);
    }

    #[test]
    fn lighting_defaults_match_checked_in_lamp_shadow_limits() {
        let defaults = Lighting::default();
        assert_eq!(defaults.lamp_shadows_near, 6);
        assert_eq!(defaults.lamp_shadow_reach, 30.0);
        let (checked_in_values, _) = checked_in::<Lighting>();
        assert_eq!(checked_in_values.lamp_shadows_near, 6);
        assert_eq!(checked_in_values.lamp_shadow_reach, 30.0);
    }
}
