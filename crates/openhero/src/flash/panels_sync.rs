//! Panel data, options, dialog, hotkeys, codex, and map sync into `HudThread`.

use bevy::prelude::*;
use flash_hud::Value;
use swtor_world::gear_rules::{StyleGear, Wearer};
use viewer_hud::TalkScene as _;

use super::maps::{
    MINIMAP_RANGE_AT_ZOOM_1, MINIMAP_SIZE, SMALLMAP_SIZE, WORLDMAP_SIZE, cached_radar,
    load_area_map_cache, render_area_worldmap, render_minimap,
};
use super::{Overlay, PLAYER_ID, inventory_ui, map_markers, panel_data};

pub(super) fn all_disciplines() -> Vec<String> {
    static CACHE: std::sync::OnceLock<Vec<String>> = std::sync::OnceLock::new();
    CACHE
        .get_or_init(|| {
            let mut out = Vec::new();
            for (i, (_, class_name)) in input::options::LOADOUTS.iter().enumerate() {
                for d in input::options::DISCIPLINES[i] {
                    out.push(format!("{class_name}: {} ({})", d.name, d.advanced_name));
                }
            }
            out
        })
        .clone()
}

pub(super) fn current_discipline_label(g: &crate::Game) -> String {
    format!(
        "{}: {}",
        g.menu.gameplay.loadout_name(),
        g.menu.gameplay.discipline_label()
    )
}

/// Encode a human-readable keybinding label (from `input::options::bound`,
/// such as `"1"`, `"-"`, `"="`, `"Shift+E"`) into SWTOR's `keyHash` token
/// string (`(vk_code << 3) | mod_flags`, where Shift=1, Alt=2, Ctrl=4).
pub(super) fn encode_swtor_key_hash(label: &str) -> String {
    let trimmed = label.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let mut flags: u32 = 0;
    let mut key_part = trimmed;
    while let Some((prefix, rest)) = key_part.split_once('+') {
        if rest.is_empty() {
            break;
        }
        match prefix.trim().to_ascii_lowercase().as_str() {
            "shift" | "s" => flags |= 1,
            "alt" | "a" => flags |= 2,
            "ctrl" | "control" | "c" => flags |= 4,
            _ => break,
        }
        key_part = rest.trim();
    }
    let upper = key_part.to_ascii_uppercase();
    let vk: Option<u32> = if upper.len() == 1 {
        let b = upper.as_bytes()[0];
        match b {
            b'0'..=b'9' | b'A'..=b'Z' => Some(u32::from(b)),
            b'-' => Some(0xBD),
            b'=' => Some(0xBB),
            b'[' => Some(0xDB),
            b']' => Some(0xDD),
            b';' => Some(0xBA),
            b'\'' => Some(0xDE),
            b',' => Some(0xBC),
            b'.' => Some(0xBE),
            b'/' => Some(0xBF),
            b'`' => Some(0xC0),
            b'\\' => Some(0xDC),
            _ => None,
        }
    } else {
        match upper.as_str() {
            "MINUS" => Some(0xBD),
            "EQUAL" | "EQUALS" => Some(0xBB),
            "SPACE" => Some(0x20),
            "TAB" => Some(0x09),
            "ENTER" | "RETURN" => Some(0x0D),
            "BACKSPACE" => Some(0x08),
            s if s.starts_with('F') => s[1..]
                .parse::<u32>()
                .ok()
                .filter(|n| (1..=12).contains(n))
                .map(|n| 0x6F + n),
            s if s.starts_with("NUMPAD") => s[6..]
                .parse::<u32>()
                .ok()
                .filter(|n| *n <= 9)
                .map(|n| 0x60 + n),
            _ => None,
        }
    };
    match vk {
        Some(code) => ((code << 3) | flags).to_string(),
        None => String::new(),
    }
}

pub(super) fn build_hotkeys(g: &crate::Game) -> [String; 24] {
    let kb = &g.mapper.profiles[input::options::KEYBOARD];
    std::array::from_fn(|i| {
        let label = input::options::bound(
            kb,
            input::Action::Slot {
                bar: (i / 12) as u8,
                slot: (i % 12) as u8,
            },
        );
        encode_swtor_key_hash(&label)
    })
}

pub(super) fn build_dialog(g: &crate::Game) -> flash_hud::dialog::DialogState {
    use flash_hud::dialog::{
        ConversationStatus, ConversationType, DialogChoice, DialogState, ForceRewardType,
    };
    let subtitle_color = match g.menu.subtitle.speaker_name() {
        "Gold" => "F2CC59",
        "White" => "FFFFFF",
        "Cyan" => "7AD8FF",
        _ => "96E3FF",
    }
    .to_string();
    let subtitle_bg_alpha = f64::from(g.menu.subtitle.background) * 100.0;
    let Some(t) = g.talk.as_ref() else {
        return DialogState {
            subtitle_color,
            subtitle_bg_alpha,
            ..DialogState::default()
        };
    };
    let cnv_type = match t.walk.conversation.cnv_type {
        fmt_swtor::cnv::ConversationType::Standard => ConversationType::Standard,
        fmt_swtor::cnv::ConversationType::Kotor => ConversationType::Expanded,
        fmt_swtor::cnv::ConversationType::Comlink => ConversationType::Comlink,
    };
    let Some(n) = t.walk.node() else {
        return DialogState {
            active: false,
            subtitle_color,
            subtitle_bg_alpha,
            ..DialogState::default()
        };
    };
    let scene = t.scene();
    let choices: Vec<DialogChoice> = if t.wheel_visible() {
        t.walk
            .options_for(&t.class, t.female)
            .iter()
            .enumerate()
            .map(|(i, o)| DialogChoice {
                node_id: o.id,
                text: scene.choices.get(i).cloned().unwrap_or_default(),
                index: (i + 1) as i32,
                force_reward: match o.force_reward {
                    fmt_swtor::cnv::ForceReward::None => ForceRewardType::None,
                    fmt_swtor::cnv::ForceReward::LightSide => ForceRewardType::LightSide,
                    fmt_swtor::cnv::ForceReward::DarkSide => ForceRewardType::DarkSide,
                },
                disabled: false,
                transaction: o.has_transaction(),
            })
            .collect()
    } else {
        Vec::new()
    };
    let status = if !choices.is_empty() {
        ConversationStatus::ShowingChoices
    } else if t.walk.ended() {
        ConversationStatus::Finished
    } else {
        ConversationStatus::PlayingNode
    };
    DialogState {
        active: true,
        cnv_type,
        player_id: PLAYER_ID,
        node_id: n.id,
        speaker: scene.speaker,
        subtitle: scene.line,
        choices,
        send_immediately: true,
        // onConversationChoicesStartTimer is the multiplayer group-roll countdown
        // (it hides the wheel when it reaches 0); solo conversations have no timer.
        timer_seconds: 0.0,
        status,
        subtitle_color,
        subtitle_bg_color: "000000".to_string(),
        subtitle_bg_alpha,
    }
}

pub(super) fn options_fingerprint(g: &crate::Game, display: &viewer::display::Display) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    let kb = &g.mapper.profiles[input::options::KEYBOARD];
    let pad = &g.mapper.profiles[input::options::PAD];
    g.menu.hud_layout_name().hash(&mut h);
    g.menu.hud_scale_value().to_bits().hash(&mut h);
    g.menu.action_style.hash(&mut h);
    g.menu
        .gameplay
        .action_shoulder_offset
        .to_bits()
        .hash(&mut h);
    g.menu
        .gameplay
        .action_vertical_offset
        .to_bits()
        .hash(&mut h);
    g.menu.gameplay.action_shoulder_left.hash(&mut h);
    g.menu.gameplay.action_dynamic_fov.hash(&mut h);
    g.menu.gameplay.action_free_orbit_ooc.hash(&mut h);
    format!("{:?}", g.menu.gameplay.quick_cast_ground).hash(&mut h);
    g.menu.gameplay.action_double_tap_dodge.hash(&mut h);
    g.menu.gameplay.action_hold_repeat_light.hash(&mut h);
    format!("{:?}", g.menu.gameplay.action_bar_style).hash(&mut h);
    g.menu
        .gameplay
        .action_reticle_opacity
        .to_bits()
        .hash(&mut h);
    g.menu.gameplay.action_interact_prompt.hash(&mut h);
    g.menu.gameplay.action_minimal_hud.hash(&mut h);
    g.menu.gameplay.action_top_compass.hash(&mut h);
    g.menu.gameplay.loadout_name().hash(&mut h);
    g.menu.gameplay.discipline_label().hash(&mut h);
    g.menu.player.hash(&mut h);
    g.menu.players.len().hash(&mut h);
    g.menu.gameplay.god_mode.hash(&mut h);
    g.menu.gameplay.autoplay.hash(&mut h);
    g.menu.gameplay.unlock_all_appearances.hash(&mut h);
    crate::config::require_class_trainer().hash(&mut h);
    g.menu.gameplay.cloth_physics.hash(&mut h);
    g.menu.gameplay.sim_pop.hash(&mut h);
    g.menu.gameplay.prop_detail_name().hash(&mut h);
    g.menu.gameplay.shadow_quality_name().hash(&mut h);
    g.menu.gameplay.shadow_distance.hash(&mut h);
    format!("{:?}", g.menu.gameplay.graphics).hash(&mut h);
    format!("{display:?}").hash(&mut h);
    kb.mouse_speed.to_bits().hash(&mut h);
    pad.look_speed.to_bits().hash(&mut h);
    pad.dead_zone.to_bits().hash(&mut h);
    kb.invert_y.hash(&mut h);
    g.menu.subtitle.above.hash(&mut h);
    g.menu.subtitle.scale.to_bits().hash(&mut h);
    g.menu.subtitle.background.to_bits().hash(&mut h);
    g.menu.subtitle.speaker_name().hash(&mut h);
    g.menu.subtitle.conversation_sharpen.hash(&mut h);
    g.menu.subtitle.character_upscale_2x.hash(&mut h);
    g.menu.subtitle.skin_normal_strength_name().hash(&mut h);
    h.finish()
}

/// Resolutions the Graphics page offers, beside the current one.
const RESOLUTIONS: [&str; 11] = [
    "1280x720",
    "1280x800",
    "1366x768",
    "1440x900",
    "1600x900",
    "1680x1050",
    "1920x1080",
    "1920x1200",
    "2560x1440",
    "2560x1600",
    "3840x2160",
];

/// The window mode's name on the Graphics page.
pub(super) fn window_mode_name(mode: viewer::display::DisplayMode) -> &'static str {
    match mode {
        viewer::display::DisplayMode::Window => "Windowed",
        viewer::display::DisplayMode::Borderless => "Fullscreen (Windowed)",
        viewer::display::DisplayMode::Fullscreen => "Fullscreen",
    }
}

/// The Graphics page's values from the play settings and the window
/// settings. `window_size` is the window's size in pixels, shown as the
/// resolution when `display.txt` names none.
pub(super) fn build_graphics(
    g: &crate::Game,
    display: &viewer::display::Display,
    window_size: Option<UVec2>,
) -> flash_hud::GraphicsOptions {
    let gr = g.menu.gameplay.graphics;
    let current = display
        .size
        .or(window_size)
        .map(|s| format!("{}x{}", s.x, s.y))
        .unwrap_or_else(|| "1920x1080".to_string());
    let mut resolutions: Vec<String> = RESOLUTIONS.iter().map(|r| (*r).to_string()).collect();
    if !resolutions.contains(&current) {
        resolutions.push(current.clone());
        resolutions.sort_by_key(|r| {
            viewer::display::size_named(r).map_or(0, |s| u64::from(s.x) * 100_000 + u64::from(s.y))
        });
    }
    flash_hud::GraphicsOptions {
        preset: gr.preset_name().to_string(),
        window_mode: window_mode_name(display.mode).to_string(),
        resolutions,
        resolution: current,
        vsync: display.vsync,
        frame_limit: f64::from(display.frame_limit.unwrap_or(0)),
        gamma: f64::from(gr.gamma()),
        anti_aliasing: gr.anti_aliasing_name().to_string(),
        anisotropy: gr.anisotropy_name().to_string(),
        shadow_map_size: gr.shadow_map_size().to_string(),
        shadow_cascades: gr.shadow_cascades() as f64,
        bloom: gr.bloom,
        view_distance: gr.view_distance_name().to_string(),
        ground_clutter: gr.ground_clutter,
        grass_quality: gr.grass_quality_name().to_string(),
        grass_distance: f64::from(gr.grass_distance()),
        saber_marks: gr.saber_marks,
        colorblind: gr.colorblind_name().to_string(),
        upscaler: gr.upscaler_name().to_string(),
        upscale_quality: gr.upscale_quality_name().to_string(),
        upscale_sharpness: f64::from(gr.upscale_sharpness()),
        dlss_available: viewer::fsr::dlss_available(),
    }
}

