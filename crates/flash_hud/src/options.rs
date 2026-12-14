//! OpenHero options mirrored into SWTOR's Preferences window and GUI profile XML helpers.

use crate::Value;
use crate::game::{self, GameData};

/// Live OpenHero option values mirrored into SWTOR's `PreferencesWindow`
/// `OpenHero` tab.
#[derive(Debug, Clone, PartialEq)]
pub struct OpenHeroOptions {
    pub hud_layout: String,
    pub hud_scale: f64,
    pub combat_style: String,
    pub loadouts: Vec<String>,
    pub loadout: String,
    pub disciplines: Vec<String>,
    pub discipline: String,
    pub player_models: Vec<String>,
    pub player_model: String,
    pub god_mode: bool,
    pub autoplay: bool,
    pub cloth_physics: bool,
    pub sim_pop: bool,
    pub bevy_char_sheet: bool,
    /// The prop detail level's name, such as "High".
    pub prop_detail: String,
    /// The shadow quality preset's name, such as "Medium".
    pub shadow_quality: String,
    /// Directional shadow draw distance in metres (`40.0` to `260.0`).
    pub shadow_distance: f64,
    pub mouse_speed: f64,
    pub stick_speed: f64,
    pub dead_zone: f64,
    pub invert_y: bool,
    pub subtitles_above: bool,
    pub subtitle_scale: f64,
    pub subtitle_bg: f64,
    pub speaker_colour: String,
    pub cnv_sharpen: bool,
    pub char_upscale: bool,
    pub skin_normal_strength: String,
}

impl Default for OpenHeroOptions {
    fn default() -> Self {
        Self {
            hud_layout: String::new(),
            hud_scale: 1.0,
            combat_style: "Classic".to_string(),
            loadouts: Vec::new(),
            loadout: "Jedi Knight".to_string(),
            disciplines: Vec::new(),
            discipline: String::new(),
            player_models: Vec::new(),
            player_model: String::new(),
            god_mode: false,
            autoplay: false,
            cloth_physics: true,
            sim_pop: false,
            bevy_char_sheet: false,
            prop_detail: "High".to_string(),
            shadow_quality: "Medium".to_string(),
            shadow_distance: 140.0,
            mouse_speed: 1.0,
            stick_speed: 2.5,
            dead_zone: 0.15,
            invert_y: false,
            subtitles_above: true,
            subtitle_scale: 1.0,
            subtitle_bg: 0.0,
            speaker_colour: "gold".to_string(),
            cnv_sharpen: false,
            char_upscale: false,
            skin_normal_strength: "Off".to_string(),
        }
    }
}

/// Builds the flat option stream for `PreferencesWindow.parseOptionData`,
/// injecting an `OpenHero` tab with our testing controls.
pub(crate) fn option_description_data(game: &GameData, opts: &OpenHeroOptions) -> Value {
    option_description_data_with_root(game.install_root().as_deref(), opts)
}

