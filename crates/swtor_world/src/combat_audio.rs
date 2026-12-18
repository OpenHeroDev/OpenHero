//! Verified Wwise combat and locomotion sound event mappings.
//!
//! Every Wwise event name listed here has been verified directly against
//! `swtor_main_bnk_audiodata_1.tor` in the live SWTOR install.

use fmt_swtor::aam;

use crate::clipset::Weapon;

/// Verified Wwise event names from SWTOR's logic sound banks.
pub const SABER_CLASH: &str = "Play_damage_lightsaber_clash";
pub const SABER_LOCK_LOOP: &str = "Play_cine_weapon_saber_clashloop";
pub const SABER_DEFLECT_1: &str = "Play_impact_saberdeflect_layer1";
pub const SABER_DEFLECT_2: &str = "Play_impact_saberdeflect_layer2";
pub const SABER_IGNITE: &str = "Play_cine_lightsaberactivate_normal_oneoff_01";
pub const SABER_EXTINGUISH: &str = "Play_cine_lightsaberdeactivate_normal_oneoff_01";
pub const SABER_HUM_LOOP: &str = "Play_cine_lightsaberhum_normal_loop_01";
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

/// Returns the Wwise event name and relative gain `(event, gain)` to play for
/// a discrete clip event from `anim_library.mph` (`am_humanoid.xml` `<events>`).
pub fn clip_event_sound(event_id: u32, weapon: Weapon) -> Option<(&'static str, f32)> {
    let is_blade = matches!(weapon, Weapon::Saber | Weapon::DualSaber | Weapon::Staff);
    match event_id {
        aam::FS_LEFT_TOE_RUN | aam::FS_RIGHT_TOE_RUN => Some((FOOTSTEP_RUN, 0.25)),
        aam::FS_LEFT_TOE_WALK | aam::FS_RIGHT_TOE_WALK => Some((FOOTSTEP_WALK, 0.16)),
        aam::LAND => Some((BODY_LAND, 0.30)),
        aam::ARMOR_MOVEMENT_FOLEY | aam::SFX_ROLL => Some((ARMOR_FOLEY, 0.14)),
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

#[cfg(test)]
mod tests {
    use super::*;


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
}
