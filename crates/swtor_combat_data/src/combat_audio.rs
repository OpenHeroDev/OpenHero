//! Verified Wwise combat and locomotion sound event mappings.
//!
//! Every Wwise event name listed here has been verified directly against
//! `swtor_main_bnk_audiodata_1.tor` in the live SWTOR install.

use std::collections::HashMap;

use fmt_swtor::aam;
use fmt_swtor::acb::CombatBarkKind;
pub use fmt_swtor::wwise::{
    AudioPriorityClass, CurveShape, RtpcCurve, RtpcCurvePoint, effective_priority,
};

use swtor_world::clipset::Weapon;
use swtor_world::music::fnv1_32;
use swtor_world::sfx::{SoundBanks, SoundRef};

/// Verified Wwise event names from SWTOR's logic sound banks.
pub const SABER_CLASH: &str = "Play_damage_lightsaber_clash";
pub const SABER_LOCK_LOOP: &str = "Play_cine_weapon_saber_clashloop";
pub const SABER_DEFLECT_1: &str = "Play_impact_saberdeflect_layer1";
pub const SABER_DEFLECT_2: &str = "Play_impact_saberdeflect_layer2";
pub const SABER_IGNITE: &str = "Play_cine_lightsaberactivate_normal_oneoff_01";
pub const SABER_EXTINGUISH: &str = "Play_cine_lightsaberdeactivate_normal_oneoff_01";
pub const SABER_HUM_LOOP: &str = "Play_cine_lightsaberhum_normal_loop_01";
pub const SABER_ACTIVE_LOOP: &str = "play_weapon_melee_righthand_activeloop";
pub const SABER_SWING_RIGHT: &str = "play_weapon_melee_righthand_swing_normal";
pub const SABER_SWING_LEFT: &str = "play_weapon_melee_lefthand_swing_normal";
pub const SABER_WHOOSH_RIGHT: &str = "play_weapon_lightsaber_awesomeness_right";
pub const SABER_WHOOSH_LEFT: &str = "play_weapon_lightsaber_awesomeness_left";
pub const SHIELD_ABSORB: &str = "Play_ability_bountyhunter_interceptorscreen_absorb";
pub const DEFLECTION_CAST: &str = "Play_ability_jediconsular_deflection_cast";
pub const CHOKE_CRUNCH: &str = "Play_ability_sithwarrior_choke_smallcrunch";
pub const CHOKE_VOCAL: &str = "Play_cine_custom_choke_male_medium";
pub const BODYFALL_STONE: &str = "Play_cine_bodyfall_stone_normal_oneoff_01";
pub const BODYFALL_METAL: &str = "Play_cine_bodyfall_metal_normal_oneoff_01";
pub const BODY_LAND: &str = "Play_cine_bodyland_stone_normal_oneoff_01";
pub const FOOTSTEP_RUN: &str = "Play_cine_footstep_runstone_normal_oneoff_01";
pub const FOOTSTEP_WALK: &str = "Play_cine_footstep_walkstone_normal_oneoff_01";
pub const ARMOR_FOLEY: &str = "play_movement_armorfoley";
pub const BLASTER_FIRE_FALLBACK: &str = "play_weapon_ranged_righthand_fire_normal";

/// All verified built-in combat and locomotion Wwise events, for startup
/// preloading or live bank verification.
pub const ALL_COMBAT_EVENTS: &[&str] = &[
    SABER_CLASH,
    SABER_LOCK_LOOP,
    SABER_DEFLECT_1,
    SABER_DEFLECT_2,
    SABER_IGNITE,
    SABER_EXTINGUISH,
    SABER_HUM_LOOP,
    SABER_ACTIVE_LOOP,
    SABER_SWING_RIGHT,
    SABER_SWING_LEFT,
    SABER_WHOOSH_RIGHT,
    SABER_WHOOSH_LEFT,
    SHIELD_ABSORB,
    DEFLECTION_CAST,
    CHOKE_CRUNCH,
    CHOKE_VOCAL,
    BODYFALL_STONE,
    BODYFALL_METAL,
    BODY_LAND,
    FOOTSTEP_RUN,
    FOOTSTEP_WALK,
    ARMOR_FOLEY,
];