pub(crate) fn option_description_data_with_root(
    install_root: Option<&std::path::Path>,
    opts: &OpenHeroOptions,
) -> Value {
    let mut layouts = vec!["Default".to_string()];
    let mut active_layout = "Default".to_string();
    if let Some(root) = install_root {
        let (profiles, current) = game::discover_profiles(root);
        for p in &profiles {
            layouts.push(p.name.clone());
        }
        if !opts.hud_layout.is_empty() && layouts.iter().any(|n| n == &opts.hud_layout) {
            active_layout = opts.hud_layout.clone();
        } else if let Some(cur) = current
            && layouts.iter().any(|n| n == &cur)
        {
            active_layout = cur;
        }
    }

    let mut out: Vec<Value> = vec![Value::Number(0.0)];
    let mut count = 0usize;
    let push_common = |out: &mut Vec<Value>,
                       count: &mut usize,
                       kind: f64,
                       page: &str,
                       id: &str,
                       name: &str,
                       tip: &str| {
        *count += 1;
        out.push(Value::Number(kind));
        out.push(Value::String(id.to_string()));
        out.push(Value::String(name.to_string()));
        out.push(Value::String(page.to_string()));
        out.push(Value::String("OpenHero".to_string()));
        out.push(Value::String(tip.to_string()));
        out.push(Value::String(name.to_string()));
        out.push(Value::Null);
        out.push(Value::Null);
        out.push(Value::Bool(true));
        out.push(Value::Bool(true));
        out.push(Value::Number(0.0));
    };
    let push_bool = |out: &mut Vec<Value>,
                     count: &mut usize,
                     page: &str,
                     id: &str,
                     name: &str,
                     tip: &str,
                     default_val: bool,
                     current_val: bool| {
        push_common(out, count, 1.0, page, id, name, tip);
        out.push(Value::Bool(default_val));
        out.push(Value::Bool(current_val));
        out.push(Value::Bool(current_val));
    };
    let push_float = |out: &mut Vec<Value>,
                      count: &mut usize,
                      page: &str,
                      id: &str,
                      name: &str,
                      tip: &str,
                      default_val: f64,
                      current_val: f64,
                      min_val: f64,
                      max_val: f64,
                      step: f64| {
        push_common(out, count, 2.0, page, id, name, tip);
        out.push(Value::Number(default_val));
        out.push(Value::Number(current_val));
        out.push(Value::Number(current_val));
        out.push(Value::Number(min_val));
        out.push(Value::Number(max_val));
        out.push(Value::Number(step));
    };
    let push_enum = |out: &mut Vec<Value>,
                     count: &mut usize,
                     page: &str,
                     id: &str,
                     name: &str,
                     tip: &str,
                     default_val: &str,
                     current_val: &str,
                     items: &[&str]| {
        push_common(out, count, 4.0, page, id, name, tip);
        out.push(Value::String(default_val.to_string()));
        out.push(Value::String(current_val.to_string()));
        out.push(Value::String(current_val.to_string()));
        out.push(Value::Number(items.len() as f64));
        for item in items {
            out.push(Value::String((*item).to_string()));
        }
    };

    // Testing page
    let layout_refs: Vec<&str> = layouts.iter().map(String::as_str).collect();
    push_enum(
        &mut out,
        &mut count,
        "Testing",
        "openhero_hud_layout",
        "HUD Layout",
        "Switch between Default and your saved SWTOR GUIProfiles XMLs.",
        "Default",
        &active_layout,
        &layout_refs,
    );
    push_float(
        &mut out,
        &mut count,
        "Testing",
        "openhero_hud_scale",
        "HUD Scale",
        "GlobalScale for the SWTOR HUD (0.50 to 1.50).",
        1.0,
        opts.hud_scale.clamp(0.5, 1.5),
        0.5,
        1.5,
        0.05,
    );
    push_enum(
        &mut out,
        &mut count,
        "Testing",
        "openhero_combat_style",
        "Combat Style",
        "Classic SWTOR combat or opt-in Action style.",
        "Classic",
        &opts.combat_style,
        &["Classic", "Action"],
    );
    let default_loadouts = [
        "Jedi Knight",
        "Trooper",
        "Sith Warrior",
        "Bounty Hunter",
        "Jedi Consular",
        "Smuggler",
        "Sith Inquisitor",
        "Imperial Agent",
    ];
    let loadout_refs: Vec<&str> = if opts.loadouts.is_empty() {
        default_loadouts.to_vec()
    } else {
        opts.loadouts.iter().map(String::as_str).collect()
    };
    let default_loadout = loadout_refs.first().copied().unwrap_or("Jedi Knight");
    let cur_loadout = if loadout_refs.iter().any(|l| *l == opts.loadout) {
        opts.loadout.as_str()
    } else {
        default_loadout
    };
    push_enum(
        &mut out,
        &mut count,
        "Testing",
        "openhero_loadout",
        "Class Loadout",
        "Switch the player's class weapon and ability bar.",
        default_loadout,
        cur_loadout,
        &loadout_refs,
    );
    if !opts.disciplines.is_empty() {
        let disc_refs: Vec<&str> = opts.disciplines.iter().map(String::as_str).collect();
        let cur_disc = if opts.disciplines.iter().any(|d| d == &opts.discipline) {
            opts.discipline.as_str()
        } else {
            disc_refs[0]
        };
        push_enum(
            &mut out,
            &mut count,
            "Testing",
            "openhero_discipline",
            "Discipline",
            "Switch the player's discipline and advanced class.",
            disc_refs[0],
            cur_disc,
            &disc_refs,
        );
    }
    if !opts.player_models.is_empty() {
        let model_refs: Vec<&str> = opts.player_models.iter().map(String::as_str).collect();
        let cur_model = if opts.player_models.iter().any(|m| m == &opts.player_model) {
            opts.player_model.as_str()
        } else {
            model_refs[0]
        };
        push_enum(
            &mut out,
            &mut count,
            "Testing",
            "openhero_player_model",
            "Player Model",
            "Switch the player character body model.",
            model_refs[0],
            cur_model,
            &model_refs,
        );
    }
    push_bool(
        &mut out,
        &mut count,
        "Testing",
        "openhero_god_mode",
        "God Mode",
        "Player takes no damage in combat.",
        false,
        opts.god_mode,
    );
    push_bool(
        &mut out,
        &mut count,
        "Testing",
        "openhero_autoplay",
        "Autoplay",
        "Simple AI fights on the player's behalf.",
        false,
        opts.autoplay,
    );
    push_bool(
        &mut out,
        &mut count,
        "Testing",
        "openhero_cloth_physics",
        "Hair and Cloth Physics",
        "Move hair, skirts, and robes with physics.",
        true,
        opts.cloth_physics,
    );
    push_bool(
        &mut out,
        &mut count,
        "Testing",
        "openhero_sim_pop",
        "Simulated Population",
        "Populate hub areas with wandering simulated civilian characters.",
        false,
        opts.sim_pop,
    );
    push_bool(
        &mut out,
        &mut count,
        "Testing",
        "openhero_bevy_char_sheet",
        "Bevy Character Sheet",
        "Dock an experimental native Bevy Character Sheet inside the SWTOR window frame.",
        false,
        opts.bevy_char_sheet,
    );
    push_bool(
        &mut out,
        &mut count,
        "Testing",
        "openhero_char_creator",
        "Open Character Creator",
        "Close preferences and open the character creator screen.",
        false,
        false,
    );
    push_bool(
        &mut out,
        &mut count,
        "Testing",
        "openhero_spawn_enemy",
        "Spawn an Enemy",
        "Close preferences and open the enemy spawner list.",
        false,
        false,
    );
    push_bool(
        &mut out,
        &mut count,
        "Testing",
        "openhero_remove_enemies",
        "Remove All Enemies",
        "Remove every spawned enemy from the area.",
        false,
        false,
    );
    push_bool(
        &mut out,
        &mut count,
        "Testing",
        "openhero_map_picker",
        "Map Picker",
        "Close preferences and open the area and taxi spawn picker.",
        false,
        false,
    );
    push_bool(
        &mut out,
        &mut count,
        "Testing",
        "openhero_test_area",
        "Bounty Hunter Ship (Restart)",
        "Restart in the Bounty Hunter ship interior test area.",
        false,
        false,
    );
    push_enum(
        &mut out,
        &mut count,
        "Testing",
        "openhero_story_class",
        "Class Story (Restart)",
        "Pick a class to restart as a new character of it and play its intro, as the game does: on its starting world, beside the character its intro script brings. The log then names each mission step and the mission the story hands on to next.",
        "-",
        "-",
        &[
            "-",
            "Jedi Knight",
            "Jedi Consular",
            "Trooper",
            "Smuggler",
            "Sith Warrior",
            "Sith Inquisitor",
            "Bounty Hunter",
            "Imperial Agent",
        ],
    );
    push_bool(
        &mut out,
        &mut count,
        "Testing",
        "openhero_reset_controls",
        "Reset Controls to Defaults",
        "Restore keyboard and gamepad bindings to defaults.",
        false,
        false,
    );

    // Graphics page
    push_enum(
        &mut out,
        &mut count,
        "Graphics",
        "openhero_prop_detail",
        "Prop Detail",
        "How many placed props an area draws at once: Low 3,000, Medium 6,000, High 10,000, Ultra every prop in draw distance. Lower it if busy areas run slowly.",
        "High",
        &opts.prop_detail,
        &["Low", "Medium", "High", "Ultra"],
    );
    push_enum(
        &mut out,
        &mut count,
        "Graphics",
        "openhero_shadow_quality",
        "Shadow Quality",
        "Controls directional shadow map size, cascade count, and nearby shadow-casting spot lights. Low uses 1024-pixel maps, 3 cascades, and 1 spot light. Medium uses 1024-pixel maps, 4 cascades, and 2 spot lights. High uses 2048-pixel maps, 4 cascades, and 4 spot lights.",
        "Medium",
        &opts.shadow_quality,
        &["Low", "Medium", "High"],
    );
    push_float(
        &mut out,
        &mut count,
        "Graphics",
        "openhero_shadow_distance",
        "Shadow Distance",
        "Maximum directional shadow draw distance in metres (40 to 260). Shadows fade out smoothly near the edge.",
        140.0,
        opts.shadow_distance.clamp(40.0, 260.0),
        40.0,
        260.0,
        10.0,
    );

    // Camera & Controls page
    push_float(
        &mut out,
        &mut count,
        "Camera & Controls",
        "openhero_mouse_speed",
        "Mouse Sensitivity",
        "Mouse look sensitivity (0.1 to 5.0).",
        1.0,
        opts.mouse_speed.clamp(0.1, 5.0),
        0.1,
        5.0,
        0.1,
    );
    push_float(
        &mut out,
        &mut count,
        "Camera & Controls",
        "openhero_stick_speed",
        "Stick Look Speed",
        "Gamepad right-stick look speed (0.5 to 8.0).",
        2.5,
        opts.stick_speed.clamp(0.5, 8.0),
        0.5,
        8.0,
        0.25,
    );
    push_float(
        &mut out,
        &mut count,
        "Camera & Controls",
        "openhero_dead_zone",
        "Stick Dead Zone",
        "Gamepad stick dead zone (0.0 to 0.5).",
        0.15,
        opts.dead_zone.clamp(0.0, 0.5),
        0.0,
        0.5,
        0.01,
    );
    push_bool(
        &mut out,
        &mut count,
        "Camera & Controls",
        "openhero_invert_y",
        "Invert Look Y",
        "Invert vertical camera look.",
        false,
        opts.invert_y,
    );

    // Subtitles & Visuals page
    push_bool(
        &mut out,
        &mut count,
        "Subtitles & Visuals",
        "openhero_subtitles_above",
        "Subtitles Above Wheel",
        "Show conversation subtitles above the reply wheel.",
        true,
        opts.subtitles_above,
    );
    push_float(
        &mut out,
        &mut count,
        "Subtitles & Visuals",
        "openhero_subtitle_size",
        "Subtitle Size",
        "Conversation subtitle text scale (0.8 to 1.6).",
        1.0,
        opts.subtitle_scale.clamp(0.8, 1.6),
        0.8,
        1.6,
        0.1,
    );
    push_float(
        &mut out,
        &mut count,
        "Subtitles & Visuals",
        "openhero_subtitle_bg",
        "Subtitle Background",
        "Opacity of the subtitle backing (0.0 to 0.8).",
        0.0,
        opts.subtitle_bg.clamp(0.0, 0.8),
        0.0,
        0.8,
        0.05,
    );
    push_enum(
        &mut out,
        &mut count,
        "Subtitles & Visuals",
        "openhero_speaker_colour",
        "Speaker Colour",
        "Colour used for the speaker name in subtitles.",
        "gold",
        &opts.speaker_colour,
        &["gold", "white", "cyan", "amber"],
    );
    push_bool(
        &mut out,
        &mut count,
        "Subtitles & Visuals",
        "openhero_cnv_sharpen",
        "Conversation Sharpen",
        "Apply contrast adaptive sharpening during conversations.",
        false,
        opts.cnv_sharpen,
    );
    push_bool(
        &mut out,
        &mut count,
        "Subtitles & Visuals",
        "openhero_char_upscale",
        "Character 2x Upscale",
        "CPU-side 2x character texture upscaling.",
        false,
        opts.char_upscale,
    );
    push_enum(
        &mut out,
        &mut count,
        "Subtitles & Visuals",
        "openhero_skin_normal_strength",
        "Skin Normal Strength",
        "Amplifies character skin normal map detail (Off, 2x, 4x).",
        "Off",
        &opts.skin_normal_strength,
        &["Off", "2x", "4x"],
    );

    // Menubar page (docked Bevy drag-and-drop panel covers this area)
    push_bool(
        &mut out,
        &mut count,
        "Menubar",
        "openhero_menubar_placeholder",
        "Menubar Customizer",
        "Customize top menubar icons and dropdown items.",
        false,
        false,
    );

    out[0] = Value::Number(count as f64);
    Value::List(out)
}

