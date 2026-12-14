//! Panel data, options, dialog, hotkeys, codex, and map sync into `HudThread`.

use bevy::prelude::*;
use flash_hud::Value;
use viewer_hud::TalkScene as _;

use super::maps::{
    MINIMAP_RANGE_AT_ZOOM_1, MINIMAP_SIZE, SMALLMAP_SIZE, WORLDMAP_SIZE, load_area_map_cache,
    render_area_worldmap, render_minimap, render_radar,
};
use super::{Feed, Overlay, PLAYER_ID, SLOT_ABILITY, inventory_ui, map_markers, panel_data};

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
            active: true,
            cnv_type,
            player_id: PLAYER_ID,
            status: ConversationStatus::Finished,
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

pub(super) fn options_fingerprint(g: &crate::Game, bevy_char_sheet: bool) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    let kb = &g.mapper.profiles[input::options::KEYBOARD];
    let pad = &g.mapper.profiles[input::options::PAD];
    g.menu.hud_layout_name().hash(&mut h);
    g.menu.hud_scale_value().to_bits().hash(&mut h);
    g.menu.action_style.hash(&mut h);
    g.menu.gameplay.loadout_name().hash(&mut h);
    g.menu.gameplay.discipline_label().hash(&mut h);
    g.menu.player.hash(&mut h);
    g.menu.players.len().hash(&mut h);
    g.menu.gameplay.god_mode.hash(&mut h);
    g.menu.gameplay.autoplay.hash(&mut h);
    g.menu.gameplay.cloth_physics.hash(&mut h);
    g.menu.gameplay.sim_pop.hash(&mut h);
    bevy_char_sheet.hash(&mut h);
    g.menu.gameplay.prop_detail_name().hash(&mut h);
    g.menu.gameplay.shadow_quality_name().hash(&mut h);
    g.menu.gameplay.shadow_distance.hash(&mut h);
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

pub(super) fn build_options(g: &crate::Game, bevy_char_sheet: bool) -> flash_hud::OpenHeroOptions {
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
        cloth_physics: g.menu.gameplay.cloth_physics,
        sim_pop: g.menu.gameplay.sim_pop > 0,
        bevy_char_sheet,
        prop_detail: g.menu.gameplay.prop_detail_name().to_string(),
        shadow_quality: g.menu.gameplay.shadow_quality_name().to_string(),
        shadow_distance: f64::from(g.menu.gameplay.shadow_distance),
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
    }
}

/// and Inventory capacity from live OpenHero state into `HudThread`.
#[allow(clippy::too_many_arguments)]
/// The mission log's reward items, read once each: an item's look, whether
/// a reward's condition holds, and the player's class record. What is not
/// known yet is read on a worker (the item names' string table alone is
/// ~60 ms), and the log is filled again when it arrives.
#[derive(Default)]
pub(crate) struct RewardLooks {
    looks: std::collections::HashMap<u64, Option<swtor_world::quest_rewards::ItemLook>>,
    conditions: std::collections::HashMap<u64, bool>,
    class: Option<(String, Option<u64>)>,
    /// What the missions asked for that is not known yet.
    wanted: RewardWants,
    task: Option<bevy::tasks::Task<RewardRead>>,
}

#[derive(Default)]
struct RewardWants {
    class: Option<String>,
    conditions: std::collections::BTreeSet<u64>,
    items: std::collections::BTreeSet<u64>,
}