/// A sound for a body that a lightsaber cuts apart.
#[derive(Debug, Clone, Copy)]
pub struct CutSound {
    pub event: &'static str,
    /// What each of its layers is loaded and played as. They sound together,
    /// and each is one of several takes.
    pub layers: &'static [&'static str],
    pub gain: f32,
}

/// The sounds of a cut, of which one is picked each time. The gains make them
/// about equally loud, from the mean volume of their takes.
pub const SABER_CUTS: [CutSound; 4] = [
    CutSound {
        event: "Play_damage_lightsaber_impale",
        layers: &["cut_impale"],
        gain: 0.75,
    },
    CutSound {
        event: "Play_damage_lightsaber_hugehit",
        layers: &["cut_hugehit_1", "cut_hugehit_2"],
        gain: 0.5,
    },
    CutSound {
        event: "Play_damage_lightsaber_criticalimpact",
        layers: &["cut_critical_1", "cut_critical_2"],
        gain: 1.0,
    },
    CutSound {
        event: "Play_abl_sw_gore_impact_01",
        layers: &["cut_gore_1", "cut_gore_2"],
        gain: 0.3,
    },
];

/// The layers of a lightsaber that touches a body with no hit sound of the
/// game's own: those of the critical impact in [`SABER_CUTS`], quieter.
pub const SABER_CONTACT: &[&str] = SABER_CUTS[2].layers;
pub const SABER_CONTACT_GAIN: f32 = 0.6;

/// The sound of a lightsaber that burns a wall or the floor. SWTOR has no
/// such effect, so this is OpenHero's choice: its clash of two blades, much
/// quieter than a block's.
pub const SABER_SCORCH: &str = SABER_CLASH;
pub const SABER_SCORCH_GAIN: f32 = 0.3;

/// The takes of every layer of [`SABER_CUTS`], by the layer's name.
pub fn cut_sounds(banks: &SoundBanks) -> Vec<(&'static str, Vec<SoundRef>)> {
    SABER_CUTS
        .iter()
        .flat_map(|cut| cut.layers.iter().copied().zip(banks.event(cut.event)))
        .collect()
}

/// Returns the Wwise event name and relative gain `(event, gain)` to play for
/// a discrete clip event from `anim_library.mph` (`am_humanoid.xml` `<events>`).
pub fn clip_event_sound(event_id: u32, weapon: Weapon) -> Option<(&'static str, f32)> {
    let is_blade = matches!(weapon, Weapon::Saber | Weapon::DualSaber | Weapon::Staff);
    let is_gun = matches!(
        weapon,
        Weapon::Pistol | Weapon::DualPistol | Weapon::Rifle | Weapon::Cannon
    );
    match event_id {
        aam::FS_LEFT_TOE_RUN | aam::FS_RIGHT_TOE_RUN => Some((FOOTSTEP_RUN, 0.25)),
        aam::FS_LEFT_TOE_WALK | aam::FS_RIGHT_TOE_WALK => Some((FOOTSTEP_WALK, 0.16)),
        aam::LAND => Some((BODY_LAND, 0.30)),
        aam::ARMOR_MOVEMENT_FOLEY | aam::SFX_ROLL => Some((ARMOR_FOLEY, 0.14)),
        aam::RIGHT_WEAPON_FIRE if is_gun => Some((BLASTER_FIRE_FALLBACK, 0.55)),
        aam::RIGHT_WEAPON_ON | aam::LEFT_WEAPON_ON if is_blade => Some((SABER_IGNITE, 0.75)),
        aam::RIGHT_WEAPON_OFF | aam::LEFT_WEAPON_OFF if is_blade => Some((SABER_EXTINGUISH, 0.70)),
        aam::RIGHT_WEAPON_SWING_START | aam::RIGHT_WEAPON_SLOW_SWING_START if is_blade => {
            Some((SABER_SWING_RIGHT, 0.55))
        }
        aam::LEFT_WEAPON_SWING_START | aam::LEFT_WEAPON_SLOW_SWING_START if is_blade => {
            Some((SABER_SWING_LEFT, 0.55))
        }
        aam::RIGHT_WEAPON_HANDLING_FOLEY
        | aam::LEFT_WEAPON_HANDLING_FOLEY
        | aam::SFX_WEAPON_MOVEMENT_FOLEY => Some((ARMOR_FOLEY, 0.22)),
        aam::SOUND_BODYFALL_TORSO | aam::SOUND_BODYFALL_HEAD_ARMS | aam::SOUND_BODYFALL_LEGS => {
            Some((BODYFALL_STONE, 0.65))
        }
        aam::SOUND_RIGHT_WEAPON_FALL | aam::SOUND_LEFT_WEAPON_FALL => Some((BODYFALL_METAL, 0.45)),
        aam::SOUND_CHOKE => Some((CHOKE_VOCAL, 0.75)),
        _ => None,
    }
}