pub(super) fn build_options(
    g: &crate::Game,
    display: &viewer::display::Display,
    window_size: Option<UVec2>,
) -> flash_hud::OpenHeroOptions {
    let kb = &g.mapper.profiles[input::options::KEYBOARD];
    let pad = &g.mapper.profiles[input::options::PAD];
    flash_hud::OpenHeroOptions {
        hud_layout: g.menu.hud_layout_name().to_string(),
        hud_scale: f64::from(g.menu.hud_scale_value()),
        combat_style: if g.menu.action_style {
            "Action".to_string()
        } else {
            "Classic".to_string()
        },
        loadouts: input::options::LOADOUTS
            .iter()
            .map(|(_, name)| (*name).to_string())
            .collect(),
        loadout: g.menu.gameplay.loadout_name().to_string(),
        disciplines: all_disciplines(),
        discipline: current_discipline_label(g),
        player_models: g.menu.players.clone(),
        player_model: g
            .menu
            .players
            .get(g.menu.player)
            .cloned()
            .unwrap_or_default(),
        god_mode: g.menu.gameplay.god_mode,
        autoplay: g.menu.gameplay.autoplay,
        unlock_all_appearances: g.menu.gameplay.unlock_all_appearances,
        require_class_trainer: crate::config::require_class_trainer(),
        cloth_physics: g.menu.gameplay.cloth_physics,
        sim_pop: g.menu.gameplay.sim_pop > 0,
        show_perf_overlay: g.menu.gameplay.graphics.show_perf_overlay,
        prop_detail: g.menu.gameplay.prop_detail_name().to_string(),
        shadow_quality: if g.menu.gameplay.graphics.shadows {
            g.menu.gameplay.shadow_quality_name().to_string()
        } else {
            "Off".to_string()
        },
        shadow_distance: f64::from(g.menu.gameplay.shadow_distance),
        graphics: build_graphics(g, display, window_size),
        mouse_speed: f64::from(kb.mouse_speed),
        stick_speed: f64::from(pad.look_speed),
        dead_zone: f64::from(pad.dead_zone),
        invert_y: kb.invert_y,
        subtitles_above: g.menu.subtitle.above,
        subtitle_scale: f64::from(g.menu.subtitle.scale),
        subtitle_bg: f64::from(g.menu.subtitle.background),
        speaker_colour: g.menu.subtitle.speaker_name().to_string(),
        cnv_sharpen: g.menu.subtitle.conversation_sharpen,
        char_upscale: g.menu.subtitle.character_upscale_2x,
        skin_normal_strength: g.menu.subtitle.skin_normal_strength_name().to_string(),
        nameplate_show_self: g.menu.gameplay.nameplate_show_self,
        nameplate_show_friendly_npcs: g.menu.gameplay.nameplate_show_friendly_npcs,
        nameplate_show_enemy_npcs: g.menu.gameplay.nameplate_show_enemy_npcs,
        nameplate_show_companion: g.menu.gameplay.nameplate_show_companion,
        nameplate_always_show: g.menu.gameplay.nameplate_always_show,
        nameplate_scale_with_distance: g.menu.gameplay.nameplate_scale_with_distance,
        nameplate_friendly_health_bar: g.menu.gameplay.nameplate_friendly_health_bar,
        nameplate_enemy_health_bar: g.menu.gameplay.nameplate_enemy_health_bar,
        nameplate_health_only_damaged: g.menu.gameplay.nameplate_health_only_damaged,
    }
}

/// and Inventory capacity from live OpenHero state into `HudThread`.
#[allow(clippy::too_many_arguments)]
/// The mission log's reward items, read once each: an item's look, whether
/// a reward's condition holds, and who the player is. What is not
/// known yet is read on a worker (the item names' string table alone is
/// ~60 ms), and the log is filled again when it arrives.
#[derive(Default)]
pub(crate) struct RewardLooks {
    looks: std::collections::HashMap<u64, Option<swtor_world::quest_rewards::ItemLook>>,
    conditions: std::collections::HashMap<u64, bool>,
    player: Option<(super::mission_reward::RewardPlayer, Option<u64>)>,
    /// What the missions asked for that is not known yet.
    wanted: RewardWants,
    task: Option<bevy::tasks::Task<RewardRead>>,
}

#[derive(Default)]
struct RewardWants {
    player: Option<super::mission_reward::RewardPlayer>,
    conditions: std::collections::BTreeSet<u64>,
    items: std::collections::BTreeSet<u64>,
}

struct RewardRead {
    player: Option<(super::mission_reward::RewardPlayer, Option<u64>)>,
    conditions: Vec<(u64, bool)>,
    looks: Vec<(u64, Option<swtor_world::quest_rewards::ItemLook>)>,
}

impl RewardLooks {
    /// Takes in what the worker read; true when something arrived, so the
    /// mission log is filled again.
    fn collect(&mut self) -> bool {
        let Some(task) = self.task.as_mut() else {
            return false;
        };
        let Some(read) = bevy::tasks::block_on(bevy::tasks::poll_once(task)) else {
            return false;
        };
        self.task = None;
        if let Some(player) = read.player {
            // The conditions were judged for who the player was.
            self.conditions.clear();
            self.player = Some(player);
        }
        self.conditions.extend(read.conditions);
        self.looks.extend(read.looks);
        true
    }

    /// Starts the worker on what the missions asked for that is not known.
    fn read_wanted(
        &mut self,
        install: &std::sync::Arc<tor_vfs::Install>,
        catalog: &std::sync::Arc<swtor_world::catalog::PrototypeCatalog>,
    ) {
        if self.task.is_some()
            || (self.wanted.player.is_none()
                && self.wanted.conditions.is_empty()
                && self.wanted.items.is_empty())
        {
            return;
        }
        let wanted = std::mem::take(&mut self.wanted);
        let judged_for = self.player.as_ref().map(|(p, _)| p.clone());
        let (install, catalog) = (install.clone(), catalog.clone());
        self.task = Some(bevy::tasks::AsyncComputeTaskPool::get().spawn(async move {
            let ctx = wanted
                .player
                .as_ref()
                .or(judged_for.as_ref())
                .map(|p| p.context(&install, &catalog))
                .unwrap_or_default();
            let player = wanted.player.map(|p| (p, ctx.class_id));
            let conditions = wanted
                .conditions
                .into_iter()
                .map(|c| {
                    let met = swtor_world::conditions::evaluate_by_id(&install, &catalog, c, &ctx);
                    (c, met == Some(true))
                })
                .collect();
            let items: Vec<u64> = wanted.items.into_iter().collect();
            let found = if items.is_empty() {
                Default::default()
            } else {
                swtor_world::quest_rewards::item_looks(&install, &catalog, &items, "en-us")
            };
            let looks = items
                .into_iter()
                .map(|id| (id, found.get(&id).cloned()))
                .collect();
            RewardRead {
                player,
                conditions,
                looks,
            }
        }));
    }

    /// The items a mission gives this player, with their looks; while some
    /// of it is still being read, the ones known so far.
    fn items(
        &mut self,
        mission: &swtor_world::quests::Mission,
        tables: &swtor_world::quest_rewards::RewardTables,
        player: &super::mission_reward::RewardPlayer,
    ) -> Vec<flash_hud::panels::RewardItemEntry> {
        let all = tables.items(mission.id);
        if all.is_empty() {
            return Vec::new();
        }
        if self.player.as_ref().is_none_or(|(p, _)| p != player) {
            self.wanted.player = Some(player.clone());
            self.wanted.conditions.clear();
            return Vec::new();
        }
        let class_id = self.player.as_ref().and_then(|(_, id)| *id);
        let level = mission.level.unwrap_or(1).max(1);
        let given: Vec<&swtor_world::quest_rewards::RewardItem> = all
            .iter()
            .filter(|item| {
                item.is_for(class_id, level, |condition| {
                    match self.conditions.get(&condition) {
                        Some(met) => *met,
                        None => {
                            self.wanted.conditions.insert(condition);
                            false
                        }
                    }
                })
            })
            .collect();
        for item in &given {
            if !self.looks.contains_key(&item.item) {
                self.wanted.items.insert(item.item);
            }
        }
        given
            .iter()
            .filter_map(|item| {
                let look = self.looks.get(&item.item)?.as_ref()?;
                Some(flash_hud::panels::RewardItemEntry {
                    id: item.item as u32,
                    name: look.name.clone(),
                    icon: look.icon.clone(),
                    quality: look.quality,
                    count: if look.stacks {
                        item.count.max(1) as u32
                    } else {
                        0
                    },
                    is_provided: item.is_provided,
                })
            })
            .collect()
    }
}

/// Whether the journal and tracker list a quest the player holds. A hidden
/// quest, or one with no task line anywhere (a class's story variables,
/// `JK Global Variables`), is the game's own bookkeeping; so is one the
/// mission index doesn't know, as the journal names every mission it lists.
fn listed_in_journal(meta: Option<&swtor_world::quests::Mission>) -> bool {
    meta.is_some_and(|m| {
        !m.hidden
            && m.steps
                .iter()
                .flat_map(|s| &s.tasks)
                .any(|t| t.text.is_some())
    })
}

#[cfg(test)]
mod journal_tests {
    use super::listed_in_journal;
    use swtor_world::quests::{Mission, MissionStep, MissionTask};

    #[test]
    fn only_known_missions_with_a_task_line_are_listed() {
        let step = |text: Option<&str>| MissionStep {
            tasks: vec![MissionTask {
                text: text.map(str::to_string),
                ..MissionTask::default()
            }],
            ..MissionStep::default()
        };
        let shown = Mission {
            steps: vec![step(None), step(Some("Defeat Flesh Raiders"))],
            ..Mission::default()
        };
        assert!(listed_in_journal(Some(&shown)));
        let variables_only = Mission {
            steps: vec![step(None)],
            ..Mission::default()
        };
        assert!(!listed_in_journal(Some(&variables_only)));
        let hidden = Mission {
            hidden: true,
            ..shown.clone()
        };
        assert!(!listed_in_journal(Some(&hidden)));
        assert!(!listed_in_journal(None), "an unknown quest is not listed");
    }
}

/// The player's class as the data names it (`jedi_knight`, `jedi_wizard`):
/// the story's, else the loadout's.
fn player_class(g: &crate::Game) -> String {
    crate::story::requested_class().unwrap_or_else(|| {
        input::options::LOADOUTS
            .get(g.menu.gameplay.loadout)
            .and_then(|(_, label)| crate::story::class_of_label(label))
            .unwrap_or("jedi_knight")
            .to_string()
    })
}

#[derive(Default)]
pub(super) struct CachedMapMarkers {
    last_input_key: Option<u64>,
    world: Vec<panel_data::MapMarker>,
    mini: Vec<panel_data::MapMarker>,
    notes_hash: u64,
}

type CodexTask = Option<(
    String,
    bevy::tasks::Task<(
        Vec<flash_hud::panels::CodexCategoryEntry>,
        Vec<flash_hud::panels::CodexEntry>,
    )>,
)>;

fn step_codex_task(
    codex_task: &mut CodexTask,
    last_codex_area: &mut Option<String>,
    wanted_area_name: &str,
    spawn_task: impl FnOnce(
        &str,
    ) -> bevy::tasks::Task<(
        Vec<flash_hud::panels::CodexCategoryEntry>,
        Vec<flash_hud::panels::CodexEntry>,
    )>,
) -> Option<(
    Vec<flash_hud::panels::CodexCategoryEntry>,
    Vec<flash_hud::panels::CodexEntry>,
)> {
    if last_codex_area.as_deref() == Some(wanted_area_name) {
        *codex_task = None;
        return None;
    }
    if codex_task
        .as_ref()
        .is_some_and(|(area_name, _)| area_name != wanted_area_name)
    {
        *codex_task = None;
    }
    let (_, task) = codex_task
        .get_or_insert_with(|| (wanted_area_name.to_string(), spawn_task(wanted_area_name)));
    let (cats, entries) = bevy::tasks::block_on(bevy::tasks::poll_once(task))?;
    let (task_area, _) = codex_task.take()?;
    *last_codex_area = Some(task_area);
    Some((cats, entries))
}

