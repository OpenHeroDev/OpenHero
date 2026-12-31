//! The Preferences window's Graphics page: applies each option the window
//! sends back.
//!
//! The window sends `cmdOptionPreChangeCallback` on every control change and
//! `cmdSetOptionValue` on Apply, and it echoes every value the host pushes
//! with `refreshOption`. So each handler first checks whether the value
//! differs from the one OpenHero already has, and changes nothing when it
//! does not. Only a real change by hand turns the quality preset to Custom,
//! and an echo never starts another refresh.

use bevy::prelude::*;
use input::options::{self as o, Gameplay};
use viewer::display::{Display, DisplayMode};

/// The option ids this module handles.
const IDS: [&str; 44] = [
    "openhero_graphics_preset",
    "openhero_window_mode",
    "openhero_resolution",
    "openhero_vsync",
    "openhero_frame_limit",
    "openhero_gamma",
    "openhero_anti_aliasing",
    "openhero_anisotropy",
    "openhero_shadow_quality",
    "openhero_shadow_map_size",
    "openhero_shadow_cascades",
    "openhero_shadow_distance",
    "openhero_bloom",
    "openhero_view_distance",
    "openhero_prop_detail",
    "openhero_ground_clutter",
    "openhero_grass_quality",
    "openhero_grass_distance",
    "openhero_saber_marks",
    "openhero_blaster_marks",
    "openhero_saber_smear",
    "openhero_round_sabers",
    "openhero_hide_open_phase_walls",
    "openhero_dismemberment",
    "openhero_dismemberment_rate",
    "openhero_decapitation",
    "openhero_animated_deaths",
    "openhero_colorblind",
    "openhero_upscaler",
    "openhero_upscale_quality",
    "openhero_upscale_sharpness",
    "openhero_dynamic_resolution",
    "openhero_dynamic_resolution_fps",
    "openhero_ambient_occlusion",
    "openhero_smooth_shadows",
    "openhero_minspec_shaders",
    "openhero_npc_cloth_simulation",
    "openhero_conversation_cloth_simulation",
    "openhero_conversation_depth_of_field",
    "openhero_bending_grass",
    "openhero_cuttable_grass",
    "openhero_shoreline_foam",
    "openhero_more_effect_lights",
    "openhero_bolt_lights",
];

pub(super) fn is_graphics_option(id: &str) -> bool {
    IDS.contains(&id)
}

fn truthy(val: &str) -> bool {
    val == "true" || val == "1"
}

fn number(val: &str) -> Option<f32> {
    val.trim().parse::<f32>().ok().filter(|v| v.is_finite())
}

/// Applies one Graphics option. Play settings are saved to `gameplay.txt`
/// and window settings to `display.txt`, each only when something changed.
pub(super) fn apply(game: &mut crate::Game, display: &mut ResMut<Display>, id: &str, val: &str) {
    let before = game.menu.gameplay;
    match id {
        "openhero_window_mode"
        | "openhero_resolution"
        | "openhero_vsync"
        | "openhero_frame_limit" => {
            apply_display(display, id, val);
            return;
        }
        _ => apply_play(&mut game.menu.gameplay, id, val),
    }
    if game.menu.gameplay != before {
        crate::config::save_gameplay(game);
    }
}

fn apply_display(display: &mut ResMut<Display>, id: &str, val: &str) {
    // Read through `Deref` first, so an echo does not mark the display
    // changed (that would set the window mode again).
    let mut next: Display = (**display).clone();
    match id {
        "openhero_window_mode" => {
            next.mode = match val {
                "Fullscreen (Windowed)" => DisplayMode::Borderless,
                "Fullscreen" => DisplayMode::Fullscreen,
                "Windowed" => DisplayMode::Window,
                _ => next.mode,
            };
        }
        "openhero_resolution" => {
            if let Some(size) = viewer::display::size_named(val) {
                next.size = Some(size);
            }
        }
        "openhero_vsync" => next.vsync = truthy(val),
        "openhero_frame_limit" => {
            if let Some(v) = number(val) {
                let limit = (v.round() as u32).min(240);
                next.frame_limit = (limit > 0).then_some(limit);
            }
        }
        _ => {}
    }
    if next != **display {
        next.save();
        **display = next;
    }
}