/// Whether a clip's note is that of a body falling on the floor.
pub fn is_bodyfall(note: u32) -> bool {
    matches!(
        note,
        aam::SOUND_BODYFALL_TORSO | aam::SOUND_BODYFALL_HEAD_ARMS | aam::SOUND_BODYFALL_LEGS
    )
}

/// Surface material category used by Wwise footstep and bodyfall switch lookups.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum SurfaceMaterial {
    #[default]
    Stone,
    Dirt,
    Metal,
    Water,
    Wood,
    Snow,
    Sand,
    Grass,
}

impl SurfaceMaterial {
    /// Parses a material or terrain surface name into a [`SurfaceMaterial`].
    pub fn from_tag(tag: &str) -> Self {
        let low = tag.to_ascii_lowercase();
        if low.contains("metal")
            || low.contains("steel")
            || low.contains("grate")
            || low.contains("ship")
        {
            Self::Metal
        } else if low.contains("water")
            || low.contains("puddle")
            || low.contains("river")
            || low.contains("swamp")
        {
            Self::Water
        } else if low.contains("dirt")
            || low.contains("mud")
            || low.contains("soil")
            || low.contains("earth")
        {
            Self::Dirt
        } else if low.contains("snow") || low.contains("ice") {
            Self::Snow
        } else if low.contains("sand") || low.contains("dune") {
            Self::Sand
        } else if low.contains("grass") || low.contains("foliage") || low.contains("moss") {
            Self::Grass
        } else if low.contains("wood") || low.contains("plank") {
            Self::Wood
        } else {
            Self::Stone
        }
    }

    /// Lowercase Wwise switch name for this surface material.
    pub const fn switch_name(self) -> &'static str {
        match self {
            Self::Stone => "stone",
            Self::Dirt => "dirt",
            Self::Metal => "metal",
            Self::Water => "water",
            Self::Wood => "wood",
            Self::Snow => "snow",
            Self::Sand => "sand",
            Self::Grass => "grass",
        }
    }

    /// Wwise 32-bit FNV-1 switch ID for this surface material.
    pub fn wwise_switch_id(self) -> u32 {
        fnv1_32(self.switch_name())
    }
}

/// Resolves the Wwise footstep event, gain scale, and pitch scale for a surface
/// material switch. Uses verified stone footstep banks with material-tailored
/// gain and pitch offsets until per-material banks are present.
pub fn footstep_event_for_surface(
    running: bool,
    surface: SurfaceMaterial,
) -> (&'static str, f32, f32) {
    let base_event = if running { FOOTSTEP_RUN } else { FOOTSTEP_WALK };
    let base_gain = if running { 0.25 } else { 0.16 };
    match surface {
        SurfaceMaterial::Stone => (base_event, base_gain, 1.0),
        SurfaceMaterial::Metal => (base_event, base_gain * 1.15, 1.12),
        SurfaceMaterial::Dirt => (base_event, base_gain * 0.85, 0.90),
        SurfaceMaterial::Water => (base_event, base_gain * 1.10, 0.82),
        SurfaceMaterial::Wood => (base_event, base_gain * 0.95, 0.96),
        SurfaceMaterial::Snow => (base_event, base_gain * 0.72, 0.86),
        SurfaceMaterial::Sand => (base_event, base_gain * 0.78, 0.88),
        SurfaceMaterial::Grass => (base_event, base_gain * 0.75, 0.92),
    }
}