/// Reads `OPENHERO_PROFILE` if set, otherwise the active `GUI_Current_Profile`
/// from SWTOR's `GUIProfiles` folder.
pub(crate) fn initial_profile_xml(game: &GameData) -> Option<String> {
    if let Ok(path) = std::env::var("OPENHERO_PROFILE")
        && let Ok(xml) = std::fs::read_to_string(&path)
    {
        return Some(xml);
    }
    let root = game.install_root()?;
    let (profiles, current) = game::discover_profiles(&root);
    let current = current?;
    let found = profiles.into_iter().find(|p| p.name == current)?;
    std::fs::read_to_string(&found.path).ok()
}

/// Directory where OpenHero stores saved SWTOR GUI profile XMLs.
pub(crate) fn user_profiles_dir() -> std::path::PathBuf {
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .map(std::path::PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| std::path::PathBuf::from(h).join(".config")))
        .unwrap_or_else(std::env::temp_dir);
    base.join("openhero").join("GUIProfiles")
}

/// Locate a user-saved GUI profile XML in OpenHero's config folder or SWTOR's
/// discovered `\settings\GUIProfiles\` directory.
pub(crate) fn find_user_profile_path(game: &GameData, name: &str) -> Option<std::path::PathBuf> {
    let stem = name
        .trim()
        .strip_suffix(".xml")
        .or_else(|| name.trim().strip_suffix(".XML"))
        .unwrap_or(name.trim());
    let own = user_profiles_dir().join(format!("{stem}.xml"));
    if own.exists() {
        return Some(own);
    }
    if let Some(root) = game.install_root()
        && let Some(settings) = game::find_swtor_settings_dir(&root)
    {
        let swtor = settings.join("GUIProfiles").join(format!("{stem}.xml"));
        if swtor.exists() {
            return Some(swtor);
        }
    }
    None
}