fn apply_play(gp: &mut Gameplay, id: &str, val: &str) {
    if id == "openhero_graphics_preset" {
        if let Some(i) = o::index_of(&o::GRAPHICS_PRESETS, val)
            && i != gp.graphics.preset
        {
            gp.apply_graphics_preset(i);
        }
        return;
    }
    let original = *gp;
    // Gamma, the lightsaber options, the blaster marks, smooth shadow edges,
    // open phase walls, dismemberment, the colour-blind filter, the upscaler
    // options, the dynamic resolution options, bending grass, cuttable grass,
    // shoreline foam, more effect lights and blaster bolt lights are not part of any preset.
    let preset_owned = !matches!(
        id,
        "openhero_gamma"
            | "openhero_saber_marks"
            | "openhero_blaster_marks"
            | "openhero_saber_smear"
            | "openhero_round_sabers"
            | "openhero_smooth_shadows"
            | "openhero_hide_open_phase_walls"
            | "openhero_dismemberment"
            | "openhero_dismemberment_rate"
            | "openhero_decapitation"
            | "openhero_animated_deaths"
            | "openhero_colorblind"
            | "openhero_upscaler"
            | "openhero_upscale_quality"
            | "openhero_upscale_sharpness"
            | "openhero_dynamic_resolution"
            | "openhero_dynamic_resolution_fps"
            | "openhero_npc_cloth_simulation"
            | "openhero_conversation_cloth_simulation"
            | "openhero_conversation_depth_of_field"
            | "openhero_bending_grass"
            | "openhero_cuttable_grass"
            | "openhero_shoreline_foam"
            | "openhero_more_effect_lights"
            | "openhero_bolt_lights"
    );
    let g = &mut gp.graphics;
    match id {
        "openhero_upscaler" => {
            if let Some(i) = o::index_of(&o::UPSCALERS, val) {
                g.upscaler = i;
            }
        }
        "openhero_upscale_quality" => {
            if let Some(i) = o::index_of(&o::UPSCALE_QUALITY.map(|(n, _)| n), val) {
                g.upscale_quality = i;
            }
        }
        "openhero_upscale_sharpness" => {
            if let Some(v) = number(val) {
                g.upscale_sharpness = v.clamp(0.0, 1.0);
            }
        }
        "openhero_dynamic_resolution" => g.dynamic_resolution = truthy(val),
        "openhero_dynamic_resolution_fps" => {
            if let Some(v) = number(val) {
                g.dynamic_resolution_fps = o::snap_dynamic_resolution_fps(v);
            }
        }
        "openhero_gamma" => {
            if let Some(v) = number(val) {
                g.gamma = v.clamp(o::GAMMA_MIN, o::GAMMA_MAX);
            }
        }
        "openhero_colorblind" => {
            if let Some(i) = o::index_of(&o::COLORBLIND, val) {
                g.colorblind = i;
            }
        }
        "openhero_anti_aliasing" => {
            if let Some(i) = o::index_of(&o::ANTI_ALIASING, val) {
                g.anti_aliasing = i;
            }
        }
        "openhero_anisotropy" => {
            if let Some(i) = o::index_of(&o::ANISOTROPY.map(|(n, _)| n), val) {
                g.anisotropy = i;
            }
        }
        "openhero_shadow_quality" => {
            if val.eq_ignore_ascii_case("off") {
                g.shadows = false;
            } else if let Some(i) = o::SHADOW_QUALITY
                .iter()
                .position(|p| p.name.eq_ignore_ascii_case(val) || p.key.eq_ignore_ascii_case(val))
            {
                g.shadows = true;
                // Only a different quality resets the map options; turning
                // shadows back on at the same quality keeps them.
                if i != original.shadow_quality {
                    gp.set_shadow_quality(i);
                }
            }
        }
        "openhero_shadow_map_size" => {
            if let Ok(v) = val.trim().parse::<usize>()
                && o::SHADOW_MAP_SIZES.contains(&v)
            {
                g.shadow_map_size = v;
            }
        }
        "openhero_shadow_cascades" => {
            if let Some(v) = number(val) {
                g.shadow_cascades = (v.round() as usize).clamp(1, o::MAX_SHADOW_CASCADES);
            }
        }
        "openhero_shadow_distance" => {
            if let Some(v) = number(val) {
                gp.shadow_distance =
                    (v.round() as u32).clamp(o::SHADOW_DISTANCE_MIN, o::SHADOW_DISTANCE_MAX);
            }
        }
        "openhero_bloom" => g.bloom = truthy(val),
        "openhero_view_distance" => {
            if let Some(i) = o::index_of(&o::VIEW_DISTANCE.map(|(n, _)| n), val) {
                g.view_distance = i;
            }
        }
        // `occlude` reads the level from the menu.
        "openhero_prop_detail" => {
            if let Some(i) = o::PROP_DETAIL.iter().position(|(_, name, _)| *name == val) {
                gp.prop_detail = i;
            }
        }
        "openhero_saber_marks" => g.saber_marks = truthy(val),
        "openhero_blaster_marks" => g.blaster_marks = truthy(val),
        "openhero_saber_smear" => g.saber_smear = truthy(val),
        "openhero_round_sabers" => g.round_sabers = truthy(val),
        "openhero_hide_open_phase_walls" => g.hide_open_phase_walls = truthy(val),
        "openhero_dismemberment" => g.dismemberment = truthy(val),
        "openhero_animated_deaths" => g.animated_deaths = truthy(val),
        "openhero_decapitation" => g.decapitation = truthy(val),
        "openhero_dismemberment_rate" => {
            if let Some(v) = number(val) {
                g.dismemberment_rate =
                    (v.round() as u32).clamp(o::DISMEMBERMENT_RATE_MIN, o::DISMEMBERMENT_RATE_MAX);
            }
        }
        "openhero_ground_clutter" => g.ground_clutter = truthy(val),
        "openhero_grass_quality" => {
            if let Some(i) = o::index_of(&o::GRASS_QUALITY.map(|(n, _)| n), val) {
                g.grass_quality = i;
            }
        }
        "openhero_grass_distance" => {
            if let Some(v) = number(val) {
                g.grass_distance =
                    (v.round() as u32).clamp(o::GRASS_DISTANCE_MIN, o::GRASS_DISTANCE_MAX);
            }
        }
        "openhero_ambient_occlusion" => g.ambient_occlusion = truthy(val),
        "openhero_smooth_shadows" => g.smooth_shadows = truthy(val),
        "openhero_minspec_shaders" => g.minspec_shaders = truthy(val),
        "openhero_npc_cloth_simulation" => g.npc_cloth_simulation = truthy(val),
        "openhero_conversation_cloth_simulation" => g.conversation_cloth_simulation = truthy(val),
        "openhero_conversation_depth_of_field" => g.conversation_depth_of_field = truthy(val),
        "openhero_bending_grass" => g.bending_grass = truthy(val),
        "openhero_cuttable_grass" => g.cuttable_grass = truthy(val),
        "openhero_shoreline_foam" => g.shoreline_foam = truthy(val),
        "openhero_more_effect_lights" => g.more_effect_lights = truthy(val),
        "openhero_bolt_lights" => g.bolt_lights = truthy(val),
        _ => {}
    }
    if preset_owned && *gp != original {
        gp.graphics_customised();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn echoed_values_do_not_turn_the_preset_custom() {
        let mut gp = Gameplay::default();
        gp.apply_graphics_preset(4);
        let ultra = gp;
        // The window echoes every value the preset pushed.
        apply_play(&mut gp, "openhero_anti_aliasing", "Ultra");
        apply_play(&mut gp, "openhero_shadow_quality", "High");
        apply_play(&mut gp, "openhero_shadow_map_size", "4096");
        apply_play(&mut gp, "openhero_shadow_distance", "260");
        apply_play(&mut gp, "openhero_prop_detail", "Ultra");
        apply_play(&mut gp, "openhero_graphics_preset", "Ultra");
        assert_eq!(gp, ultra);
        assert_eq!(gp.graphics.preset_name(), "Ultra");
    }

    #[test]
    fn a_real_change_turns_the_preset_custom() {
        let mut gp = Gameplay::default();
        apply_play(&mut gp, "openhero_bloom", "false");
        assert!(!gp.graphics.bloom);
        assert_eq!(gp.graphics.preset_name(), "Custom");
        // Gamma is not part of a preset.
        let mut gp = Gameplay::default();
        apply_play(&mut gp, "openhero_gamma", "1.2");
        assert_eq!(gp.graphics.preset_name(), "High");
        // Nor are the lightsaber marks and the blaster marks.
        let mut gp = Gameplay::default();
        apply_play(&mut gp, "openhero_saber_marks", "false");
        assert!(!gp.graphics.saber_marks);
        assert!(gp.graphics.blaster_marks);
        apply_play(&mut gp, "openhero_blaster_marks", "false");
        assert!(!gp.graphics.blaster_marks);
        apply_play(&mut gp, "openhero_dismemberment", "true");
        assert!(gp.graphics.dismemberment);
        apply_play(&mut gp, "openhero_saber_smear", "true");
        assert!(gp.graphics.saber_smear);
        apply_play(&mut gp, "openhero_round_sabers", "false");
        assert!(!gp.graphics.round_sabers);
        apply_play(&mut gp, "openhero_hide_open_phase_walls", "true");
        assert!(gp.graphics.hide_open_phase_walls);
        apply_play(&mut gp, "openhero_decapitation", "false");
        assert!(!gp.graphics.decapitation);
        apply_play(&mut gp, "openhero_animated_deaths", "false");
        assert!(!gp.graphics.animated_deaths);
        apply_play(&mut gp, "openhero_dismemberment_rate", "75");
        assert_eq!(gp.graphics.dismemberment_rate, 75);
        assert_eq!(gp.graphics.preset_name(), "High");
        // Nor are the upscaler options.
        let mut gp = Gameplay::default();
        apply_play(&mut gp, "openhero_upscaler", "DLSS");
        apply_play(&mut gp, "openhero_upscale_quality", "Performance");
        apply_play(&mut gp, "openhero_upscale_sharpness", "0.8");
        assert_eq!(gp.graphics.upscaler, o::UPSCALER_DLSS);
        assert_eq!(gp.graphics.upscale_quality_name(), "Performance");
        assert!((gp.graphics.upscale_sharpness - 0.8).abs() < 1e-6);
        assert_eq!(gp.graphics.preset_name(), "High");
    }

    #[test]
    fn dynamic_resolution_applies_and_keeps_the_preset() {
        assert!(is_graphics_option("openhero_dynamic_resolution"));
        assert!(is_graphics_option("openhero_dynamic_resolution_fps"));
        let mut gp = Gameplay::default();
        apply_play(&mut gp, "openhero_upscaler", "FSR 1.0");
        apply_play(&mut gp, "openhero_dynamic_resolution", "true");
        assert!(gp.graphics.dynamic_resolution_active());
        for (sent, stored) in [("60", 60), ("5", 0), ("15", 20), ("500", 240), ("0", 0)] {
            apply_play(&mut gp, "openhero_dynamic_resolution_fps", sent);
            assert_eq!(gp.graphics.dynamic_resolution_fps, stored, "{sent}");
        }
        // A value that is not a number changes nothing.
        apply_play(&mut gp, "openhero_dynamic_resolution_fps", "144");
        apply_play(&mut gp, "openhero_dynamic_resolution_fps", "NaN");
        assert_eq!(gp.graphics.dynamic_resolution_fps(), Some(144));
        assert_eq!(gp.graphics.preset_name(), "High");
        // Choosing a preset leaves both settings alone.
        apply_play(&mut gp, "openhero_graphics_preset", "Low");
        assert!(gp.graphics.dynamic_resolution);
        assert_eq!(gp.graphics.dynamic_resolution_fps, 144);
    }

    #[test]
    fn the_shader_switch_belongs_to_the_preset_and_the_cloth_switches_do_not() {
        let mut gp = Gameplay::default();
        apply_play(&mut gp, "openhero_npc_cloth_simulation", "false");
        apply_play(&mut gp, "openhero_conversation_cloth_simulation", "false");
        assert!(!gp.graphics.npc_cloth_simulation);
        assert!(!gp.graphics.conversation_cloth_simulation);
        apply_play(&mut gp, "openhero_conversation_depth_of_field", "false");
        assert!(!gp.graphics.conversation_depth_of_field);
        assert_eq!(gp.graphics.preset_name(), "High");
        apply_play(&mut gp, "openhero_ambient_occlusion", "false");
        assert!(!gp.graphics.ambient_occlusion);
        assert_eq!(gp.graphics.preset_name(), "Custom");
        apply_play(&mut gp, "openhero_graphics_preset", "High");
        assert!(gp.graphics.ambient_occlusion);
        apply_play(&mut gp, "openhero_minspec_shaders", "true");
        assert!(gp.graphics.minspec_shaders);
        assert_eq!(gp.graphics.preset_name(), "Custom");
        // Turning the switch off under Low must leave Low, which forces it on.
        apply_play(&mut gp, "openhero_graphics_preset", "Low");
        apply_play(&mut gp, "openhero_minspec_shaders", "false");
        assert!(!gp.graphics.minspec_shaders);
        assert_eq!(gp.graphics.preset_name(), "Custom");
    }

    #[test]
    fn the_five_enhancements_apply_and_keep_the_preset() {
        let all = |gp: &Gameplay| {
            let g = gp.graphics;
            [
                g.bending_grass,
                g.cuttable_grass,
                g.shoreline_foam,
                g.more_effect_lights,
                g.bolt_lights,
            ]
        };
        let mut gp = Gameplay::default();
        for (at, id) in [
            "openhero_bending_grass",
            "openhero_cuttable_grass",
            "openhero_shoreline_foam",
            "openhero_more_effect_lights",
            "openhero_bolt_lights",
        ]
        .into_iter()
        .enumerate()
        {
            assert!(is_graphics_option(id), "{id}");
            let mut want = [false; 5];
            want[at] = true;
            apply_play(&mut gp, id, "true");
            assert_eq!(all(&gp), want, "{id}");
            assert_eq!(gp.graphics.preset_name(), "High", "{id}");
            apply_play(&mut gp, id, "false");
            assert_eq!(gp, Gameplay::default(), "{id}");
        }
        // Choosing a preset leaves the options alone.
        apply_play(&mut gp, "openhero_bending_grass", "true");
        apply_play(&mut gp, "openhero_bolt_lights", "true");
        for preset in ["Low", "Ultra", "High"] {
            apply_play(&mut gp, "openhero_graphics_preset", preset);
            assert_eq!(all(&gp), [true, false, false, false, true], "{preset}");
            assert_eq!(gp.graphics.preset_name(), preset);
        }
    }

    #[test]
    fn shadow_quality_off_and_back_keeps_the_map_options() {
        let mut gp = Gameplay::default();
        apply_play(&mut gp, "openhero_shadow_map_size", "4096");
        apply_play(&mut gp, "openhero_shadow_quality", "Off");
        assert!(!gp.graphics.shadows);
        apply_play(&mut gp, "openhero_shadow_quality", "Medium");
        assert!(gp.graphics.shadows);
        assert_eq!(gp.graphics.shadow_map_size, 4096);
        apply_play(&mut gp, "openhero_shadow_quality", "High");
        assert_eq!(gp.shadow_quality, 2);
        assert_eq!(gp.graphics.shadow_map_size, 2048);
    }
}