/// Resolves the Wwise bodyfall event for a surface material switch.
pub fn bodyfall_event_for_surface(surface: SurfaceMaterial) -> &'static str {
    match surface {
        SurfaceMaterial::Metal => BODYFALL_METAL,
        _ => BODYFALL_STONE,
    }
}

/// Standard Wwise RTPC, State, and Switch group identifiers for combat audio.
pub const RTPC_PLAYER_HEALTH: &str = "rtpc_player_health";
pub const RTPC_COMBAT_INTENSITY: &str = "rtpc_combat_intensity";
pub const STATE_GROUP_COMBAT: &str = "state_combat";
pub const STATE_COMBAT_IN: &str = "in_combat";
pub const STATE_COMBAT_OUT: &str = "out_of_combat";
pub const SWITCH_GROUP_SURFACE: &str = "switch_surface_material";

/// Runtime Wwise RTPC, State, and Switch parameter table driven by combat
/// simulation state (health ratio, combat engagement, and terrain surface).
#[derive(Debug, Clone, Default)]
pub struct CombatAudioState {
    pub rtpc_values: HashMap<u32, f32>,
    pub active_states: HashMap<u32, u32>,
    pub active_switches: HashMap<u32, u32>,
    pub surface: SurfaceMaterial,
    pub in_combat: bool,
    pub player_health_ratio: f32,
}

impl CombatAudioState {
    pub fn new() -> Self {
        let mut s = Self {
            rtpc_values: HashMap::new(),
            active_states: HashMap::new(),
            active_switches: HashMap::new(),
            surface: SurfaceMaterial::Stone,
            in_combat: false,
            player_health_ratio: 1.0,
        };
        s.update_combat_telemetry(1.0, false, 0, SurfaceMaterial::Stone);
        s
    }

    pub fn set_rtpc(&mut self, name: &str, value: f32) {
        self.rtpc_values.insert(fnv1_32(name), value);
    }

    pub fn get_rtpc(&self, name: &str) -> Option<f32> {
        self.rtpc_values.get(&fnv1_32(name)).copied()
    }

    pub fn set_state(&mut self, group: &str, state: &str) {
        self.active_states.insert(fnv1_32(group), fnv1_32(state));
    }

    pub fn get_state(&self, group: &str) -> Option<u32> {
        self.active_states.get(&fnv1_32(group)).copied()
    }

    pub fn set_switch(&mut self, group: &str, switch_val: &str) {
        self.active_switches
            .insert(fnv1_32(group), fnv1_32(switch_val));
    }

    pub fn get_switch(&self, group: &str) -> Option<u32> {
        self.active_switches.get(&fnv1_32(group)).copied()
    }

    /// Synchronizes standard Wwise RTPCs and State/Switch groups from live
    /// combat state.
    pub fn update_combat_telemetry(
        &mut self,
        health_ratio: f32,
        in_combat: bool,
        engaged_enemies: usize,
        surface: SurfaceMaterial,
    ) {
        let clamped_hp = health_ratio.clamp(0.0, 1.0);
        self.player_health_ratio = clamped_hp;
        self.in_combat = in_combat;
        self.surface = surface;
        self.set_rtpc(RTPC_PLAYER_HEALTH, clamped_hp * 100.0);
        let intensity = if !in_combat {
            0.0
        } else {
            ((engaged_enemies.max(1) as f32) * 25.0).min(100.0)
        };
        self.set_rtpc(RTPC_COMBAT_INTENSITY, intensity);
        self.set_state(
            STATE_GROUP_COMBAT,
            if in_combat {
                STATE_COMBAT_IN
            } else {
                STATE_COMBAT_OUT
            },
        );
        self.set_switch(SWITCH_GROUP_SURFACE, surface.switch_name());
    }