fn xml_escape_attr(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '"' => out.push_str("&quot;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            other => out.push(other),
        }
    }
    out
}

/// Serialize modified `(bucket, option) -> value` pairs into SWTOR's GUIProfile XML format.
pub(crate) fn serialize_profile_xml(
    edits: &std::collections::BTreeMap<(String, String), String>,
    version: u32,
) -> String {
    let mut by_bucket: std::collections::BTreeMap<&str, Vec<(&str, &str)>> =
        std::collections::BTreeMap::new();
    for ((bucket, opt), val) in edits {
        by_bucket
            .entry(bucket.as_str())
            .or_default()
            .push((opt.as_str(), val.as_str()));
    }
    let mut out = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"no\" ?>\n<GUIProfile Version=\"{version}\">\n"
    );
    for (bucket, opts) in by_bucket {
        out.push_str(&format!("  <{bucket}>\n"));
        for (opt, val) in opts {
            let (ty, serialized) = if val == "true" {
                ("2", "1".to_string())
            } else if val == "false" {
                ("2", "0".to_string())
            } else if val.parse::<i64>().is_ok() {
                ("1", val.to_string())
            } else if val.parse::<f64>().is_ok() {
                ("3", val.to_string())
            } else {
                ("4", xml_escape_attr(val))
            };
            out.push_str(&format!(
                "    <{opt} Type=\"{ty}\" Value=\"{serialized}\" />\n"
            ));
        }
        out.push_str(&format!("  </{bucket}>\n"));
    }
    out.push_str("</GUIProfile>\n");
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn graphics_page_includes_shadow_quality_enum_option() {
        let defaults = OpenHeroOptions::default();
        assert_eq!(defaults.shadow_quality, "Medium");

        let opts = OpenHeroOptions {
            shadow_quality: "High".to_string(),
            ..defaults
        };
        let Value::List(stream) = option_description_data_with_root(None, &opts) else {
            panic!("option_description_data must return a Value::List");
        };
        let Value::Number(declared_count) = stream[0] else {
            panic!("first element must be the option count");
        };

        let mut i = 1usize;
        let mut parsed_count = 0usize;
        let mut found = None;
        while i < stream.len() {
            let Value::Number(kind) = stream[i] else {
                panic!("expected option kind at index {i}");
            };
            let Value::String(ref id) = stream[i + 1] else {
                panic!("expected option id at index {}", i + 1);
            };
            let Value::String(ref name) = stream[i + 2] else {
                panic!("expected option name at index {}", i + 2);
            };
            let Value::String(ref page) = stream[i + 3] else {
                panic!("expected option page at index {}", i + 3);
            };
            let base = i + 12;
            match kind as u32 {
                1 => i = base + 3,
                2 => i = base + 6,
                4 => {
                    let Value::String(ref default_val) = stream[base] else {
                        panic!("expected enum default at index {base}");
                    };
                    let Value::String(ref current_val) = stream[base + 1] else {
                        panic!("expected enum current at index {}", base + 1);
                    };
                    let Value::Number(item_count) = stream[base + 3] else {
                        panic!("expected enum item count at index {}", base + 3);
                    };
                    let item_count = item_count as usize;
                    let mut items = Vec::with_capacity(item_count);
                    for k in 0..item_count {
                        let Value::String(ref item) = stream[base + 4 + k] else {
                            panic!("expected enum item at index {}", base + 4 + k);
                        };
                        items.push(item.clone());
                    }
                    if id == "openhero_shadow_quality" {
                        found = Some((
                            name.clone(),
                            page.clone(),
                            default_val.clone(),
                            current_val.clone(),
                            items,
                        ));
                    }
                    i = base + 4 + item_count;
                }
                other => panic!("unexpected option kind {other}"),
            }
            parsed_count += 1;
        }
        assert_eq!(parsed_count, declared_count as usize);

        let (name, page, default_val, current_val, items) =
            found.expect("openhero_shadow_quality must be emitted");
        assert_eq!(name, "Shadow Quality");
        assert_eq!(page, "Graphics");
        assert_eq!(default_val, "Medium");
        assert_eq!(current_val, "High");
        assert_eq!(items, vec!["Low", "Medium", "High"]);
    }
}