struct RewardRead {
    class: Option<(String, Option<u64>)>,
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
        if let Some(class) = read.class {
            self.class = Some(class);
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
            || (self.wanted.class.is_none()
                && self.wanted.conditions.is_empty()
                && self.wanted.items.is_empty())
        {
            return;
        }
        let wanted = std::mem::take(&mut self.wanted);
        let (install, catalog) = (install.clone(), catalog.clone());
        self.task = Some(bevy::tasks::AsyncComputeTaskPool::get().spawn(async move {
            let class = wanted.class.map(|class| {
                let id = catalog.id_by_name(&install, &format!("class.pc.{class}"));
                (class, id)
            });
            // A new character has no discipline yet, so a reward behind
            // one goes to the damage role: the conditions that hold are the
            // `…_dps_only` ones (the Jedi Knight's lightsaber is
            // `is_weapon_mainhand_saber_dps_only`, its tank one
            // `is_jugg_guard_tank`).
            let conditions = wanted
                .conditions
                .into_iter()
                .map(|c| {
                    let met = catalog
                        .name_by_id(&install, c)
                        .is_some_and(|n| n.ends_with("_dps_only"));
                    (c, met)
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
                class,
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
        class: &str,
    ) -> Vec<flash_hud::panels::RewardItemEntry> {
        let all = tables.items(mission.id);
        if all.is_empty() {
            return Vec::new();
        }
        if self.class.as_ref().is_none_or(|(c, _)| c != class) {
            self.wanted.class = Some(class.to_string());
            return Vec::new();
        }
        let class_id = self.class.as_ref().and_then(|(_, id)| *id);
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

pub(super) fn sync_panels(
    overlay: Option<ResMut<Overlay>>,
    feed: Res<Feed>,
    game: Res<crate::Game>,
    walk: Res<crate::Walk>,
    area: Option<Res<viewer::AreaPlay>>,
    quest_index: Option<Res<crate::QuestIndex>>,
    install: Option<Res<viewer::SharedInstall>>,
    catalog: Option<Res<viewer::SharedCatalog>>,
    mut inventory: ResMut<inventory_ui::PlayerInventory>,
    taxis: Option<Res<crate::taxi::Taxis>>,
    givers: Option<Res<crate::map_givers::MissionGivers>>,
    armory: Option<Res<crate::armory::Armory>>,
    mut icons_task: Local<Option<bevy::tasks::Task<inventory_ui::GearIcons>>>,
    mut npc_icons: Local<(Option<u64>, Vec<panel_data::MapMarker>)>,
    mut map_pictures: Local<
        Option<bevy::tasks::Task<(flash_hud::game::Image, flash_hud::game::Image)>>,
    >,
) {
    let _slow = crate::SlowSystem::new("flash::sync_panels");
    let Some(mut overlay) = overlay else { return };
    // Which part of a slow sync took the time (`OPENHERO_HITCHES=1`).
    let mut marks = SyncMarks(crate::armory::Marks::new());
    // Seed the starter gear as soon as the install and catalog can answer, so
    // the first panel that opens already finds its data. This runs while the
    // HUD is still loading; the gear icons are resolved once, on a worker
    // (200-300 ms that were one frame), and kept.
    if let (Some(inst), Some(cat)) = (install.as_deref(), catalog.as_deref()) {
        if inventory.gear_icons.is_none() {
            let task = icons_task.get_or_insert_with(|| {
                let (inst, cat) = (inst.0.clone(), cat.0.clone());
                bevy::tasks::AsyncComputeTaskPool::get()
                    .spawn(async move { inventory_ui::resolve_gear_icons(&inst, &cat) })
            });
            if let Some(icons) = bevy::tasks::block_on(bevy::tasks::poll_once(task)) {
                inventory.gear_icons = Some(icons);
                *icons_task = None;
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
        overlay
            .thread
            .invoke(
                "setInventoryCapacity",
                vec![Value::Number(inventory.bag_used() as f64)],
            );
        overlay
            .thread
            .invoke(
                "setInventoryMaxCapacity",
                vec![Value::Number(inventory.bag_capacity as f64)],
            );
        overlay.thread.invoke(
            "setPlayerMoney",
            vec![Value::String("10,000".into()), Value::Number(10_000.0)],
        );
        overlay.thread.set_currencies(vec![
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
        ]);
        overlay
            .thread
            .invoke("setMaxPermittedQuickslotIndex", vec![Value::Number(72.0)]);
        overlay.inventory_init_sent = true;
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
                        let class = player_class(&game);
                        let items = overlay.reward_looks.items(m, tables, &class);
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
            page_changed = true;
        }
    }
    // The names the map windows show: the area's top page names the zone
    // ("Tython"), the page the player is on names the map ("Masters'
    // Retreat"), both from `str.sys.worldmap` rather than the area's file
    // name (`tython_blockout`).
    if map_loaded || page_changed {
        let names = overlay.area_map.as_ref().map(|cached| {
            let pages = &cached.maps.pages;
            let zone = pages
                .iter()
                .find(|p| !p.has_parent)
                .and_then(|p| p.display_name.clone());
            let here = overlay
                .map_page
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
    // The overlay map (`HudWorldMap`) and the World Map show the whole page
    // the player is on, and place the player's arrow on it themselves from
    // the page's bounds, so the pictures change only with the page.
    if area_changed || map_loaded || page_changed {
        let page = overlay
            .area_map
            .as_ref()
            .zip(overlay.map_page)
            .and_then(|(cached, i)| cached.page(i));
        match &page {
            // The page's two pictures are scaled on a worker (150-180 ms
            // on the main thread) and sent when they are done, below.
            Some(view) => {
                let (image, min_xz, max_xz) = (view.image.clone(), view.min_xz, view.max_xz);
                *map_pictures = Some(bevy::tasks::AsyncComputeTaskPool::get().spawn(async move {
                    let view = super::maps::MapPageView {
                        image: &image,
                        min_xz,
                        max_xz,
                    };
                    (
                        render_area_worldmap(&view, SMALLMAP_SIZE),
                        render_area_worldmap(&view, WORLDMAP_SIZE),
                    )
                }));
            }
            None => {
                *map_pictures = None;
                overlay
                    .thread
                    .set_dynamic_image("img://rtt_smallmap", render_radar(SMALLMAP_SIZE));
                overlay
                    .thread
                    .set_dynamic_image("img://rtt_worldmap", render_radar(WORLDMAP_SIZE));
            }
        }
        // The HUD's map data keeps one rectangle for every map but the
        // minimap (`MapDataProvider.setWorldMapBounds(minX, minY, maxX,
        // maxY)`, where its "y" is the world's z).
        if let Some(view) = &page {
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

    if let Some(task) = map_pictures.as_mut()
        && let Some((smallmap, worldmap)) = bevy::tasks::block_on(bevy::tasks::poll_once(task))
    {
        *map_pictures = None;
        overlay
            .thread
            .set_dynamic_image("img://rtt_smallmap", smallmap);
        overlay
            .thread
            .set_dynamic_image("img://rtt_worldmap", worldmap);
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
    let state = (player_feet, facing, overlay.map_page, overlay.minimap_zoom);
    let redraw = match overlay.last_minimap {
        None => true,
        Some((feet, f, page, zoom)) => {
            // Vertical movement does not show on the minimap.
            let moved = Vec2::new(feet.x - player_feet.x, feet.z - player_feet.z).length();
            moved >= texel
                || (f - facing).abs() >= 1.0_f32.to_radians()
                || page != overlay.map_page
                || zoom != overlay.minimap_zoom
                || area_changed
                || map_loaded
        }
    };
    if redraw {
        overlay.last_minimap = Some(state);
        let page = overlay
            .area_map
            .as_ref()
            .zip(overlay.map_page)
            .and_then(|(cached, i)| cached.page(i));
        let image = render_minimap(page.as_ref(), player_feet, range);
        overlay.thread.set_dynamic_image("img://rtt_minimap", image);
        // The minimap's own rectangle (`MapDataProvider.setMiniMapBounds`).
        overlay.thread.invoke(
            "onSetMiniMapBounds",
            vec![
                Value::Number(f64::from(player_feet.x - range)),
                Value::Number(f64::from(player_feet.z - range)),
                Value::Number(f64::from(player_feet.x + range)),
                Value::Number(f64::from(player_feet.z + range)),
            ],
        );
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
                    .set_variable("as.VariablesPlayer", field, value);
            }
            overlay.thread.invoke("onChangedPlayerAlignment", Vec::new());
            overlay
                .thread
                .invoke("onChangedPlayerAlignmentTier", Vec::new());
            overlay.last_alignment = Some(points);
        }
    }
    // The played discipline, for the windows that name it.
    if let (Some(inst), Some(cat)) = (install.as_deref(), catalog.as_deref()) {
        let chosen = game.menu.gameplay.chosen();
        let pick = (chosen.advanced, chosen.key);
        let origin = crate::charselect::origin_key().unwrap_or(game.menu.gameplay.loadout_key());
        if overlay.last_discipline != Some(pick)
            && let Some(info) = super::discipline::active_info(&inst.0, &cat.0, pick.0, pick.1)
            && let Some(styles) =
                super::discipline::combat_styles(&inst.0, &cat.0, origin, chosen).or_else(|| {
                    // A kit from the other faction or kind: its own class's.
                    let kit = game.menu.gameplay.loadout_key();
                    super::discipline::combat_styles(&inst.0, &cat.0, kit, chosen)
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
                "as.VariablesPlayer",
                "m_advClassId",
                Value::Number(styles.active),
            );
            overlay.last_discipline = Some(pick);
        }
    }

    if let Some(me) = game.world.unit(viewer::PLAYER) {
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
        if !crate::charselect::active()
            && overlay.last_origin_answer.as_deref() != Some(class)
        {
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
            // The Loadouts tab: the kit is the one loadout.
            flash_hud::set_answer(
                "getsPlayerLoadouts",
                super::discipline::loadouts_answer(game.menu.gameplay.chosen(), avg_rating),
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
            let mut inputs = super::char_stats::Inputs::from_unit(me, level);
            inputs.armour_rating = f64::from(total_armor);
            if let Some(armory) = armory.as_deref() {
                use swtor_world::combat::{Attacker, Kind};
                let key = armory.keys.key(Attacker::Player);
                let at = i64::from(level.clamp(1, 100));
                inputs.standard_damage =
                    armory.tables.at(Kind::Damage, key, at).map(|v| v as f64);
                inputs.standard_healing =
                    armory.tables.at(Kind::Healing, key, at).map(|v| v as f64);
            }
            let rated = super::char_stats::numbers(&inputs);
            let [damage_tooltip, survivability_tooltip, support_tooltip, item_rating_tooltip] =
                super::char_stats::tooltips(&inputs, avg_rating);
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
            };
            // The Details popup's rows: `as.VariablesPlayer`'s fields, then
            // the invokes that mark its lists stale.
            for (field, value) in super::char_stats::detail_fields(&inputs) {
                overlay
                    .thread
                    .set_variable("as.VariablesPlayer", &format!("m_{field}"), value);
                if field != "maxHealth" {
                    let mut name = String::from("onChangedPlayer");
                    let mut chars = field.chars();
                    if let Some(first) = chars.next() {
                        name.extend(first.to_uppercase());
                        name.push_str(chars.as_str());
                    }
                    overlay.thread.invoke(&name, Vec::new());
                }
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
            overlay
                .thread
                .invoke(
                "setInventoryCapacity",
                vec![Value::Number(inventory.bag_used() as f64)],
            );
            overlay
                .thread
                .invoke(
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
            overlay.thread.invoke_function(
                "setAbilityTabNames",
                vec![
                    Value::Number(1.0),
                    Value::String(loadout.to_string()),
                    Value::Number(0.0),
                    Value::Null,
                    Value::Null,
                    Value::Null,
                ],
            );
            let mut ability_args = Vec::with_capacity(feed.bar.len() * 14);
            for (idx, slot) in feed.bar.iter().enumerate() {
                ability_args.push(Value::Number(idx as f64));
                ability_args.push(Value::Number(SLOT_ABILITY));
                ability_args.push(Value::Number(f64::from(slot.id)));
                ability_args.push(Value::Number(if slot.in_range { 0.0 } else { 1.0 }));
                ability_args.push(Value::Bool(false));
                ability_args.push(Value::Number(f64::from(slot.id)));
                ability_args.push(Value::Number(0.0));
                ability_args.push(Value::Number(0.0));
                ability_args.push(Value::Number(0.0));
                ability_args.push(Value::Number(0.0));
                ability_args.push(Value::Number(1.0));
                ability_args.push(Value::Bool(false));
                ability_args.push(Value::Bool(false));
                ability_args.push(Value::Number(PLAYER_ID));
            }
            if !ability_args.is_empty() {
                overlay
                    .thread
                    .invoke_function("onChangedPlayerAbilities", ability_args);
            }
            overlay.thread.replay_missions(PLAYER_ID);
        }
    }

    marks.0.mark("sheet and replay");
    // 6. Disciplines, Abilities tab data, and Codex data backed by the install's records.
    if overlay.last_discipline_loadout != Some(game.menu.gameplay.loadout) {
        overlay.last_discipline_loadout = Some(game.menu.gameplay.loadout);
        let list = panel_data::build_discipline_entries(game.menu.gameplay.loadout);
        overlay.thread.set_disciplines(list);
        let loadout_name = game.menu.gameplay.loadout_name().to_string();
        let ability_ids: Vec<u32> = feed.bar.iter().map(|s| s.id).collect();
        overlay
            .thread
            .set_ability_tabs(vec![flash_hud::panels::AbilityTabEntry {
                id: 1,
                label: loadout_name,
                ability_ids,
            }]);
    }
    if overlay.last_codex_area.as_deref() != Some(wanted_area_name)
        && let Some(cat) = catalog.as_deref()
    {
        overlay.last_codex_area = Some(wanted_area_name.to_string());
        let names = cat.0.names_starting_with("cdx.");
        let (cats, entries) = panel_data::build_codex_from_names(&names, wanted_area_name);
        overlay.thread.set_codex(cats, entries);
        overlay.thread.invoke("onCodexLoaded", Vec::new());
    }

    marks.0.mark("disciplines and codex");
    // 7. The area map's and minimap's icons: the area's notes on the page
    // the player is on, the held missions' notes and the NPCs they send
    // the player to (`map_markers`).
    {
        use std::hash::{Hash, Hasher};
        let page = overlay
            .area_map
            .as_ref()
            .zip(overlay.map_page)
            .and_then(|(cached, i)| cached.maps.pages.get(i))
            .map(|p| {
                let mut tags = p.tags.clone();
                tags.push(p.name.to_ascii_lowercase());
                tags
            });
        let notes = overlay
            .area_map
            .as_ref()
            .map_or(&[][..], |c| c.notes.as_slice());
        // Living foes, and the objects still to destroy: a "Destroy the …"
        // task's area spans its objects as a hunt's spans its foes.
        let mut foes: Vec<(String, Vec3)> = game
            .foe_records
            .iter()
            .filter_map(|(id, record)| {
                let u = game.world.unit(*id).filter(|u| u.alive())?;
                let at = walk
                    .foes
                    .get(id)
                    .map(|f| viewer::area_to_bevy(f.motion.feet))
                    .unwrap_or_else(|| viewer::to_bevy(u.position));
                Some((record.clone(), at))
            })
            .collect();
        foes.extend(
            game.interactables
                .iter()
                .filter(|i| i.destroys && !game.destroyed_objects.contains(&i.id))
                .map(|i| (i.record.clone(), Vec3::from(i.position))),
        );
        let knows_taxi = |id: u64| taxis.as_deref().is_none_or(|t| t.knows(id));
        let origin = viewer::run_env::var("OPENHERO_CLASS").ok();
        let offers = |npc: &viewer::Npc| {
            givers
                .as_deref()
                .map(|g| g.offers(npc).to_vec())
                .unwrap_or_default()
        };
        let level = i64::from(overlay.player_level.max(1));
        // Where placed things stand, by spawner, encounter and record.
        let mut spots: Vec<(String, Vec3)> = game
            .npcs
            .iter()
            .filter(|n| !n.phased_out)
            .map(|n| (n.record.clone(), viewer::to_bevy(n.position)))
            .collect();
        for (id, (spawner, encounter)) in &game.foe_spawners {
            if let Some(u) = game.world.unit(*id).filter(|u| u.alive()) {
                let at = viewer::to_bevy(u.position);
                spots.push((spawner.clone(), at));
                if let Some(e) = encounter {
                    spots.push((e.clone(), at));
                }
            }
        }
        spots.extend(
            game.interactables
                .iter()
                .filter(|i| !game.destroyed_objects.contains(&i.id))
                .map(|i| (i.record.clone(), Vec3::from(i.position))),
        );
        let live = map_markers::Live {
            spots,
            offers: &offers,
            level,
            notes,
            page: page.as_deref(),
            missions: quest_index.as_deref().and_then(|qi| qi.missions.as_ref()),
            log: &game.world.quests,
            npcs: &game.npcs,
            foes,
            knows_taxi: &knows_taxi,
            class: origin.as_deref().map(swtor_world::map_notes::class_folder),
        };
        // The NPCs' icons, worked out again only when what decides them
        // changed: the mission log (`missions_hash`), what NPCs offer, who
        // is phased out, and the level.
        let npc_key = {
            let mut h = std::collections::hash_map::DefaultHasher::new();
            missions_hash.hash(&mut h);
            level.hash(&mut h);
            givers.as_deref().map(|g| g.generation()).hash(&mut h);
            live.missions.is_some().hash(&mut h);
            game.npcs.len().hash(&mut h);
            for npc in &game.npcs {
                npc.phased_out.hash(&mut h);
            }
            h.finish()
        };
        if npc_icons.0 != Some(npc_key) {
            npc_icons.1 = map_markers::npc_markers(&live);
            npc_icons.0 = Some(npc_key);
        }
        let (world, mini) = map_markers::collect_with_npcs(&live, &npc_icons.1);
        // Each note's label (`getsMapNoteText`): a taxi pad's terminal name,
        // else the note's own text (an area label's name).
        let note_labels: Vec<(u32, String)> = notes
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
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        for m in world.iter().chain(&mini) {
            m.id.hash(&mut hasher);
            m.icon_frame.hash(&mut hasher);
            ((m.pos.x * 0.5).round() as i32).hash(&mut hasher);
            ((m.pos.z * 0.5).round() as i32).hash(&mut hasher);
            // Whole 5 m steps, so a hunting ground does not resend as its
            // foes wander.
            ((m.hunting_area / 5.0).round() as i32).hash(&mut hasher);
        }
        mini.len().hash(&mut hasher);
        let hash = hasher.finish();
        if area_changed || map_loaded || page_changed || hash != overlay.last_map_notes_hash {
            overlay.last_map_notes_hash = hash;
            // What the icons ask the game for: a hunting ground's radius
            // (`getsMapNoteData(id).m_huntingArea`) and a note's label
            // (`getsMapNoteText(id)`, a taxi's terminal name).
            for m in &world {
                let mut data = std::collections::BTreeMap::new();
                data.insert(
                    "m_huntingArea".to_string(),
                    Value::Number(f64::from(m.hunting_area)),
                );
                flash_hud::set_answer(&format!("getsMapNoteData:{}", m.id), Value::Object(data));
            }
            for (id, label) in note_labels {
                flash_hud::set_answer(&format!("getsMapNoteText:{id}"), Value::String(label));
            }
            let world_args = panel_data::build_map_notes_args(&world);
            let mini_args = panel_data::build_map_notes_args(&mini);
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