    /// Evaluates a Wwise volume RTPC curve (output in dB) into a linear gain
    /// multiplier using the active value of `curve.rtpc_id`.
    pub fn evaluate_rtpc_gain(&self, curve: &RtpcCurve) -> f32 {
        let Some(&x) = self.rtpc_values.get(&curve.rtpc_id) else {
            return 1.0;
        };
        let db = curve.evaluate(x).clamp(-48.0, 12.0);
        10.0f32.powf(db / 20.0)
    }
}

/// Result of an audio line-of-sight occlusion check between listener and source.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AudioOcclusion {
    pub occluded: bool,
    /// Normalized obstruction in `[0.0, 1.0]`.
    pub obstruction_factor: f32,
    /// Linear gain multiplier applied to the sound (`1.0` when clear).
    pub gain_scale: f32,
    /// Effective low-pass cutoff frequency in Hz (`20_000.0` when clear).
    pub lowpass_cutoff_hz: f32,
}

/// Computes audio occlusion attenuation when terrain or wall geometry blocks
/// the line of sight between the listener and an emitter.
pub fn compute_audio_occlusion(blocked: bool, distance: f32, max_distance: f32) -> AudioOcclusion {
    if !blocked {
        return AudioOcclusion {
            occluded: false,
            obstruction_factor: 0.0,
            gain_scale: 1.0,
            lowpass_cutoff_hz: 20_000.0,
        };
    }
    let dist_t = if max_distance > 1e-4 {
        (distance / max_distance).clamp(0.0, 1.0)
    } else {
        0.5
    };
    let obstruction_factor = (0.55 + 0.30 * dist_t).clamp(0.0, 0.90);
    let gain_scale = (1.0 - obstruction_factor * 0.72).clamp(0.22, 1.0);
    let lowpass_cutoff_hz = 20_000.0 * (1.0 - obstruction_factor) + 850.0 * obstruction_factor;
    AudioOcclusion {
        occluded: true,
        obstruction_factor,
        gain_scale,
        lowpass_cutoff_hz,
    }
}

/// Candidate `.acb` archive paths for a character combat voice set.
pub fn acb_paths_for_voice_set(lang: &str, voice_set: &str) -> Vec<String> {
    let trimmed = voice_set.trim();
    if trimmed.is_empty() {
        return Vec::new();
    }
    let clean = trimmed
        .trim_start_matches('/')
        .trim_end_matches(".acb")
        .to_ascii_lowercase();
    let lang_low = if lang.trim().is_empty() {
        "en-us".to_string()
    } else {
        lang.trim().to_ascii_lowercase()
    };
    let mut paths = vec![
        format!("/resources/{lang_low}/bnk2/{clean}.acb"),
        format!("/resources/en-us/bnk2/{clean}.acb"),
    ];
    if !clean.starts_with("voc_") {
        paths.push(format!("/resources/{lang_low}/bnk2/voc_{clean}.acb"));
    }
    paths.dedup();
    paths
}