#[allow(clippy::too_many_arguments)]
fn map_markers_input_key(
    area_changed: bool,
    map_loaded: bool,
    page_changed: bool,
    map_page: Option<usize>,
    world_map_page: Option<usize>,
    missions_hash: u64,
    npc_key: u64,
    taxis_gen: Option<u64>,
    game: &crate::Game,
    walk: &crate::Walk,
) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    area_changed.hash(&mut h);
    map_loaded.hash(&mut h);
    page_changed.hash(&mut h);
    map_page.hash(&mut h);
    world_map_page.hash(&mut h);
    missions_hash.hash(&mut h);
    npc_key.hash(&mut h);
    taxis_gen.hash(&mut h);
    game.destroyed_objects.len().hash(&mut h);
    game.interactables.len().hash(&mut h);
    for i in &game.interactables {
        i.phased_out.hash(&mut h);
        i.restricted.hash(&mut h);
    }

    let mut foe_count = 0usize;
    let mut foe_xor = 0u64;
    let mut foe_sum = 0u64;
    for id in game.foe_records.keys() {
        let Some(u) = game.world.unit(*id).filter(|u| u.alive()) else {
            continue;
        };
        let at = walk
            .foes
            .get(id)
            .map(|f| viewer::area_to_bevy(f.motion.feet))
            .unwrap_or_else(|| viewer::to_bevy(u.position));
        let qx = (at.x * 0.5).round() as i32;
        let qz = (at.z * 0.5).round() as i32;
        let mut item = std::collections::hash_map::DefaultHasher::new();
        id.0.hash(&mut item);
        qx.hash(&mut item);
        qz.hash(&mut item);
        let v = item.finish();
        foe_count += 1;
        foe_xor ^= v;
        foe_sum = foe_sum.wrapping_add(v);
    }
    foe_count.hash(&mut h);
    foe_xor.hash(&mut h);
    foe_sum.hash(&mut h);

    let mut spawner_count = 0usize;
    let mut spawner_xor = 0u64;
    let mut spawner_sum = 0u64;
    for id in game.foe_spawners.keys() {
        let Some(u) = game.world.unit(*id).filter(|u| u.alive()) else {
            continue;
        };
        let at = viewer::to_bevy(u.position);
        let qx = (at.x * 0.5).round() as i32;
        let qz = (at.z * 0.5).round() as i32;
        let mut item = std::collections::hash_map::DefaultHasher::new();
        id.0.hash(&mut item);
        qx.hash(&mut item);
        qz.hash(&mut item);
        let v = item.finish();
        spawner_count += 1;
        spawner_xor ^= v;
        spawner_sum = spawner_sum.wrapping_add(v);
    }
    spawner_count.hash(&mut h);
    spawner_xor.hash(&mut h);
    spawner_sum.hash(&mut h);

    h.finish()
}

fn map_markers_output_hash(world: &[panel_data::MapMarker], mini: &[panel_data::MapMarker]) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    for m in world.iter().chain(mini) {
        m.id.hash(&mut hasher);
        m.icon_frame.hash(&mut hasher);
        m.note_type.hash(&mut hasher);
        m.arrow_if_offscreen.hash(&mut hasher);
        m.is_ghost.hash(&mut hasher);
        (m.rotation_y.round() as i32).hash(&mut hasher);
        m.quests.hash(&mut hasher);
        m.tooltip.hash(&mut hasher);
        ((m.pos.x * 0.5).round() as i32).hash(&mut hasher);
        ((m.pos.z * 0.5).round() as i32).hash(&mut hasher);
        // Whole 5 m steps, so a hunting ground does not resend as its
        // foes wander.
        ((m.hunting_area / 5.0).round() as i32).hash(&mut hasher);
    }
    mini.len().hash(&mut hasher);
    let hash = hasher.finish();
    if hash == 0 { 1 } else { hash }
}

type MapPictureKey = (String, usize);