/// Verified Wwise fallback event name when an actor's `.acb` voice bundle is
/// unavailable for a combat bark category.
pub fn fallback_combat_bark_event(kind: CombatBarkKind) -> &'static str {
    match kind {
        CombatBarkKind::Aggro => "Play_voc_AttackAggro",
        CombatBarkKind::Taunt => "Play_voc_TauntReaction",
        CombatBarkKind::CriticalHit | CombatBarkKind::Victory => "Play_voc_AttackSuccess",
        CombatBarkKind::LowHealth => "Play_voc_PainNormal",
        CombatBarkKind::Defeat => "Play_voc_DeathMedium",
        CombatBarkKind::Pain => "Play_voc_PainLight",
        CombatBarkKind::Attack => "Play_voc_AttackNormal",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fmt_swtor::wwise::{CurveShape, RtpcCurvePoint};

    #[test]
    fn maps_clip_events() {
        assert_eq!(
            clip_event_sound(aam::FS_LEFT_TOE_RUN, Weapon::Saber),
            Some((FOOTSTEP_RUN, 0.25))
        );
        assert_eq!(
            clip_event_sound(aam::RIGHT_WEAPON_ON, Weapon::Saber),
            Some((SABER_IGNITE, 0.75))
        );
        assert_eq!(clip_event_sound(aam::RIGHT_WEAPON_ON, Weapon::Rifle), None);
        assert_eq!(
            clip_event_sound(aam::SOUND_BODYFALL_TORSO, Weapon::Rifle),
            Some((BODYFALL_STONE, 0.65))
        );
    }

    #[test]
    fn wwise_rtpc_state_switches_and_occlusion_work() {
        let mut state = CombatAudioState::new();
        assert_eq!(
            state.get_state(STATE_GROUP_COMBAT),
            Some(fnv1_32(STATE_COMBAT_OUT))
        );

        state.update_combat_telemetry(0.25, true, 3, SurfaceMaterial::Metal);
        assert_eq!(
            state.get_state(STATE_GROUP_COMBAT),
            Some(fnv1_32(STATE_COMBAT_IN))
        );
        assert_eq!(
            state.get_switch(SWITCH_GROUP_SURFACE),
            Some(SurfaceMaterial::Metal.wwise_switch_id())
        );
        assert_eq!(state.get_rtpc(RTPC_PLAYER_HEALTH), Some(25.0));
        assert_eq!(state.get_rtpc(RTPC_COMBAT_INTENSITY), Some(75.0));

        // RTPC volume curve boosts low-health heartbeat/urgency or ducks audio.
        let curve = RtpcCurve {
            rtpc_id: fnv1_32(RTPC_PLAYER_HEALTH),
            param_id: 0,
            points: vec![
                RtpcCurvePoint {
                    x: 0.0,
                    y: -6.0,
                    shape: CurveShape::Linear,
                },
                RtpcCurvePoint {
                    x: 100.0,
                    y: 0.0,
                    shape: CurveShape::Linear,
                },
            ],
        };
        let gain = state.evaluate_rtpc_gain(&curve);
        // At 25% health -> -4.5 dB -> ~0.595 linear gain.
        assert!((gain - 10.0f32.powf(-4.5 / 20.0)).abs() < 1e-3);

        // Surface switch lookup.
        assert_eq!(
            SurfaceMaterial::from_tag("ship_metal_grate"),
            SurfaceMaterial::Metal
        );
        assert_eq!(
            SurfaceMaterial::from_tag("korriban_dirt_road"),
            SurfaceMaterial::Dirt
        );
        assert_eq!(
            SurfaceMaterial::from_tag("swamp_water"),
            SurfaceMaterial::Water
        );
        assert_eq!(
            bodyfall_event_for_surface(SurfaceMaterial::Metal),
            BODYFALL_METAL
        );
        let (_, metal_gain, metal_pitch) = footstep_event_for_surface(true, SurfaceMaterial::Metal);
        let (_, dirt_gain, dirt_pitch) = footstep_event_for_surface(true, SurfaceMaterial::Dirt);
        assert!(metal_gain > dirt_gain);
        assert!(metal_pitch > dirt_pitch);

        // Audio occlusion.
        let clear = compute_audio_occlusion(false, 10.0, 40.0);
        assert!(!clear.occluded);
        assert_eq!(clear.gain_scale, 1.0);
        let blocked = compute_audio_occlusion(true, 20.0, 40.0);
        assert!(blocked.occluded);
        assert!(blocked.gain_scale < 0.65 && blocked.gain_scale > 0.2);
        assert!(blocked.lowpass_cutoff_hz < 10_000.0);
    }

    #[test]
    fn combat_bark_paths_and_fallbacks_resolve() {
        let paths = acb_paths_for_voice_set("en-us", "sith_warrior_m");
        assert!(
            paths
                .iter()
                .any(|p| p == "/resources/en-us/bnk2/sith_warrior_m.acb")
        );
        assert!(
            paths
                .iter()
                .any(|p| p == "/resources/en-us/bnk2/voc_sith_warrior_m.acb")
        );
        assert_eq!(
            fallback_combat_bark_event(CombatBarkKind::Aggro),
            "Play_voc_AttackAggro"
        );
        assert_eq!(
            fallback_combat_bark_event(CombatBarkKind::Defeat),
            "Play_voc_DeathMedium"
        );
    }
}