#[derive(Default)]
pub(super) struct SyncPanelsLocals {
    icons_task: Option<bevy::tasks::Task<inventory_ui::GearIcons>>,
    npc_icons: (Option<u64>, Vec<panel_data::MapMarker>),
    map_pictures: Option<(
        MapPictureKey,
        bevy::tasks::Task<(flash_hud::game::Image, flash_hud::game::Image)>,
    )>,
    scaled_map_cache: std::collections::VecDeque<(
        MapPictureKey,
        flash_hud::game::Image,
        flash_hud::game::Image,
    )>,
    codex_task: CodexTask,
    marker_cache: CachedMapMarkers,
    last_world_map_page: Option<usize>,
    /// What the played combat style can use, by its key and the character's
    /// class.
    style_gear: Option<([&'static str; 2], std::sync::Arc<StyleGear>)>,
    minimap_scratch: Vec<u8>,
}

impl SyncPanelsLocals {
    /// Who the gear is on, once the saved character's level is read and the
    /// bag holds their own gear. A run without a saved character has none, so
    /// anything can be tried on.
    fn wearer(
        &mut self,
        game: &crate::Game,
        inventory: &inventory_ui::PlayerInventory,
        install: &tor_vfs::Install,
        catalog: &swtor_world::catalog::PrototypeCatalog,
    ) -> Option<Wearer> {
        use sim::progression::AlignmentRank;
        let toon = crate::story::current_toon()?;
        if game.progress_toon != Some(toon)
            || inventory.seeded_key() != Some(inventory_ui::seed_key().as_str())
        {
            return None;
        }
        let gameplay = game.menu.gameplay;
        let (class, _) = input::options::LOADOUTS.get(gameplay.loadout)?;
        let kit = crate::armory::kit_of(class, gameplay.chosen().key);
        let key = [kit.advanced, inventory_ui::origin()];
        if self.style_gear.as_ref().is_none_or(|(k, _)| *k != key) {
            let source = swtor_world::catalog::InstallSource { catalog, install };
            let style = std::sync::Arc::new(StyleGear::read(&source, kit, key[1]));
            self.style_gear = Some((key, style));
        }
        let (light, dark) = game.world.quests.alignment();
        Some(Wearer {
            style: self.style_gear.as_ref()?.1.clone(),
            level: game.player_level,
            alignment: match sim::progression::alignment_rank(light, dark) {
                AlignmentRank::Neutral => 0,
                AlignmentRank::Light(tier) => i64::from(tier),
                AlignmentRank::Dark(tier) => -i64::from(tier),
            },
        })
    }
}

pub(super) fn sync_panels(
    overlay: Option<ResMut<Overlay>>,
    mut game: ResMut<crate::Game>,
    walk: Res<crate::Walk>,
    area: Option<Res<viewer::AreaPlay>>,
    quest_index: Option<Res<crate::QuestIndex>>,
    install: Option<Res<viewer::SharedInstall>>,
    catalog: Option<Res<viewer::SharedCatalog>>,
    mut inventory: ResMut<inventory_ui::PlayerInventory>,
    taxis: Option<Res<crate::taxi::Taxis>>,
    givers: Option<Res<crate::map_givers::MissionGivers>>,
    armory: Option<Res<crate::armory::Armory>>,
    mut locals: Local<SyncPanelsLocals>,
) {
    let _slow = crate::SlowSystem::new("flash::sync_panels");
    let Some(mut overlay) = overlay else { return };
    // Which part of a slow sync took the time (`OPENHERO_HITCHES=1`).
    let mut marks = SyncMarks(crate::armory::Marks::new());
    // Seed the starter gear as soon as the install and catalog can answer, so
    // the first panel that opens already finds its data. This runs while the
    // HUD is still loading; the gear icons are resolved once, on a worker
    // (200-300 ms that were one frame), and kept.
    inventory_ui::set_player_armor_weight(crate::armory::player_armor_weight(
        game.menu.gameplay.loadout,
        &game.menu.gameplay.discipline_label(),
    ));
    if let (Some(inst), Some(cat)) = (install.as_deref(), catalog.as_deref()) {
        if inventory.gear_icons.is_none() {
            let task = locals.icons_task.get_or_insert_with(|| {
                let (inst, cat) = (inst.0.clone(), cat.0.clone());
                bevy::tasks::AsyncComputeTaskPool::get()
                    .spawn(async move { inventory_ui::resolve_gear_icons(&inst, &cat) })
            });
            if let Some(icons) = bevy::tasks::block_on(bevy::tasks::poll_once(task)) {
                inventory.gear_icons = Some(icons);
                locals.icons_task = None;
            }
        }
        if inventory.gear_icons.is_some() {
            inventory.ensure_seeded(
                game.menu.gameplay.loadout_name(),
                overlay.player_level.max(1),
                Some(&inst.0),
                Some(&cat.0),
            );
        }
        super::collections::drive(&overlay.thread, &mut inventory, &inst.0, &cat.0);
    }
    if !overlay.shown {
        // Nothing to fill yet, but a panel the player asked for still opens.
        overlay.flush_panel_events();
        return;
    }
    // A panel opening this frame is filled before its open event is sent.
    let opening_panel = !overlay.pending_panel_events.is_empty();

    // 1. Inventory capacity, wallet currencies, and quickbar unlock (once after HUD is ready).
    if !overlay.inventory_init_sent {
        overlay.thread.invoke(
            "setInventoryCapacity",
            vec![Value::Number(inventory.bag_used() as f64)],
        );
        overlay.thread.invoke(
            "setInventoryMaxCapacity",
            vec![Value::Number(inventory.bag_capacity as f64)],
        );
        let credits = taxis
            .as_deref()
            .map_or(crate::taxi::START_CREDITS, |t| t.credits());
        overlay.thread.invoke(
            "setPlayerMoney",
            vec![
                Value::String(crate::taxi::credits_text(credits)),
                Value::Number(credits as f64),
            ],
        );
        let currencies = vec![
            flash_hud::panels::CurrencyEntry {
                id: 9501,
                name: "Tech Fragments".to_string(),
                icon: String::new(),
                amount: 1_500,
                quality: 3,
                max_allowed: 11_000,
                max_weekly: 0,
                current_weekly: 0,
                order: 1,
            },
            flash_hud::panels::CurrencyEntry {
                id: 9502,
                name: "Conquest Commendations".to_string(),
                icon: String::new(),
                amount: 500,
                quality: 2,
                max_allowed: 2_500,
                max_weekly: 0,
                current_weekly: 0,
                order: 2,
            },
        ];
        overlay.currencies.clone_from(&currencies);
        overlay.thread.set_currencies(currencies);
        overlay
            .thread
            .invoke("setMaxPermittedQuickslotIndex", vec![Value::Number(72.0)]);
        overlay.inventory_init_sent = true;
    }

    // Who wears the gear: what their combat style cannot use comes off.
    if let (Some(inst), Some(cat)) = (install.as_deref(), catalog.as_deref()) {
        let wearer = locals.wearer(&game, &inventory, &inst.0, &cat.0);
        for (name, why) in inventory.set_wearer(wearer) {
            info!("inventory: {name} moved to the bag: {}", why.text());
            let line = inventory_ui::refusal_line(&format!("{name} moved to your bag"), why);
            overlay.thread.invoke("addChatMessage", line);
        }
        let missing = inventory.take_missing_gear();
        if missing > 0 {
            let items = if missing == 1 { "item" } else { "items" };
            super::commands::warn_player(
                &overlay,
                format!(
                    "{missing} {items} saved with this loadout could not be equipped: \
                     no longer in your bag, or not for this character."
                ),
            );
        }
    }

    marks.0.mark("seed and init");
    // 2. Mission Tracker & Mission Log from real `g.world.quests` + `QuestIndex`.
    let missions_hash = {
        use std::hash::{Hash, Hasher};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        quest_index
            .as_deref()
            .and_then(|qi| qi.missions.as_ref())
            .map_or(0usize, |ms| ms.len())
            .hash(&mut h);
        area.as_deref()
            .map_or("", |a| a.area.name.as_str())
            .hash(&mut h);
        // The discipline picks which reward items are the player's.
        game.menu.gameplay.advanced_key().hash(&mut h);
        game.menu.gameplay.discipline_key().hash(&mut h);
        overlay.untracked_quests.len().hash(&mut h);
        let mut untracked_xor = 0u32;
        for &id in &overlay.untracked_quests {
            untracked_xor ^= id.wrapping_mul(2654435761);
        }
        untracked_xor.hash(&mut h);
        for (qid, progress) in game.world.quests.iter() {
            let sim::quests::Progress::At(step_num) = progress else {
                continue;
            };
            qid.hash(&mut h);
            step_num.hash(&mut h);
            if let Some(m) = quest_index
                .as_deref()
                .and_then(|qi| qi.missions.as_ref())
                .and_then(|ms| ms.get(qid))
            {
                for t in m.tasks_at(step_num) {
                    game.world.quests.task_count(qid, t.key).hash(&mut h);
                }
            }
        }
        h.finish()
    };
    if overlay.reward_looks.collect() {
        overlay.last_missions_hash = None;
    }
    if overlay.last_missions_hash != Some(missions_hash) {
        overlay.last_missions_hash = Some(missions_hash);
        let mut missions = Vec::new();
        for (qid, progress) in game.world.quests.iter() {
            let sim::quests::Progress::At(step_num) = progress else {
                continue;
            };
            let meta = quest_index
                .as_deref()
                .and_then(|qi| qi.missions.as_ref())
                .and_then(|ms| ms.get(qid));
            if !listed_in_journal(meta) {
                continue;
            }
            let (image, rewards) = match (meta, quest_index.as_deref(), &install, &catalog) {
                (Some(m), Some(qi), Some(_), Some(_)) => match qi.missions.as_ref() {
                    Some(ms) => {
                        let tables = &ms.rewards;
                        let level = m.level.unwrap_or(1).max(1);
                        let mut player =
                            super::mission_reward::RewardPlayer::new(&game, player_class(&game));
                        if let (Some(inst), Some(cat)) = (install.as_deref(), catalog.as_deref()) {
                            player = player.with_inventory(&inventory, &inst.0, &cat.0);
                            if let Some(arm) = armory.as_deref() {
                                let ids = super::mission_reward::player_abilities(
                                    arm,
                                    &inst.0,
                                    &cat.0,
                                    &player.class,
                                    player.advanced,
                                    player.discipline,
                                    game.kit_level.max(1),
                                );
                                player = player.with_abilities(ids);
                            }
                        }
                        let items = overlay.reward_looks.items(m, tables, &player);
                        (
                            m.image.clone().unwrap_or_default(),
                            flash_hud::panels::MissionRewards {
                                experience: tables.experience(level, m.difficulty),
                                credits: tables.credits(m.credits_row, level, m.difficulty),
                                items,
                            },
                        )
                    }
                    None => Default::default(),
                },
                _ => Default::default(),
            };
            let (title, category, level, is_class_quest, is_repeatable, journal_entry, tasks) =
                match meta {
                    Some(m) => {
                        let tasks = m
                            .tasks_at(step_num)
                            .iter()
                            // A task with no line is the quest's own bookkeeping:
                            // the journal shows no placeholder for it.
                            .filter_map(|t| {
                                Some(flash_hud::panels::MissionTask {
                                    text: t.text.clone()?,
                                    current: game.world.quests.task_count(qid, t.key).max(0)
                                        as u32,
                                    max: t.count.max(0) as u32,
                                })
                            })
                            .collect();
                        let journal = m
                            .step(step_num)
                            .and_then(|s| s.journal_text.clone())
                            .unwrap_or_default();
                        (
                            m.label().to_string(),
                            if m.class_quest {
                                "Class".to_string()
                            } else {
                                area.as_deref()
                                    .map(|a| a.area.name.clone())
                                    .filter(|n| !n.is_empty())
                                    .unwrap_or_else(|| "Mission".to_string())
                            },
                            m.level.unwrap_or(1).max(1) as u32,
                            m.class_quest,
                            m.repeatable,
                            journal,
                            tasks,
                        )
                    }
                    // Passed over above: the journal lists only known missions.
                    None => continue,
                };
            let short_id = (qid as u32).max(1);
            missions.push(flash_hud::panels::MissionEntry {
                id: short_id,
                title,
                category,
                level,
                is_tracked: !overlay.untracked_quests.contains(&short_id),
                is_repeatable,
                is_class_quest,
                journal_entry,
                tasks,
                image,
                rewards,
            });
        }
        if overlay.last_missions != missions {
            overlay.thread.set_missions(PLAYER_ID, missions.clone());
            overlay.last_missions = missions;
        }
        if let (Some(install), Some(catalog)) = (install.as_deref(), catalog.as_deref()) {
            overlay.reward_looks.read_wanted(&install.0, &catalog.0);
        }
    }

    marks.0.mark("missions");
    // 3. World Map & Minimap: area metadata, player coordinates, and radar bitmap.
    let (wanted_area_name, wanted_area_id) = match area.as_deref() {
        Some(a) => (a.area.name.as_str(), a.id.as_str()),
        None => ("Practice Arena", "0"),
    };
    // The id alone: the name shown is replaced by the map's own once its
    // pages load.
    let area_changed = overlay.last_map_info.area_id != wanted_area_id
        || overlay.last_map_info.area_name.is_empty();
    if area_changed {
        let map_info = flash_hud::panels::MapInfo {
            area_name: wanted_area_name.to_string(),
            area_id: wanted_area_id.to_string(),
            map_name: wanted_area_name.to_string(),
            bounds: None,
        };
        let zone_name = map_info.area_name.clone();
        let area_id = map_info.area_id.clone();
        overlay.thread.set_map_info(map_info.clone());
        overlay.last_map_info = map_info;
        overlay.last_map_notes_hash = 0;
        overlay.thread.invoke(
            "setZoneName",
            vec![Value::String(zone_name), Value::Bool(false)],
        );
        overlay
            .thread
            .invoke("setCurrentMapID", vec![Value::String(area_id.clone())]);
        overlay
            .thread
            .invoke("setLocalMapID", vec![Value::String(area_id.clone())]);
        // One instance of the area (`WorldMapLeftPanel.onSetInstanceTravelData`:
        // the current instance, then each instance's number and status), so
        // the World Map hides its instance drop-down as the game does when
        // there is nothing to switch to. Status 2 is `AIS_OPEN`.
        overlay.thread.invoke(
            "setInstanceTravelData",
            vec![Value::Number(1.0), Value::Number(1.0), Value::Number(2.0)],
        );
        overlay.area_map = None;
        overlay.map_page = None;
        overlay.world_map_page = None;
        locals.last_world_map_page = None;
        overlay.last_minimap = None;
        overlay.area_map_rx = if area_id.bytes().all(|b| b.is_ascii_digit()) {
            let (tx, rx) = std::sync::mpsc::channel();
            let area_name_hint = area.as_deref().map(|a| a.area.name.clone());
            let shared_install = install.as_deref().map(|i| i.0.clone());
            let shared_catalog = catalog.as_deref().map(|c| c.0.clone());
            std::thread::Builder::new()
                .name("area map loader".into())
                .spawn(move || {
                    let loaded = shared_install
                        .or_else(|| {
                            tor_vfs::Install::find()
                                .and_then(|root| tor_vfs::Install::open(&root).ok())
                                .map(std::sync::Arc::new)
                        })
                        .and_then(|inst| {
                            load_area_map_cache(
                                &inst,
                                shared_catalog.as_deref(),
                                &area_id,
                                area_name_hint.as_deref(),
                            )
                        });
                    let _ = tx.send(loaded);
                })
                .ok()
                .map(|_| std::sync::Mutex::new(rx))
        } else {
            None
        };
    }

    let mut map_loaded = false;
    let received_map = overlay
        .area_map_rx
        .as_ref()
        .and_then(|rx| rx.lock().ok()?.try_recv().ok());
    if let Some(loaded) = received_map {
        if let Some(page) = loaded.as_ref().and_then(|c| c.maps.pages.first()) {
            let mut info = overlay.last_map_info.clone();
            info.bounds = Some([
                f64::from(page.min_xz[0]),
                0.0,
                f64::from(page.min_xz[1]),
                f64::from(page.max_xz[0]),
                0.0,
                f64::from(page.max_xz[1]),
            ]);
            overlay.thread.set_map_info(info.clone());
            overlay.last_map_info = info;
        }
        // The World Map footer's Quick Travel, Fleet Pass and Priority
        // Transport buttons ask for their abilities by name.
        if let Some(cached) = loaded.as_ref() {
            for (fqn, ability) in &cached.abilities {
                overlay
                    .thread
                    .set_ability(flash_hud::game::fqn_ability_id(fqn), ability.clone());
            }
        }
        overlay.area_map = loaded;
        overlay.area_map_rx = None;
        map_loaded = true;
    }

    let player_feet = walk.feet(&game.world).unwrap_or_else(|| {
        game.world
            .unit(viewer::PLAYER)
            .map_or(Vec3::ZERO, |u| viewer::to_bevy(u.position))
    });
    // The page the player is on: the game's own trigger boxes decide it
    // (`swtor_world::minimap`), so each floor shows its own map.
    let mut page_changed = false;
    if let Some(cached) = overlay.area_map.as_ref() {
        let at = fmt_swtor::math::V3::new(player_feet.x, player_feet.y, player_feet.z);
        let page = cached.maps.page_at(at, overlay.map_page);
        if page != overlay.map_page {
            if let Some(p) = page.and_then(|i| cached.maps.pages.get(i)) {
                info!("minimap: page {} (tags {:?})", p.name, p.tags);
            }
            overlay.map_page = page;
            overlay.world_map_page = None;
            page_changed = true;
        }
    }
    let viewed_world_page = overlay.world_map_page.or(overlay.map_page);
    let world_page_changed = viewed_world_page != locals.last_world_map_page;
    locals.last_world_map_page = viewed_world_page;
    // The names the map windows show: the area's top page names the zone
    // ("Tython"), the viewed world page names the map ("Masters' Retreat"),
    // both from `str.sys.worldmap` rather than the area's file name
    // (`tython_blockout`).
    if map_loaded || page_changed || world_page_changed {
        let names = overlay.area_map.as_ref().map(|cached| {
            let pages = &cached.maps.pages;
            let zone = pages
                .iter()
                .find(|p| !p.has_parent)
                .and_then(|p| p.display_name.clone());
            let here = viewed_world_page
                .and_then(|i| pages.get(i))
                .and_then(|p| p.display_name.clone());
            (zone, here)
        });
        if let Some((zone, here)) = names {
            let mut info = overlay.last_map_info.clone();
            if let Some(zone) = zone.clone() {
                info.area_name = zone;
            }
            if let Some(here) = here.or(zone) {
                info.map_name = here;
            }
            if info != overlay.last_map_info {
                overlay.thread.set_map_info(info.clone());
                overlay.thread.invoke(
                    "setZoneName",
                    vec![Value::String(info.area_name.clone()), Value::Bool(false)],
                );
                overlay.last_map_info = info;
            }
        }
    }
    // The map's own axes are the area's: x, then z (the HUD's
    // `MapContainer.getLocalPoint` places icons by x and z, no flip).
    let pos = (player_feet.x.round() as i32, player_feet.z.round() as i32);
    let pos_y = player_feet.y.round() as i32;
    if area_changed || map_loaded || page_changed || overlay.last_pos != Some(pos) {
        overlay.last_pos = Some(pos);
        overlay.thread.invoke_function(
            "setPlayerPosition",
            vec![
                Value::Number(f64::from(player_feet.x)),
                Value::Number(f64::from(player_feet.y)),
                Value::Number(f64::from(player_feet.z)),
            ],
        );
    }
    // The overlay map (`HudWorldMap`) and the World Map show the viewed
    // world map page (which follows the player's page unless clicked to a
    // linked interior via `cmdShowMapLink`).
    if area_changed || map_loaded || page_changed || world_page_changed {
        let page = overlay
            .area_map
            .as_ref()
            .zip(viewed_world_page)
            .and_then(|(cached, i)| cached.page(i).map(|v| (i, v)));
        match &page {
            // The page's two pictures are scaled on a worker (150-180 ms
            // on the main thread) and cached in a 4-entry LRU for instant
            // re-opens and page switches.
            Some((page_idx, view)) => {
                let key = (overlay.last_map_info.area_id.clone(), *page_idx);
                if let Some(pos) = locals
                    .scaled_map_cache
                    .iter()
                    .position(|(k, _, _)| *k == key)
                    && let Some(entry) = locals.scaled_map_cache.remove(pos)
                {
                    overlay
                        .thread
                        .set_dynamic_image("img://rtt_smallmap", entry.1.clone());
                    overlay
                        .thread
                        .set_dynamic_image("img://rtt_worldmap", entry.2.clone());
                    locals.scaled_map_cache.push_back(entry);
                    locals.map_pictures = None;
                } else {
                    let (image, min_xz, max_xz) = (view.image.clone(), view.min_xz, view.max_xz);
                    locals.map_pictures = Some((
                        key,
                        bevy::tasks::AsyncComputeTaskPool::get().spawn(async move {
                            let view = super::maps::MapPageView {
                                image: &image,
                                min_xz,
                                max_xz,
                            };
                            (
                                render_area_worldmap(&view, SMALLMAP_SIZE),
                                render_area_worldmap(&view, WORLDMAP_SIZE),
                            )
                        }),
                    ));
                }
            }
            None => {
                locals.map_pictures = None;
                overlay
                    .thread
                    .set_dynamic_image("img://rtt_smallmap", cached_radar(SMALLMAP_SIZE));
                overlay
                    .thread
                    .set_dynamic_image("img://rtt_worldmap", cached_radar(WORLDMAP_SIZE));
            }
        }
        // The HUD's map data keeps one rectangle for every map but the
        // minimap (`MapDataProvider.setWorldMapBounds(minX, minY, maxX,
        // maxY)`, where its "y" is the world's z).
        if let Some((_, view)) = &page {
            overlay.thread.invoke(
                "onSetWorldMapBounds",
                vec![
                    Value::Number(f64::from(view.min_xz[0])),
                    Value::Number(f64::from(view.min_xz[1])),
                    Value::Number(f64::from(view.max_xz[0])),
                    Value::Number(f64::from(view.max_xz[1])),
                ],
            );
        }
    }

    if let Some((key, task)) = locals.map_pictures.as_mut()
        && let Some((smallmap, worldmap)) = bevy::tasks::block_on(bevy::tasks::poll_once(task))
    {
        let key = key.clone();
        locals.map_pictures = None;
        overlay
            .thread
            .set_dynamic_image("img://rtt_smallmap", smallmap.clone());
        overlay
            .thread
            .set_dynamic_image("img://rtt_worldmap", worldmap.clone());
        if locals.scaled_map_cache.len() >= 4 {
            locals.scaled_map_cache.pop_front();
        }
        locals.scaled_map_cache.push_back((key, smallmap, worldmap));
    }
    marks.0.mark("map");
    // The HUD's minimap (`Map`, `img://rtt_minimap`): the engine draws the
    // map around the player at the HUD's zoom, north up, and tells the HUD
    // the world rectangle it drew, so the HUD's arrow and icons sit on it.
    let facing = game.facing;
    let range = MINIMAP_RANGE_AT_ZOOM_1 / overlay.minimap_zoom.max(0.1);
    // The picture is 256 texels across, so a move of less than one texel, or
    // a turn too small to move the arrow's tip a pixel, would draw the same
    // minimap. The old limits were 5 cm and half a degree, which is most
    // frames while the player walks or turns.
    let texel = (2.0 * range / MINIMAP_SIZE as f32).max(0.05);
    let redraw = match overlay.last_minimap {
        None => true,
        Some((feet, _, page, zoom)) => {
            // Vertical movement does not show on the minimap, and the minimap
            // is north-up so pure facing changes only rotate the arrow.
            let moved = Vec2::new(feet.x - player_feet.x, feet.z - player_feet.z).length();
            moved >= texel
                || page != overlay.map_page
                || zoom != overlay.minimap_zoom
                || area_changed
                || map_loaded
        }
    };
    let rotated = overlay
        .last_minimap
        .is_none_or(|(_, f, _, _)| (f - facing).abs() >= 1.0_f32.to_radians());
    if redraw {
        let prev_facing = overlay.last_minimap.map_or(facing, |(_, f, _, _)| f);
        overlay.last_minimap = Some((
            player_feet,
            if rotated { facing } else { prev_facing },
            overlay.map_page,
            overlay.minimap_zoom,
        ));
        let page = overlay
            .area_map
            .as_ref()
            .zip(overlay.map_page)
            .and_then(|(cached, i)| cached.page(i));
        let mini = overlay
            .area_map
            .as_ref()
            .zip(overlay.map_page)
            .and_then(|(cached, i)| cached.mini_window(i, player_feet, range));
        let image = render_minimap(
            page.as_ref(),
            mini.as_ref(),
            player_feet,
            range,
            &mut locals.minimap_scratch,
        );
        overlay.thread.set_dynamic_image("img://rtt_minimap", image);
        let (min_x, min_z) = (player_feet.x - range, player_feet.z - range);
        let (max_x, max_z) = (player_feet.x + range, player_feet.z + range);
        // The world rectangle the picture covers. The minimap's container
        // (`MapContainer`) takes its bounds only from the `Map` window's
        // `setMinimapBounds(minX, maxX, minZ, maxZ)`, which passes them on
        // as `setBounds(minX, minZ, maxX, maxZ)`; without them it cannot
        // place a single icon. `MapDataProvider` keeps its own copy from
        // `onSetMiniMapBounds(minX, minZ, maxX, maxZ)`.
        overlay.thread.invoke_function(
            "setMinimapBounds",
            vec![
                Value::Number(f64::from(min_x)),
                Value::Number(f64::from(max_x)),
                Value::Number(f64::from(min_z)),
                Value::Number(f64::from(max_z)),
            ],
        );
        overlay.thread.invoke(
            "onSetMiniMapBounds",
            vec![
                Value::Number(f64::from(min_x)),
                Value::Number(f64::from(min_z)),
                Value::Number(f64::from(max_x)),
                Value::Number(f64::from(max_z)),
            ],
        );
    } else if rotated && let Some((feet, _, page, zoom)) = overlay.last_minimap {
        overlay.last_minimap = Some((feet, facing, page, zoom));
    }
    if redraw || rotated {
        // The arrow's turn. The HUD's `MapContainer.setPlayerRotationY`
        // turns the arrow by minus the angle it is given (the game's yaw
        // turns the other way from screen clockwise), so the facing yaw (0
        // along -z, growing toward +x, which is clockwise on the north-up
        // map) goes negated.
        overlay.thread.invoke_function(
            "setPlayerRotationY",
            vec![Value::Number(f64::from(-facing.to_degrees()))],
        );
    }

    marks.0.mark("minimap");
    // 4. Character Sheet summary tooltips from live sim stats & equipped gear.
    // The sheet's force alignment ring: the points the conversation
    // choices gave, in SWTOR's tiers.
    if let (Some(inst), Some(cat)) = (
        install.as_deref().map(|i| &*i.0),
        catalog.as_deref().map(|c| &*c.0),
    ) {
        let points = game.world.quests.alignment();
        if overlay.last_alignment != Some(points) {
            let tiers = super::alignment::tiers(inst, cat);
            if overlay.last_alignment.is_none() {
                flash_hud::set_answer("getsAllAlignmentTiers", tiers.answer());
            }
            for (field, value) in super::alignment::player_fields(tiers, points.0, points.1) {
                overlay
                    .thread
                    .set_variable("as.VariablesPlayer.alignmentData", field, value);
            }
            overlay
                .thread
                .invoke("onChangedPlayerAlignment", Vec::new());
            overlay
                .thread
                .invoke("onChangedPlayerAlignmentTier", Vec::new());
            overlay.last_alignment = Some(points);
        }
    }
    // The played discipline, for the windows that name it.
    let lstate = crate::charselect::current_loadout_state(
        game.menu.gameplay.loadout,
        game.menu.gameplay.discipline,
        game.menu.gameplay.utilities,
    );
    let own_styles = [&lstate.first_style, &lstate.second_style].map(|s| s.as_deref());
    if let (Some(inst), Some(cat)) = (install.as_deref(), catalog.as_deref()) {
        let chosen = game.menu.gameplay.chosen();
        let pick = (chosen.advanced, chosen.key);
        let origin = crate::charselect::origin_key().unwrap_or(game.menu.gameplay.loadout_key());
        if overlay.last_discipline != Some(pick)
            && let Some(info) = super::discipline::active_info(&inst.0, &cat.0, pick.0, pick.1)
            && let Some(styles) = super::discipline::combat_styles(
                &inst.0,
                &cat.0,
                origin,
                chosen,
                own_styles,
                lstate.second_style_unlocked,
            )
            .or_else(|| {
                // A kit from the other faction or kind: its own class's.
                let kit = game.menu.gameplay.loadout_key();
                super::discipline::combat_styles(
                    &inst.0,
                    &cat.0,
                    kit,
                    chosen,
                    own_styles,
                    lstate.second_style_unlocked,
                )
            })
        {
            flash_hud::set_answer("getsActiveDisciplineInfo", info);
            // The COMBAT STYLE tab: the styles the origin can take, the
            // one fought as, and each one's disciplines.
            flash_hud::set_answer("getsAvailableCombatStyles", styles.styles);
            for (id, list) in styles.disciplines {
                flash_hud::set_answer(
                    &format!("getsDisciplineSelectionInfoByAdvancedClass:{id}"),
                    list,
                );
            }
            overlay.thread.set_variable(
                "as.VariablesPlayer.playerClass",
                "advClassId",
                Value::Number(styles.active),
            );
            overlay.last_discipline = Some(pick);
        }
        // The Ability Tree window's answers: the discipline's utility rows,
        // and the choice picked at each unlock tier.
        let tree_key = (
            game.menu.gameplay.utilities,
            game.menu.gameplay.loadout,
            game.menu.gameplay.discipline,
        );
        if overlay.last_ability_tree != Some(tree_key)
            && let Some(answers) = super::discipline::ability_tree_answers(
                &inst.0,
                &cat.0,
                pick.0,
                pick.1,
                &game.menu.gameplay.utilities,
            )
        {
            for (key, value) in answers {
                flash_hud::set_answer(&key, value);
            }
            if let Some(utilities) = super::discipline::loadout_utilities_answer(
                &inst.0,
                &cat.0,
                pick.0,
                pick.1,
                &game.menu.gameplay.utilities,
            ) {
                flash_hud::set_answer("getsPlayerLoadoutDisciplineUtilities", utilities);
            }
            overlay.last_ability_tree = Some(tree_key);
        }
        flash_hud::set_answer(
            "getsDisciplineModifyStatus",
            super::discipline::modify_status_answer(),
        );
        flash_hud::set_answer(
            "getsDisciplineAbandonCost",
            super::discipline::abandon_cost_answer(),
        );
        flash_hud::set_answer(
            "getsDisciplineWindowInfo",
            super::discipline::window_info_answer(),
        );
    }

    if game.world.unit(viewer::PLAYER).is_some() {
        let discipline = game.menu.gameplay.discipline_label();
        let loadout = game.menu.gameplay.loadout_name();
        let level = overlay.player_level.max(1);
        // The sheet names the character's origin (a Jedi Knight fighting
        // with a Sith Warrior kit is a Jedi Knight); the kit is its loadout.
        let class = crate::charselect::origin_label().unwrap_or(loadout);
        // The combat style (advanced class) the kit fights as: SWTOR's
        // `setPlayerClass` carries it (the unit frame's class line, the
        // sheet's GEAR header); the origin is `getsOriginClassName`'s.
        let style = game.menu.gameplay.chosen().advanced_name;
        let name = crate::story::player_name();
        if !crate::charselect::active() && overlay.last_origin_answer.as_deref() != Some(class) {
            overlay.last_origin_answer = Some(class.to_string());
            flash_hud::set_answer("getsOriginClassName", Value::String(class.to_string()));
        }
        // The title popup and other windows ask for the name the unit
        // frame shows; with no title chosen it is the name alone.
        if !crate::charselect::active() && overlay.last_name_answer.as_deref() != Some(&name) {
            overlay.last_name_answer = Some(name.clone());
            for call in ["getsPlayerName", "getsPlayerNameWithTitle"] {
                flash_hud::set_answer(call, Value::String(name.clone()));
            }
        }
        inventory.ensure_seeded(
            loadout,
            level,
            install.as_deref().map(|i| &*i.0),
            catalog.as_deref().map(|c| &*c.0),
        );
        let avg_rating = inventory.average_item_rating();
        let total_armor = inventory.total_armor_rating();
        // Another combat style renames the class the header shows.
        if overlay
            .last_char_sheet_key
            .as_ref()
            .is_some_and(|k| k.2 != discipline)
        {
            inventory.dirty = true;
        }
        // What the player wears sets their combat numbers: every worn
        // item's stats through the game's curves, with the combat tables;
        // the armour alone without them.
        // The level the player's kit was armed at: the character's own in
        // an area, or the area's limit under level sync; the arena's in
        // practice.
        let combat_level = match game.stats_level {
            0 => level.clamp(1, u32::from(swtor_world::arsenal::MAX_LEVEL)) as u8,
            armed => armed.clamp(1, swtor_world::arsenal::MAX_LEVEL),
        };
        let level_changed = overlay
            .last_char_sheet_key
            .as_ref()
            .is_none_or(|k| k.0 != level)
            || overlay.last_combat_level != combat_level;
        if level_changed {
            inventory.dirty = true;
        }
        overlay.last_combat_level = combat_level;
        let sheet_stale = match crate::armory::player_sheet() {
            Some((ratings, _)) => ratings.level != combat_level,
            None => true,
        };
        if inventory.dirty || level_changed || sheet_stale {
            let mainhand_rec = inventory.equipped
                [crate::flash::inventory_ui::SLOT_MAIN_HAND as usize - 1]
                .as_ref()
                .and_then(|it| inventory.item_records.get(&it.id).cloned());
            let mainhand_changed = crate::armory::set_equipped_mainhand_record(mainhand_rec);
            if mainhand_changed
                && let (Some(armory), Some(install)) = (armory.as_deref(), install.as_deref())
            {
                let loadout_idx = game.menu.gameplay.loadout;
                let dis_key = game.menu.gameplay.discipline_key().to_string();
                // The character's own level: arming applies level sync.
                let own_level = match game.kit_level {
                    0 => combat_level,
                    own => own,
                };
                crate::armory::arm_player(
                    &mut game,
                    armory,
                    &install.0,
                    loadout_idx,
                    &dis_key,
                    Some(own_level),
                );
            }
            match (armory.as_deref(), install.as_deref(), catalog.as_deref()) {
                (Some(armory), Some(install), Some(catalog)) => {
                    let gear = crate::armory::gear_of(
                        armory,
                        &install.0,
                        &catalog.0,
                        &inventory.equipped_records(),
                        crate::armory::player_armor_weight(
                            game.menu.gameplay.loadout,
                            &game.menu.gameplay.discipline_label(),
                        ),
                        total_armor,
                    );
                    crate::armory::sync_player_gear(&mut game, armory, gear, combat_level);
                }
                _ => crate::armory::sync_player_armor(&mut game, total_armor, combat_level),
            }
            crate::armory::sync_equipped_gear_auras(&mut game, &inventory, combat_level);
        }
        let me = game.world.unit(viewer::PLAYER).unwrap();
        let cs_changed = inventory.dirty
            || match overlay.last_char_sheet_key.as_ref() {
                Some(k) => {
                    k.0 != level
                        || k.1 != loadout
                        || k.2 != discipline
                        || k.3 != me.hp / 100
                        || k.4 != me.max_hp / 100
                        || k.5 != me.resource.current / 100
                        || k.6 != me.resource.max / 100
                        || k.7 != me.stats.bonus_damage
                        || k.8 != me.stats.bonus_healing
                }
                None => true,
            };
        if cs_changed {
            // The Loadouts tab: multi-slot loadouts and active loadout info.
            flash_hud::set_answer(
                "getsPlayerLoadouts",
                super::discipline::loadouts_answer_from_state(&lstate, avg_rating),
            );
            flash_hud::set_answer(
                "getsPlayerActiveLoadout",
                super::discipline::active_loadout_answer(&lstate, avg_rating),
            );
            flash_hud::set_answer(
                "getsPlayerActiveLoadoutName",
                Value::String(super::discipline::active_loadout_name(&lstate)),
            );
            overlay.thread.invoke("updatePlayersLoadouts", Vec::new());
            overlay.last_char_sheet_key = Some((
                level,
                loadout.to_string(),
                discipline.to_string(),
                me.hp / 100,
                me.max_hp / 100,
                me.resource.current / 100,
                me.resource.max / 100,
                me.stats.bonus_damage,
                me.stats.bonus_healing,
            ));
            // SWTOR's four stat blocks and their tooltips, from the
            // numbers the fight uses (`char_stats`).
            let mut inputs = super::char_stats::Inputs::from_unit(me, u32::from(combat_level));
            inputs.armour_rating = f64::from(total_armor);
            if let Some((ratings, sheet)) = crate::armory::player_sheet() {
                inputs.ratings = ratings;
                inputs.armour_rating = f64::from(ratings.armour);
                inputs.alacrity = f64::from(sheet.alacrity_percent);
            }
            if let Some(armory) = armory.as_deref() {
                use swtor_world::combat::{Attacker, Kind};
                let key = armory.keys.key(Attacker::Player);
                let at = i64::from(combat_level);
                inputs.standard_damage = armory.tables.at(Kind::Damage, key, at).map(|v| v as f64);
                inputs.standard_healing =
                    armory.tables.at(Kind::Healing, key, at).map(|v| v as f64);
            }
            let rated = super::char_stats::numbers(&inputs);
            overlay.sheet_inputs = Some(inputs);
            let [
                damage_tooltip,
                survivability_tooltip,
                support_tooltip,
                item_rating_tooltip,
            ] = super::char_stats::tooltips(&inputs, avg_rating);
            let player_weight = crate::armory::player_armor_weight(
                game.menu.gameplay.loadout,
                &game.menu.gameplay.discipline_label(),
            );
            let max_tier = if player_weight == fmt_swtor::gom::known::ARMOR_HEAVY_STANDARD
                || player_weight == fmt_swtor::gom::known::ARMOR_HEAVY
            {
                3u8
            } else if player_weight == fmt_swtor::gom::known::ARMOR_MEDIUM {
                2u8
            } else {
                1u8
            };
            let has_armor_proficiency = inventory.equipped.iter().flatten().all(|entry| {
                match inventory
                    .item_armor_types
                    .get(&entry.id)
                    .map(String::as_str)
                {
                    Some("Heavy Armor") => max_tier >= 3,
                    Some("Medium Armor") => max_tier >= 2,
                    _ => true,
                }
            });
            let char_sheet = flash_hud::panels::CharacterSheetInfo {
                level_tooltip: format!("Level {level} {class} ({discipline})"),
                damage_tooltip,
                survivability_tooltip,
                support_tooltip,
                item_rating_tooltip,
                damage_stat: super::char_stats::grouped(rated.damage),
                survivability_stat: super::char_stats::grouped(rated.survivability),
                support_stat: super::char_stats::grouped(rated.support),
                item_rating_stat: format!("{avg_rating}"),
                hide_helmet: inventory.hide_helmet,
                unify_colors: inventory.unify_colors,
                dark_side_corruption: inventory.dark_side_corruption,
                has_armor_proficiency,
            };
            // The Details popup's rows: `as.VariablesPlayer`'s fields, then
            // the invokes that mark its lists stale.
            for (field, value) in super::char_stats::detail_fields(&inputs) {
                overlay.thread.set_variable(
                    super::char_stats::field_home(&field),
                    &field,
                    value.clone(),
                );
                let (name, args) = super::char_stats::detail_field_invoke(&field, value);
                overlay.thread.invoke(&name, args);
            }
            if overlay.last_char_sheet != char_sheet {
                overlay.thread.set_char_sheet(char_sheet.clone());
                overlay.last_char_sheet = char_sheet;
            }
        }

        if inventory.dirty {
            inventory.sync_character_sheet(
                &overlay.thread,
                &name,
                style,
                level,
                &overlay.last_char_sheet,
            );
            inventory.dirty = false;
        }

        // 5. Delayed panel-data replay after a lazy panel SWF loads and
        //    registers its invoke listeners (two pulses so nested child panels
        //    such as CharacterSheet -> Inventory also receive data).
        let now = std::time::Instant::now();
        let mut due = opening_panel;
        if overlay.panel_sync_due.is_some_and(|t| now >= t) {
            overlay.panel_sync_due = None;
            due = true;
        }
        if overlay.panel_sync_follow_up.is_some_and(|t| now >= t) {
            overlay.panel_sync_follow_up = None;
            due = true;
        }
        if due {
            overlay.thread.invoke(
                "setZoneName",
                vec![
                    Value::String(overlay.last_map_info.area_name.clone()),
                    Value::Bool(false),
                ],
            );
            overlay.thread.invoke(
                "setCurrentMapID",
                vec![Value::String(overlay.last_map_info.area_id.clone())],
            );
            overlay.thread.invoke(
                "setLocalMapID",
                vec![Value::String(overlay.last_map_info.area_id.clone())],
            );
            overlay.thread.invoke_function(
                "setPlayerPosition",
                vec![
                    Value::Number(f64::from(pos.0)),
                    Value::Number(f64::from(pos_y)),
                    Value::Number(f64::from(pos.1)),
                ],
            );
            overlay.thread.invoke(
                "setInventoryCapacity",
                vec![Value::Number(inventory.bag_used() as f64)],
            );
            overlay.thread.invoke(
                "setInventoryMaxCapacity",
                vec![Value::Number(inventory.bag_capacity as f64)],
            );
            overlay.thread.invoke(
                "setQuestCapacity",
                vec![Value::Number(overlay.last_missions.len() as f64)],
            );
            overlay
                .thread
                .invoke("setQuestMaxCapacity", vec![Value::Number(25.0)]);
            inventory.sync_character_sheet(
                &overlay.thread,
                &name,
                style,
                level,
                &overlay.last_char_sheet,
            );
            // Replay live map markers when panels finish lazy-loading.
            overlay.last_map_notes_hash = 0;
            overlay.thread.replay_missions(PLAYER_ID);
        }
    }

    marks.0.mark("sheet and replay");
    // 6. Disciplines, Abilities tab data, and Codex data backed by the install's records.
    let ability_book_dirty = crate::experience::take_ability_book_dirty();
    if (overlay.last_discipline_loadout != Some(game.menu.gameplay.loadout) || ability_book_dirty)
        && let (Some(inst), Some(cat)) = (install.as_deref(), catalog.as_deref())
        && let Some(roster) = super::discipline::roster(&inst.0, &cat.0)
    {
        overlay.last_discipline_loadout = Some(game.menu.gameplay.loadout);
        let list = panel_data::build_discipline_entries(roster, game.menu.gameplay.loadout_key());
        overlay.thread.set_disciplines(list);
    }
    if let Some(cat) = catalog.as_deref()
        && let Some((cats, entries)) = step_codex_task(
            &mut locals.codex_task,
            &mut overlay.last_codex_area,
            wanted_area_name,
            |area_name| {
                let cat = cat.0.clone();
                let area_name = area_name.to_string();
                bevy::tasks::AsyncComputeTaskPool::get().spawn(async move {
                    let names = cat.names_starting_with("cdx.");
                    panel_data::build_codex_from_names(&names, &area_name)
                })
            },
        )
    {
        overlay.thread.set_codex(cats, entries);
        overlay.thread.invoke("onCodexLoaded", Vec::new());
    }

    marks.0.mark("disciplines and codex");
    // 7. The area map's and minimap's icons: the area's notes on the page
    // the player is on, the held missions' notes and the NPCs they send
    // the player to (`map_markers`).
    {
        use std::hash::{Hash, Hasher};
        let level = i64::from(overlay.player_level.max(1));
        let missions_ref = quest_index.as_deref().and_then(|qi| qi.missions.as_ref());
        // The NPCs' icons, worked out again only when what decides them
        // changed: the mission log (`missions_hash`), what NPCs offer, who
        // is phased out, and the level.
        let npc_key = {
            let mut h = std::collections::hash_map::DefaultHasher::new();
            missions_hash.hash(&mut h);
            level.hash(&mut h);
            givers.as_deref().map(|g| g.generation()).hash(&mut h);
            missions_ref.is_some().hash(&mut h);
            game.npcs.len().hash(&mut h);
            for npc in &game.npcs {
                npc.phased_out.hash(&mut h);
            }
            h.finish()
        };
        let input_key = map_markers_input_key(
            area_changed,
            map_loaded,
            page_changed || world_page_changed,
            overlay.map_page,
            viewed_world_page,
            missions_hash,
            npc_key,
            taxis.as_deref().map(|t| t.generation()),
            &game,
            &walk,
        );
        let notes = overlay
            .area_map
            .as_ref()
            .map_or(&[][..], |c| c.notes.as_slice());
        let maps_ref = overlay.area_map.as_ref().map(|c| &c.maps);
        if area_changed
            || map_loaded
            || page_changed
            || world_page_changed
            || locals.marker_cache.last_input_key != Some(input_key)
        {
            let page = overlay
                .area_map
                .as_ref()
                .zip(overlay.map_page)
                .and_then(|(cached, i)| cached.maps.page_tags(i));
            // Living foes, and the objects still to destroy: a "Destroy the …"
            // task's area spans its objects as a hunt's spans its foes.
            let mut foes: Vec<(&str, Vec3)> =
                Vec::with_capacity(game.foe_records.len() + game.interactables.len());
            for (id, record) in &game.foe_records {
                let Some(u) = game.world.unit(*id).filter(|u| u.alive()) else {
                    continue;
                };
                let at = walk
                    .foes
                    .get(id)
                    .map(|f| viewer::area_to_bevy(f.motion.feet))
                    .unwrap_or_else(|| viewer::to_bevy(u.position));
                foes.push((record.as_str(), at));
            }
            for i in &game.interactables {
                if i.destroys
                    && !i.phased_out
                    && !i.restricted
                    && !game.destroyed_objects.contains(&i.id)
                {
                    foes.push((i.record.as_str(), Vec3::from(i.position)));
                }
            }
            let knows_taxi = |id: u64| taxis.as_deref().is_none_or(|t| t.knows(id));
            let origin = viewer::run_env::var("OPENHERO_CLASS").ok();
            let offers = |npc: &viewer::Npc| {
                givers
                    .as_deref()
                    .map(|g| g.offers(npc).to_vec())
                    .unwrap_or_default()
            };
            // Where placed things stand, by spawner, encounter and record.
            let mut spots: Vec<(&str, Vec3)> = Vec::with_capacity(
                game.npcs.len() + game.foe_spawners.len() * 2 + game.interactables.len(),
            );
            for n in &game.npcs {
                if !n.phased_out {
                    spots.push((n.record.as_str(), viewer::to_bevy(n.position)));
                }
            }
            for (id, (spawner, encounter)) in &game.foe_spawners {
                if let Some(u) = game.world.unit(*id).filter(|u| u.alive()) {
                    let at = viewer::to_bevy(u.position);
                    spots.push((spawner.as_str(), at));
                    if let Some(e) = encounter {
                        spots.push((e.as_str(), at));
                    }
                }
            }
            for i in &game.interactables {
                if !i.phased_out && !i.restricted && !game.destroyed_objects.contains(&i.id) {
                    spots.push((i.record.as_str(), Vec3::from(i.position)));
                }
            }
            let live = map_markers::Live {
                spots: &spots,
                offers: &offers,
                level,
                notes,
                maps: maps_ref,
                page_index: overlay.map_page,
                page: page.as_deref(),
                missions: missions_ref,
                log: &game.world.quests,
                untracked_quests: &overlay.untracked_quests,
                npcs: &game.npcs,
                foes: &foes,
                knows_taxi: &knows_taxi,
                class: origin.as_deref().map(swtor_world::map_notes::class_folder),
            };
            if locals.npc_icons.0 != Some(npc_key) {
                locals.npc_icons.1 = map_markers::npc_markers(&live);
                locals.npc_icons.0 = Some(npc_key);
            }
            let (world, mini) = if viewed_world_page == overlay.map_page {
                map_markers::collect_with_npcs(&live, &locals.npc_icons.1)
            } else {
                let (_, mini) = map_markers::collect_with_npcs(&live, &locals.npc_icons.1);
                let world_tags = viewed_world_page.and_then(|i| maps_ref?.page_tags(i));
                let world_live = map_markers::Live {
                    page_index: viewed_world_page,
                    page: world_tags.as_deref(),
                    ..live
                };
                let (world, _) = map_markers::collect_with_npcs(&world_live, &locals.npc_icons.1);
                (world, mini)
            };
            let hash = map_markers_output_hash(&world, &mini);
            locals.marker_cache.last_input_key = Some(input_key);
            locals.marker_cache.world = world;
            locals.marker_cache.mini = mini;
            locals.marker_cache.notes_hash = hash;
        }
        if area_changed
            || map_loaded
            || page_changed
            || world_page_changed
            || overlay.last_map_notes_hash == 0
            || locals.marker_cache.notes_hash != overlay.last_map_notes_hash
        {
            // Each note's label (`getsMapNoteText`): a taxi pad's terminal name,
            // else the note's own text (an area label's name).
            let note_labels: std::collections::HashMap<u32, String> = notes
                .iter()
                .filter_map(|n| {
                    let terminal = n
                        .taxi
                        .and_then(|id| taxis.as_deref()?.name_of(id))
                        .map(str::to_string);
                    let label = terminal.or_else(|| n.text.clone())?;
                    Some((map_markers::note_id(n.id), label))
                })
                .collect();
            // What the icons ask the game for. Hovering an icon asks
            // `getsMapNoteData(id)` for its tooltip, which `MapIcon` reads
            // as an array: title, description and a timer (0, none). A
            // hunting ground's radius travels with the note itself
            // (`m_huntingArea`, `onSetMapNotes`). Area labels ask
            // `getsMapNoteText(id)` for their text.
            let data_entries = locals
                .marker_cache
                .mini
                .iter()
                .chain(locals.marker_cache.world.iter())
                .map(|m| {
                    let (title, detail) = m.tooltip.clone().unwrap_or_else(|| {
                        (
                            note_labels.get(&m.id).cloned().unwrap_or_default(),
                            String::new(),
                        )
                    });
                    (
                        format!("getsMapNoteData:{}", m.id),
                        Value::List(vec![
                            Value::String(title),
                            Value::String(detail),
                            Value::Number(0.0),
                        ]),
                    )
                });
            let text_entries = note_labels.iter().map(|(id, label)| {
                (
                    format!("getsMapNoteText:{id}"),
                    Value::String(label.clone()),
                )
            });
            flash_hud::set_answers_batch(data_entries.chain(text_entries));
            overlay.last_map_notes_hash = locals.marker_cache.notes_hash;

            let world_args = panel_data::build_map_notes_args(&locals.marker_cache.world);
            let mini_args = panel_data::build_map_notes_args(&locals.marker_cache.mini);
            overlay.thread.invoke("onClearMiniMapNotes", Vec::new());
            overlay.thread.invoke("onClearMapNotes", Vec::new());
            if !mini_args.is_empty() {
                overlay.thread.invoke("onSetMiniMapNotes", mini_args);
            }
            if !world_args.is_empty() {
                overlay.thread.invoke("onSetMapNotes", world_args);
            }
        }
    }

    // The panel events waited for their data. They go out in the same batch
    // the HUD drains before it ticks, so the window's first drawn frame
    // already holds it.
    marks.0.mark("map markers");
    overlay.flush_panel_events();
}

/// `sync_panels`' section timings, said when a sync was slow.
struct SyncMarks(crate::armory::Marks);

impl Drop for SyncMarks {
    fn drop(&mut self) {
        if viewer_bodies::hitch_log() && self.0.started.elapsed().as_secs_f64() > 0.012 {
            eprintln!("{}", self.0.line("flash::sync_panels"));
        }
    }
}

#[cfg(test)]
mod r4_tests {
    use super::*;

    fn test_game_and_walk() -> (crate::Game, crate::Walk, usize, usize) {
        let mut game = crate::config::new_game(false);
        let foe_idx = game.world.units.len();
        game.world.units.push(sim::Unit::new(
            play::EntityId(10_000),
            100,
            [1000, 2000, 0],
            true,
        ));
        let spawner_idx = game.world.units.len();
        game.world.units.push(sim::Unit::new(
            play::EntityId(20_000),
            100,
            [3000, 4000, 0],
            true,
        ));
        game.foe_records
            .insert(play::EntityId(10_000), "npc.tython.raider".into());
        game.foe_spawners.insert(
            play::EntityId(20_000),
            ("spn.tython.camp".into(), Some("enc.tython.camp".into())),
        );
        (game, crate::Walk::default(), foe_idx, spawner_idx)
    }

    #[test]
    fn map_markers_input_key_invalidates_on_foe_death_movement_spawner_and_taxi_gen() {
        let (mut game, walk, foe_idx, spawner_idx) = test_game_and_walk();
        let base = map_markers_input_key(
            false,
            false,
            false,
            Some(0),
            Some(0),
            1,
            2,
            Some(0),
            &game,
            &walk,
        );

        // Identical state keeps identical key.
        assert_eq!(
            map_markers_input_key(
                false,
                false,
                false,
                Some(0),
                Some(0),
                1,
                2,
                Some(0),
                &game,
                &walk
            ),
            base
        );

        // Sub-quantized (<1 m) jitter keeps key stable.
        game.world.units[foe_idx].position[0] = 1020; // +0.2 m
        assert_eq!(
            map_markers_input_key(
                false,
                false,
                false,
                Some(0),
                Some(0),
                1,
                2,
                Some(0),
                &game,
                &walk
            ),
            base
        );

        // Foe movement past quantized boundary invalidates key.
        game.world.units[foe_idx].position[0] = 1500; // +5 m
        let moved = map_markers_input_key(
            false,
            false,
            false,
            Some(0),
            Some(0),
            1,
            2,
            Some(0),
            &game,
            &walk,
        );
        assert_ne!(moved, base);

        // Foe death invalidates key.
        game.world.units[foe_idx].hp = 0;
        let dead = map_markers_input_key(
            false,
            false,
            false,
            Some(0),
            Some(0),
            1,
            2,
            Some(0),
            &game,
            &walk,
        );
        assert_ne!(dead, moved);

        // Spawner unit death/change invalidates key.
        game.world.units[spawner_idx].hp = 0;
        let spawner_dead = map_markers_input_key(
            false,
            false,
            false,
            Some(0),
            Some(0),
            1,
            2,
            Some(0),
            &game,
            &walk,
        );
        assert_ne!(spawner_dead, dead);

        // Taxi generation bump invalidates key.
        let taxi_bumped = map_markers_input_key(
            false,
            false,
            false,
            Some(0),
            Some(0),
            1,
            2,
            Some(1),
            &game,
            &walk,
        );
        assert_ne!(taxi_bumped, spawner_dead);
    }

    // In the two tests below each task waits until its sender is dropped, so
    // it cannot finish before the test has looked at it.
    #[test]
    fn async_codex_drops_stale_area_task_without_setting_last_area() {
        bevy::tasks::AsyncComputeTaskPool::get_or_init(bevy::tasks::TaskPool::new);
        let mut task: CodexTask = None;
        let mut last_area: Option<String> = None;

        // Spawn slow task for AreaA.
        let (tx_a, rx_a) = std::sync::mpsc::channel::<()>();
        let out = step_codex_task(&mut task, &mut last_area, "Tython", |area| {
            let area = area.to_string();
            bevy::tasks::AsyncComputeTaskPool::get().spawn(async move {
                let _ = rx_a.recv();
                panel_data::build_codex_from_names(&["cdx.locations.tython.gnarls".into()], &area)
            })
        });
        assert!(out.is_none());
        assert_eq!(last_area, None);
        assert_eq!(task.as_ref().map(|(a, _)| a.as_str()), Some("Tython"));

        // Area changes to Korriban before Tython completes: Tython task is dropped.
        let (tx_b, rx_b) = std::sync::mpsc::channel::<()>();
        let out_b = step_codex_task(&mut task, &mut last_area, "Korriban", |area| {
            let area = area.to_string();
            bevy::tasks::AsyncComputeTaskPool::get().spawn(async move {
                let _ = rx_b.recv();
                panel_data::build_codex_from_names(
                    &["cdx.locations.korriban.academy".into()],
                    &area,
                )
            })
        });
        assert_eq!(task.as_ref().map(|(a, _)| a.as_str()), Some("Korriban"));
        drop((tx_a, tx_b));

        // Poll until Korriban finishes; only Korriban sets last_codex_area.
        let mut result = out_b;
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
        while result.is_none() && std::time::Instant::now() < deadline {
            std::thread::sleep(std::time::Duration::from_millis(1));
            result = step_codex_task(&mut task, &mut last_area, "Korriban", |_| {
                unreachable!("should not respawn while matching task runs")
            });
        }
        let (cats, entries) = result.expect("korriban codex completed");
        assert_eq!(last_area.as_deref(), Some("Korriban"));
        assert!(!cats.is_empty());
        assert!(entries.iter().any(|e| e.title == "Academy"));
    }

    #[test]
    fn async_codex_rapid_a_to_b_to_a_switch_handles_pending_and_cached_states() {
        bevy::tasks::AsyncComputeTaskPool::get_or_init(bevy::tasks::TaskPool::new);

        // Case 1: last_codex_area starts None; A -> B -> A before completion ends on A.
        let mut task: CodexTask = None;
        let mut last_area: Option<String> = None;
        let (tx_a1, rx_a1) = std::sync::mpsc::channel::<()>();
        assert!(
            step_codex_task(&mut task, &mut last_area, "AreaA", |area| {
                let area = area.to_string();
                bevy::tasks::AsyncComputeTaskPool::get().spawn(async move {
                    let _ = rx_a1.recv();
                    panel_data::build_codex_from_names(&["cdx.locations.a.one".into()], &area)
                })
            })
            .is_none()
        );
        let (tx_b, rx_b) = std::sync::mpsc::channel::<()>();
        assert!(
            step_codex_task(&mut task, &mut last_area, "AreaB", |area| {
                let area = area.to_string();
                bevy::tasks::AsyncComputeTaskPool::get().spawn(async move {
                    let _ = rx_b.recv();
                    panel_data::build_codex_from_names(&["cdx.locations.b.one".into()], &area)
                })
            })
            .is_none()
        );
        assert_eq!(task.as_ref().map(|(a, _)| a.as_str()), Some("AreaB"));
        let (tx_a2, rx_a2) = std::sync::mpsc::channel::<()>();
        let out_a2 = step_codex_task(&mut task, &mut last_area, "AreaA", |area| {
            let area = area.to_string();
            bevy::tasks::AsyncComputeTaskPool::get().spawn(async move {
                let _ = rx_a2.recv();
                panel_data::build_codex_from_names(&["cdx.locations.a.two".into()], &area)
            })
        });
        assert_eq!(task.as_ref().map(|(a, _)| a.as_str()), Some("AreaA"));
        drop((tx_a1, tx_b, tx_a2));

        let mut res = out_a2;
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
        while res.is_none() && std::time::Instant::now() < deadline {
            std::thread::sleep(std::time::Duration::from_millis(1));
            res = step_codex_task(&mut task, &mut last_area, "AreaA", |_| {
                unreachable!("matching AreaA task already in flight")
            });
        }
        let (_, entries) = res.expect("AreaA codex completed");
        assert_eq!(last_area.as_deref(), Some("AreaA"));
        assert!(entries.iter().any(|e| e.title == "Two"));

        // Case 2: last_codex_area is already Some("AreaA"); A -> B (pending) -> A cancels B without respawning A.
        let (tx_b2, rx_b2) = std::sync::mpsc::channel::<()>();
        assert!(
            step_codex_task(&mut task, &mut last_area, "AreaB", |area| {
                let area = area.to_string();
                bevy::tasks::AsyncComputeTaskPool::get().spawn(async move {
                    let _ = rx_b2.recv();
                    panel_data::build_codex_from_names(&["cdx.locations.b.two".into()], &area)
                })
            })
            .is_none()
        );
        assert_eq!(task.as_ref().map(|(a, _)| a.as_str()), Some("AreaB"));
        assert!(
            step_codex_task(&mut task, &mut last_area, "AreaA", |_| {
                unreachable!("AreaA is already loaded in last_codex_area")
            })
            .is_none()
        );
        assert!(task.is_none(), "stale AreaB task must be dropped");
        assert_eq!(last_area.as_deref(), Some("AreaA"));
        drop(tx_b2);
    }

    #[test]
    fn map_markers_input_key_boundary_quantization_spawner_move_and_area_switch_same_len() {
        let (mut game, mut walk, foe_idx, spawner_idx) = test_game_and_walk();
        // Add identical-length interactables to verify area_changed distinguishes equal-len areas.
        game.interactables.push(play::interact::Interactable {
            id: 1,
            name: "Console".into(),
            record: "plc.area_a.console".into(),
            kind: play::interact::InteractableKind::Terminal,
            position: [0.0, 0.0, 0.0],
            reach_m: 3.0,
            channel_ms: 0,
            destroys: false,
            use_ability: None,
            restricted: false,
            phased_out: false,
            closed: false,
            collider_index: None,
        });

        // Quantization uses `(x * 0.5).round()`, which switches at x = 1.0 m (0.495 -> 0, 0.505 -> 1).
        game.world.units[foe_idx].position = [98, 0, 0]; // x = 0.98 m -> qx = 0
        let k_before = map_markers_input_key(
            false,
            false,
            false,
            Some(0),
            Some(0),
            1,
            2,
            Some(0),
            &game,
            &walk,
        );
        game.world.units[foe_idx].position = [102, 0, 0]; // x = 1.02 m -> qx = 1
        let k_after = map_markers_input_key(
            false,
            false,
            false,
            Some(0),
            Some(0),
            1,
            2,
            Some(0),
            &game,
            &walk,
        );
        assert_ne!(
            k_before, k_after,
            "crossing x*0.5 rounding threshold must invalidate"
        );

        // walk.foes overrides u.position and invalidates across threshold.
        walk.foes.insert(
            play::EntityId(10_000),
            viewer::FoeWalk {
                motion: viewer::collision::Motion {
                    feet: fmt_swtor::math::V3::new(0.98, 0.0, 0.0),
                    ..Default::default()
                },
                ..Default::default()
            },
        );
        let k_walk_a = map_markers_input_key(
            false,
            false,
            false,
            Some(0),
            Some(0),
            1,
            2,
            Some(0),
            &game,
            &walk,
        );
        walk.foes
            .get_mut(&play::EntityId(10_000))
            .unwrap()
            .motion
            .feet
            .x = 5.0;
        let k_walk_b = map_markers_input_key(
            false,
            false,
            false,
            Some(0),
            Some(0),
            1,
            2,
            Some(0),
            &game,
            &walk,
        );
        assert_ne!(k_walk_a, k_walk_b);

        // Spawner unit movement past threshold invalidates key.
        game.world.units[spawner_idx].position = [98, 0, 0];
        let k_spn_a = map_markers_input_key(
            false,
            false,
            false,
            Some(0),
            Some(0),
            1,
            2,
            Some(0),
            &game,
            &walk,
        );
        game.world.units[spawner_idx].position = [102, 0, 0];
        let k_spn_b = map_markers_input_key(
            false,
            false,
            false,
            Some(0),
            Some(0),
            1,
            2,
            Some(0),
            &game,
            &walk,
        );
        assert_ne!(k_spn_a, k_spn_b);

        // Area switch with same interactables.len() sets area_changed=true (distinct key + direct gate).
        let k_area_switched = map_markers_input_key(
            true,
            false,
            false,
            Some(0),
            Some(0),
            1,
            2,
            Some(0),
            &game,
            &walk,
        );
        assert_ne!(k_spn_b, k_area_switched);

        // output hash is never 0 so last_map_notes_hash == 0 always replays.
        assert_ne!(map_markers_output_hash(&[], &[]), 0);
    }

    #[test]
    fn r4_benchmarks_steady_state_map_markers_codex_collections_and_answers_batch() {
        use swtor_world::map_notes::AreaNote;
        use swtor_world::quests::{Mission, MissionStep, MissionTask, Missions};

        // 1. Steady-state map_markers vs dirty rebuild across 200 notes & 5,000 missions.
        let missions_vec: Vec<Mission> = (0..5_000u64)
            .map(|i| Mission {
                id: 0xe000_0000_0000_0000 + i,
                name: format!("qst.location.tython.m_{i:04}"),
                steps: vec![MissionStep {
                    branch: 1,
                    number: 1,
                    tasks: vec![MissionTask {
                        number: 1,
                        key: fmt_swtor::qst::task_key(1, 1, 1),
                        count: 1,
                        text: Some("Investigate".into()),
                        ..Default::default()
                    }],
                    ..Default::default()
                }],
                ..Default::default()
            })
            .collect();
        let missions = Missions::from_list(missions_vec);
        let mut log = sim::quests::Log::default();
        log.take(0xe000_0000_0000_0001);
        let notes: Vec<AreaNote> = (0..200u64)
            .map(|i| AreaNote {
                id: 1_000 + i,
                at: [i as f32 * 5.0, 0.0, 0.0],
                pages: vec!["map_tython_overworld".into()],
                record: format!("mpn.location.tython.folder_{i}.note_{i}"),
                icon: if i % 10 == 0 {
                    "Taxi".into()
                } else {
                    "Vendor".into()
                },
                hidden: false,
                hidden_on_minimap: false,
                offmap_arrow: false,
                breadcrumb_only: false,
                do_not_breadcrumb: false,
                show_ghosted: false,
                rotation_y: 0.0,
                text: Some(format!("Place {i}")),
                taxi: (i % 10 == 0).then_some(i),
                link_area: None,
                link_map: None,
                metadata_int: None,
                metadata_id: None,
            })
            .collect();
        let (game, walk, _, _) = test_game_and_walk();
        let overworld = vec!["map_tython_overworld".to_string()];
        let offers = |_: &viewer::Npc| Vec::new();
        let knows = |_: u64| false;
        let foes: Vec<(&str, Vec3)> = vec![("npc.tython.raider", Vec3::new(10.0, 0.0, 0.0))];
        let spots: Vec<(&str, Vec3)> = vec![("spn.tython.camp", Vec3::new(30.0, 0.0, 0.0))];
        let untracked = std::collections::HashSet::new();
        let live = map_markers::Live {
            notes: &notes,
            maps: None,
            page_index: None,
            page: Some(&overworld),
            missions: Some(&missions),
            log: &log,
            untracked_quests: &untracked,
            npcs: &[],
            foes: &foes,
            knows_taxi: &knows,
            class: Some("jedi_knight"),
            offers: &offers,
            level: 1,
            spots: &spots,
        };

        let t_dirty = std::time::Instant::now();
        let (world, mini) = map_markers::collect_with_npcs(&live, &[]);
        let dirty_us = t_dirty.elapsed().as_secs_f64() * 1e6;
        assert!(!world.is_empty() && !mini.is_empty());

        let t_steady = std::time::Instant::now();
        let mut acc = 0u64;
        for _ in 0..100 {
            acc ^= map_markers_input_key(
                false,
                false,
                false,
                Some(0),
                Some(0),
                1,
                2,
                Some(0),
                &game,
                &walk,
            );
        }
        let steady_us = (t_steady.elapsed().as_secs_f64() * 1e6) / 100.0;
        assert_ne!(acc, 1);

        // 2. Collections clone vs Arc::clone handoff timing.
        let mut col = flash_hud::collections::Collections::default();
        for i in 0..2_000u32 {
            col.items.push(flash_hud::collections::Item {
                id: i + 1,
                mtx_id: i + 10_000,
                key_name: format!("col.item.{i}"),
                pieces: vec![u64::from(i) + 1, u64::from(i) + 2],
                display: vec![u64::from(i) + 1],
            });
            col.looks.insert(
                u64::from(i) + 1,
                flash_hud::collections::Look {
                    name: format!("Collection Piece {i}"),
                    icon: "icn_test_piece".into(),
                    quality: 4,
                    description: "Representative collection item tooltip body.".into(),
                },
            );
        }
        let t_clone = std::time::Instant::now();
        let cloned = col.clone();
        let clone_us = t_clone.elapsed().as_secs_f64() * 1e6;
        let arc_col = std::sync::Arc::new(cloned);
        let t_arc = std::time::Instant::now();
        let shared = arc_col.clone();
        let arc_us = t_arc.elapsed().as_secs_f64() * 1e6;
        assert!(std::sync::Arc::ptr_eq(&arc_col, &shared));

        // 3. Codex sync build timing (3,000 cdx.* entries).
        let cdx_names: Vec<String> = (0..3_000)
            .map(|i| format!("cdx.locations.tython.entry_{i:04}"))
            .collect();
        let t_codex = std::time::Instant::now();
        let (cats, entries) = panel_data::build_codex_from_names(&cdx_names, "Tython");
        let codex_us = t_codex.elapsed().as_secs_f64() * 1e6;
        assert_eq!(cats.len(), 1);
        assert!(!entries.is_empty());

        // 4. set_answer loop vs set_answers_batch timing (200 entries).
        let t_loop = std::time::Instant::now();
        for i in 0..200 {
            flash_hud::set_answer(&format!("r4BenchKey:{i}"), Value::Number(f64::from(i)));
        }
        let loop_us = t_loop.elapsed().as_secs_f64() * 1e6;
        let t_batch = std::time::Instant::now();
        flash_hud::set_answers_batch(
            (0..200).map(|i| (format!("r4BenchKey:{i}"), Value::Number(f64::from(i + 1)))),
        );
        let batch_us = t_batch.elapsed().as_secs_f64() * 1e6;
        flash_hud::set_answers_batch(
            (0..200).map(|i| (format!("r4BenchKey:{i}"), Value::Undefined)),
        );

        eprintln!(
            "R4 benchmarks: map_markers dirty={dirty_us:.1} us steady_gate={steady_us:.2} us | collections clone={clone_us:.1} us arc={arc_us:.3} us | codex_sync(3000)={codex_us:.1} us | answers(200) loop={loop_us:.1} us batch={batch_us:.1} us"
        );
    }

    #[test]
    #[ignore]
    fn live_tython_and_fleet_hud_quests_timing() {
        let Some(root) = tor_vfs::Install::find() else {
            eprintln!("skipping live HUD/quests timing: no SWTOR install found");
            return;
        };
        let install = tor_vfs::Install::open(&root).expect("open SWTOR install");
        let catalog = swtor_world::catalog::PrototypeCatalog::new(&install);
        let missions = swtor_world::quests::Missions::load(&install, &catalog, "en-us");
        let (game, walk, _, _) = test_game_and_walk();
        let log = sim::quests::Log::default();
        let offers = |_: &viewer::Npc| Vec::new();
        let knows = |_: u64| false;

        for (label, area_id) in [
            ("tython", "4611686019869492753"),
            ("republic_fleet", "4611686198204660000"),
        ] {
            let notes = swtor_world::map_notes::load(&install, &catalog, area_id);
            let folders: Vec<String> = notes
                .iter()
                .filter_map(|n| {
                    let rest = n.record.strip_prefix("mpn.")?;
                    let (_, folder_rest) = rest.split_once('.')?;
                    Some(folder_rest.split('.').next()?.to_string())
                })
                .collect();

            let t_leg_q = std::time::Instant::now();
            let mut leg_hits = 0usize;
            for f in &folders {
                if missions
                    .find(f)
                    .is_some_and(|m| m.name.eq_ignore_ascii_case(f))
                {
                    leg_hits += 1;
                }
            }
            let leg_q_ms = t_leg_q.elapsed().as_secs_f64() * 1000.0;

            let t_fast_q = std::time::Instant::now();
            let mut fast_hits = 0usize;
            for f in &folders {
                if missions.contains_name_ignore_ascii_case(f) {
                    fast_hits += 1;
                }
            }
            let fast_q_ms = t_fast_q.elapsed().as_secs_f64() * 1000.0;
            assert_eq!(leg_hits, fast_hits);

            let untracked = std::collections::HashSet::new();
            let live = map_markers::Live {
                notes: &notes,
                maps: None,
                page_index: None,
                page: None,
                missions: Some(&missions),
                log: &log,
                untracked_quests: &untracked,
                npcs: &[],
                foes: &[],
                knows_taxi: &knows,
                class: Some("jedi_knight"),
                offers: &offers,
                level: 1,
                spots: &[],
            };
            let t_dirty = std::time::Instant::now();
            let _ = map_markers::collect_with_npcs(&live, &[]);
            let dirty_ms = t_dirty.elapsed().as_secs_f64() * 1000.0;

            let t_gate = std::time::Instant::now();
            let _ = map_markers_input_key(
                false,
                false,
                false,
                Some(0),
                Some(0),
                1,
                2,
                Some(0),
                &game,
                &walk,
            );
            let gate_us = t_gate.elapsed().as_secs_f64() * 1e6;

            eprintln!(
                "live_hud_quests ({label}, {} notes, {} missions): find={leg_q_ms:.3} ms vs contains_name_ignore_ascii_case={fast_q_ms:.3} ms | map_markers_dirty={dirty_ms:.3} ms vs steady_gate={gate_us:.2} us",
                notes.len(),
                missions.len()
            );
        }

        let t_cdx = std::time::Instant::now();
        let cdx_names = catalog.names_starting_with("cdx.");
        let (cats, entries) = panel_data::build_codex_from_names(&cdx_names, "Tython");
        let cdx_ms = t_cdx.elapsed().as_secs_f64() * 1000.0;
        assert!(!cats.is_empty() && !entries.is_empty());
        eprintln!(
            "live_codex ({} cdx.* names): sync_build={cdx_ms:.3} ms (moved off-thread)",
            cdx_names.len()
        );
    }
}
