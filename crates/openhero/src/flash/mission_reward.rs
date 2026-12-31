//! SWTOR Mission Reward Selection UI (`MissionRewardWindow`) queuing,
//! AS2 synchronization, bag-space validation, item materialization, and
//! per-character disk persistence.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use bevy::prelude::*;
use flash_hud::panels::{ICON_TYPE_ITEM, ItemEntry};
use flash_hud::{HudThread, Value};

use super::inventory_ui::{self, PlayerInventory};
use crate::story::QueuedMissionReward;

/// One resolved mission reward item, preserving its full 64-bit GOM ID.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ResolvedRewardItem {
    pub item_id: u64,
    pub fqn: Option<String>,
    pub ui_id: u32,
    pub name: String,
    pub icon: String,
    pub quality: u32,
    pub count: u32,
    pub max_stack: u32,
    pub is_provided: bool,
}

impl ResolvedRewardItem {
    pub(crate) fn slots_needed(&self) -> usize {
        let count = self.count.max(1) as usize;
        if self.max_stack <= 1 {
            count
        } else {
            count.div_ceil(self.max_stack as usize)
        }
    }

    fn to_json(&self) -> serde_json::Value {
        serde_json::json!({
            "item_id": self.item_id,
            "fqn": self.fqn,
            "ui_id": self.ui_id,
            "name": self.name,
            "icon": self.icon,
            "quality": self.quality,
            "count": self.count,
            "max_stack": self.max_stack,
            "is_provided": self.is_provided,
        })
    }

    fn from_json(v: &serde_json::Value) -> Option<Self> {
        let obj = v.as_object()?;
        let item_id = obj.get("item_id")?.as_u64()?;
        let fqn = obj
            .get("fqn")
            .and_then(|x| x.as_str())
            .map(ToString::to_string);
        if let Some(ref name) = fqn {
            inventory_ui::remember_item_id(name, item_id);
        }
        Some(Self {
            item_id,
            fqn,
            ui_id: obj.get("ui_id")?.as_u64()? as u32,
            name: obj.get("name")?.as_str()?.to_string(),
            icon: obj
                .get("icon")
                .and_then(|x| x.as_str())
                .unwrap_or_default()
                .to_string(),
            quality: obj.get("quality").and_then(|x| x.as_u64()).unwrap_or(1) as u32,
            count: obj.get("count").and_then(|x| x.as_u64()).unwrap_or(1) as u32,
            max_stack: obj
                .get("max_stack")
                .and_then(|x| x.as_u64())
                .unwrap_or(1)
                .max(1) as u32,
            is_provided: obj
                .get("is_provided")
                .and_then(|x| x.as_bool())
                .unwrap_or(false),
        })
    }

    fn preview_entry(&self) -> ItemEntry {
        ItemEntry {
            id: self.ui_id,
            name: self.name.clone(),
            icon: self.icon.clone(),
            quality: self.quality,
            item_rating: 1,
            armor_rating: 0,
            owner_id: super::PLAYER_ID as u32,
            equip_slot: None,
            stack_count: self.count.max(1),
            is_consumable: sim::consumables::ConsumableKind::of(self.fqn.as_deref(), &self.name)
                .is_some(),
            weapon: None,
        }
    }
}

/// One completed mission awaiting player confirmation in `MissionRewardWindow`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PendingReward {
    pub quest_id: u64,
    pub ui_id: u32,
    pub title: String,
    pub description: String,
    pub level: u32,
    pub credits: i64,
    pub experience: u32,
    pub image: String,
    pub light_points: i64,
    pub dark_points: i64,
    pub provided_items: Vec<ResolvedRewardItem>,
    pub selectable_items: Vec<ResolvedRewardItem>,
}

impl PendingReward {
    pub(crate) fn is_empty(&self) -> bool {
        self.credits <= 0
            && self.experience == 0
            && self.provided_items.is_empty()
            && self.selectable_items.is_empty()
    }

    fn to_json(&self) -> serde_json::Value {
        serde_json::json!({
            "quest_id": self.quest_id,
            "ui_id": self.ui_id,
            "title": self.title,
            "description": self.description,
            "level": self.level,
            "credits": self.credits,
            "experience": self.experience,
            "image": self.image,
            "light_points": self.light_points,
            "dark_points": self.dark_points,
            "provided_items": self.provided_items.iter().map(ResolvedRewardItem::to_json).collect::<Vec<_>>(),
            "selectable_items": self.selectable_items.iter().map(ResolvedRewardItem::to_json).collect::<Vec<_>>(),
        })
    }

    fn from_json(v: &serde_json::Value) -> Option<Self> {
        let obj = v.as_object()?;
        let provided_items = obj
            .get("provided_items")
            .and_then(|x| x.as_array())
            .map(|arr| {
                arr.iter()
                    .filter_map(ResolvedRewardItem::from_json)
                    .collect()
            })
            .unwrap_or_default();
        let selectable_items = obj
            .get("selectable_items")
            .and_then(|x| x.as_array())
            .map(|arr| {
                arr.iter()
                    .filter_map(ResolvedRewardItem::from_json)
                    .collect()
            })
            .unwrap_or_default();
        Some(Self {
            quest_id: obj.get("quest_id")?.as_u64()?,
            ui_id: obj.get("ui_id")?.as_u64()? as u32,
            title: obj.get("title")?.as_str()?.to_string(),
            description: obj
                .get("description")
                .and_then(|x| x.as_str())
                .unwrap_or_default()
                .to_string(),
            level: obj.get("level").and_then(|x| x.as_u64()).unwrap_or(1) as u32,
            credits: obj.get("credits").and_then(|x| x.as_i64()).unwrap_or(0),
            experience: obj.get("experience").and_then(|x| x.as_u64()).unwrap_or(0) as u32,
            image: obj
                .get("image")
                .and_then(|x| x.as_str())
                .unwrap_or_default()
                .to_string(),
            light_points: obj
                .get("light_points")
                .and_then(|x| x.as_i64())
                .unwrap_or(0),
            dark_points: obj.get("dark_points").and_then(|x| x.as_i64()).unwrap_or(0),
            provided_items,
            selectable_items,
        })
    }
}

/// How long the movie has to show no reward window before the player counts
/// as having closed it. The next reward closes and opens the window at once.
const CLOSED_AFTER: Duration = Duration::from_millis(500);

/// Follows the reward window in the movie. Its X button closes it there
/// without a word to the host.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) enum MovieShows {
    /// It was asked for and still loads.
    #[default]
    NotYet,
    Shown,
    GoneSince(Instant),
}

impl MovieShows {
    /// Takes in whether the window is there `now`. True once when the player
    /// has closed it.
    fn follow(&mut self, there: bool, now: Instant) -> bool {
        *self = match *self {
            _ if there => Self::Shown,
            Self::Shown => Self::GoneSince(now),
            Self::GoneSince(at) if now.duration_since(at) >= CLOSED_AFTER => {
                *self = Self::NotYet;
                return true;
            }
            same => same,
        };
        false
    }
}

/// Queue of pending mission rewards for the active character.
#[derive(Resource, Default)]
pub(crate) struct PendingRewards {
    pub queue: Vec<PendingReward>,
    pub window_open: bool,
    pub auto_open_suppressed: bool,
    pub last_count_sent: Option<usize>,
    /// Whether the movie shows the window that was opened.
    pub(super) movie: MovieShows,
    pub loaded_toon: Option<Option<u32>>,
    pub(crate) persistence_override: Option<PathBuf>,
}

/// Where pending rewards are persisted for `toon`.
pub(crate) fn rewards_path_of(toon: Option<u32>) -> Option<PathBuf> {
    let dir = input::settings_dir()?;
    Some(match toon {
        Some(id) => dir.join("characters").join(format!("{id}.rewards.json")),
        None => dir.join("rewards.json"),
    })
}

fn player_class_key(game: &crate::Game) -> String {
    crate::story::requested_class().unwrap_or_else(|| {
        input::options::LOADOUTS
            .get(game.menu.gameplay.loadout)
            .and_then(|(_, label)| crate::story::class_of_label(label))
            .unwrap_or("jedi_knight")
            .to_string()
    })
}

/// Who a mission's items are picked for: the class, and the discipline that
/// says which of its gear suits it (a tank's, a healer's, a damage
/// dealer's).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct RewardPlayer {
    /// The class's data name, such as `jedi_knight`.
    pub class: String,
    /// The combat style's and the discipline's install names.
    pub advanced: &'static str,
    pub discipline: &'static str,
    /// The player's level, for the level checks `cnd.` records make.
    pub level: u8,
    /// Record ids of the gear the player wears and carries, for the item
    /// checks `cnd.` records make.
    pub equipped_items: Vec<u64>,
    pub inventory_items: Vec<u64>,
    /// The average rating of the gear the player wears.
    pub item_rating: Option<i64>,
    /// Record ids of the abilities and talents the player knows.
    pub abilities: Vec<u64>,
    /// Which of the items and abilities above were filled in.
    pub filled: Vec<swtor_world::conditions::Fact>,
    /// The player's missions, companions and alignment, and the names of the
    /// items that have no id above.
    pub log: swtor_world::conditions::PlayerContext,
}

impl RewardPlayer {
    pub(crate) fn new(game: &crate::Game, class: String) -> Self {
        RewardPlayer {
            class,
            advanced: game.menu.gameplay.advanced_key(),
            discipline: game.menu.gameplay.discipline_key(),
            level: game.player_level,
            log: swtor_world::conditions::PlayerContext {
                level_lowered: (game.stats_level > 0)
                    .then_some(game.stats_level < game.player_level),
                ..crate::hydra_runner::conditions::log_context(&game.world.quests)
            },
            ..Default::default()
        }
    }

    /// Adds the worn and carried items' record ids.
    pub(crate) fn with_inventory(
        mut self,
        inventory: &PlayerInventory,
        install: &tor_vfs::Install,
        catalog: &swtor_world::catalog::PrototypeCatalog,
    ) -> Self {
        // The catalog does not list every item by name. An item without an id
        // goes in by its name.
        let split = |records: Vec<String>| -> (Vec<u64>, Vec<String>) {
            let (mut ids, mut names) = (Vec::new(), Vec::new());
            for name in records {
                match inventory_ui::item_id(install, catalog, &name) {
                    Some(id) => ids.push(id),
                    None => names.push(name),
                }
            }
            (ids, names)
        };
        (self.equipped_items, self.log.equipped_item_names) = split(inventory.equipped_records());
        (self.inventory_items, self.log.inventory_item_names) =
            split(inventory.inventory_records());
        self.item_rating = Some(i64::from(inventory.average_item_rating()));
        self.fill(swtor_world::conditions::Fact::Items);
        self
    }

    /// Adds the record ids of the abilities and talents the player knows.
    pub(crate) fn with_abilities(mut self, abilities: Vec<u64>) -> Self {
        self.abilities = abilities;
        self.fill(swtor_world::conditions::Fact::Abilities);
        self
    }

    fn fill(&mut self, fact: swtor_world::conditions::Fact) {
        if !self.filled.contains(&fact) {
            self.filled.push(fact);
        }
    }

    /// What the rewards' `cnd.` records are checked against: the class, the
    /// advanced class, the discipline, its side and the player's level.
    pub(crate) fn context(
        &self,
        install: &tor_vfs::Install,
        catalog: &swtor_world::catalog::PrototypeCatalog,
    ) -> swtor_world::conditions::PlayerContext {
        use swtor_world::conditions::{class_record, faction_id, style_record};
        let empire = matches!(
            swtor_world::classes::ClassRoster::options_story_key(&self.class),
            "sith_warrior" | "sith_inquisitor" | "bounty_hunter" | "agent"
        );
        swtor_world::conditions::PlayerContext {
            filled: [self.log.filled.as_slice(), &self.filled].concat(),
            class_id: catalog.id_by_name(install, &class_record(&self.class)),
            advanced_class_id: catalog.id_by_name(install, &style_record(self.advanced)),
            discipline_id: catalog.id_by_name(
                install,
                &swtor_world::conditions::discipline_record(self.advanced, self.discipline),
            ),
            faction: Some(faction_id(!empire)),
            level: self.level,
            equipped_items: self.equipped_items.clone(),
            inventory_items: self.inventory_items.clone(),
            item_rating: self.item_rating,
            abilities: self.abilities.clone(),
            ..self.log.clone()
        }
    }
}

/// Record ids of the abilities and talents the player's kit holds, for the
/// ability checks `cnd.` records make.
pub(crate) fn player_abilities(
    armory: &crate::armory::Armory,
    install: &tor_vfs::Install,
    catalog: &swtor_world::catalog::PrototypeCatalog,
    class: &str,
    advanced: &str,
    discipline: &str,
    level: u8,
) -> Vec<u64> {
    let kit = swtor_world::arsenal::advanced_kit(class, advanced);
    let Some(kit) = armory.player_kit(install, kit, discipline, level, level, None) else {
        return Vec::new();
    };
    let mut ids: Vec<u64> = kit
        .abilities
        .iter()
        .filter_map(|(_, name)| catalog.id_by_name(install, name))
        .chain(
            kit.talents
                .iter()
                .filter_map(|(name, _)| catalog.id_by_name(install, name)),
        )
        .collect();
    ids.sort_unstable();
    ids.dedup();
    ids
}

/// Resolves a [`QueuedMissionReward`] into a [`PendingReward`] using the
/// mission's reward table and live `.tor` item records.
pub(crate) fn resolve_queued_reward(
    queued: QueuedMissionReward,
    tables: &swtor_world::quest_rewards::RewardTables,
    player: &RewardPlayer,
    install: &tor_vfs::Install,
    catalog: &swtor_world::catalog::PrototypeCatalog,
) -> Option<PendingReward> {
    let all = tables.items(queued.quest_id);
    let ctx = player.context(install, catalog);
    let level = i64::from(queued.level.max(1));
    let filtered: Vec<&swtor_world::quest_rewards::RewardItem> = all
        .iter()
        .filter(|item| {
            item.is_for(ctx.class_id, level, |cond| {
                swtor_world::conditions::evaluate_by_id(install, catalog, cond, &ctx) == Some(true)
            })
        })
        // Some items have no record in the install (the weapons of each
        // class's first mission): there is nothing to show or hand out.
        .filter(|item| catalog.fields_and_name_by_id(install, item.item).is_ok())
        .collect();

    let item_ids: Vec<u64> = filtered.iter().map(|it| it.item).collect();
    let looks = if item_ids.is_empty() {
        Default::default()
    } else {
        swtor_world::quest_rewards::item_looks(install, catalog, &item_ids, "en-us")
    };

    let mut provided_items = Vec::new();
    let mut selectable_items = Vec::new();
    for item in filtered {
        let mut fqn = None;
        let mut max_stack = 1u32;
        let mut fallback_quality = 1u32;
        let mut fallback_icon = String::new();
        if let Ok((name, fields)) = catalog.fields_and_name_by_id(install, item.item) {
            inventory_ui::remember_item_id(&name, item.item);
            let rec = fmt_swtor::gom::known::ItemRecord::from_fields(&fields);
            max_stack = rec.stack_size.unwrap_or(1).max(1) as u32;
            fallback_quality = rec.base_quality.unwrap_or(1).max(0) as u32;
            fallback_icon = rec.icon.unwrap_or_default();
            fqn = Some(name);
        }
        let look = looks.get(&item.item);
        let name = look
            .map(|l| l.name.clone())
            .filter(|n| !n.is_empty())
            .or_else(|| {
                fqn.as_deref()
                    .and_then(|f| f.rsplit('.').next())
                    .map(ToString::to_string)
            })
            .unwrap_or_else(|| format!("Reward {:x}", item.item));
        let icon = look
            .map(|l| l.icon.clone())
            .filter(|i| !i.is_empty())
            .unwrap_or(fallback_icon);
        let quality = look.map_or(fallback_quality, |l| l.quality.max(1));
        let resolved = ResolvedRewardItem {
            item_id: item.item,
            fqn,
            ui_id: (item.item as u32).max(1),
            name,
            icon,
            quality,
            count: item.count.max(1) as u32,
            max_stack,
            is_provided: item.is_provided,
        };
        if resolved.is_provided {
            provided_items.push(resolved);
        } else {
            selectable_items.push(resolved);
        }
    }

    let reward = PendingReward {
        quest_id: queued.quest_id,
        ui_id: (queued.quest_id as u32).max(1),
        title: queued.title,
        description: queued.description,
        level: queued.level.max(1),
        credits: queued.credits,
        experience: queued.experience,
        image: queued.image,
        light_points: queued.light_points,
        dark_points: queued.dark_points,
        provided_items,
        selectable_items,
    };
    (!reward.is_empty()).then_some(reward)
}

/// Builds the 13-element `setMissionRewardData` argument list.
pub(crate) fn build_reward_data_args(r: &PendingReward) -> Vec<Value> {
    vec![
        Value::Number(f64::from(r.ui_id)),
        Value::String(r.title.clone()),
        Value::String(r.description.clone()),
        Value::Number(f64::from(r.level)),
        Value::Number(r.credits as f64),
        Value::Number(0.0),
        Value::Number(0.0),
        Value::String(String::new()),
        Value::Number(f64::from(r.experience)),
        Value::Bool(true),
        Value::Number(0.0),
        Value::String(r.image.clone()),
        Value::Number(0.0),
    ]
}

/// Builds the flat 10-element-per-item argument list for `setMissionRewardItems`
/// and `setMissionRewardSelectedItems`.
pub(crate) fn build_reward_items_args(items: &[ResolvedRewardItem]) -> Vec<Value> {
    let mut out = Vec::with_capacity(items.len() * 10);
    for item in items {
        out.push(Value::Number(ICON_TYPE_ITEM));
        out.push(Value::Number(f64::from(item.ui_id)));
        out.push(Value::String(item.name.clone()));
        out.push(Value::String(item.icon.clone()));
        out.push(Value::Number(f64::from(item.count.max(1))));
        out.push(Value::Number(f64::from(item.quality)));
        out.push(Value::Number(0.0));
        out.push(Value::Number(0.0));
        out.push(Value::Number(0.0));
        out.push(Value::Bool(true));
    }
    out
}

impl PendingRewards {
    fn persistence_path(&self, toon: Option<u32>) -> Option<PathBuf> {
        self.persistence_override
            .clone()
            .or_else(|| rewards_path_of(toon))
    }

    pub(crate) fn save(&self, toon: Option<u32>) {
        let Some(path) = self.persistence_path(toon) else {
            return;
        };
        if self.queue.is_empty() {
            let _ = std::fs::remove_file(path);
            return;
        }
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let payload =
            serde_json::Value::Array(self.queue.iter().map(PendingReward::to_json).collect());
        if let Ok(text) = serde_json::to_string_pretty(&payload) {
            let _ = std::fs::write(path, text);
        }
    }

    pub(crate) fn load_for_toon(&mut self, toon: Option<u32>) {
        self.queue.clear();
        self.window_open = false;
        self.auto_open_suppressed = false;
        self.last_count_sent = None;
        self.loaded_toon = Some(toon);
        let Some(path) = self.persistence_path(toon) else {
            return;
        };
        let Ok(text) = std::fs::read_to_string(path) else {
            return;
        };
        let Ok(serde_json::Value::Array(items)) = serde_json::from_str(&text) else {
            return;
        };
        for item in items {
            if let Some(reward) = PendingReward::from_json(&item)
                && !reward.is_empty()
            {
                self.queue.push(reward);
            }
        }
    }

    pub(crate) fn enqueue(&mut self, reward: PendingReward, toon: Option<u32>) {
        if reward.is_empty() {
            return;
        }
        self.queue.push(reward);
        self.auto_open_suppressed = false;
        self.save(toon);
    }

    fn sync_count(&mut self, thread: &HudThread) {
        let count = self.queue.len();
        if self.last_count_sent != Some(count) {
            thread.invoke(
                "onChangedGuiMissionRewardCount",
                vec![Value::Number(count as f64)],
            );
            self.last_count_sent = Some(count);
        }
    }

    pub(crate) fn open_front(
        &mut self,
        thread: &HudThread,
        install: Option<&tor_vfs::Install>,
        catalog: Option<&swtor_world::catalog::PrototypeCatalog>,
    ) -> bool {
        let Some(front) = self.queue.first() else {
            return false;
        };
        // Register items in GameData so tooltips resolve on hover.
        for item in front
            .provided_items
            .iter()
            .chain(front.selectable_items.iter())
        {
            let resolved = install.zip(catalog).and_then(|(inst, cat)| {
                let fqn = item.fqn.clone().or_else(|| {
                    let (name, _) = cat.fields_and_name_by_id(inst, item.item_id).ok()?;
                    inventory_ui::remember_item_id(&name, item.item_id);
                    Some(name)
                })?;
                inventory_ui::items_with_meta_from_records(inst, cat, &[fqn])
                    .pop()
                    .flatten()
            });
            if let Some(res) = resolved {
                let mut entry = res.entry;
                entry.id = item.ui_id;
                entry.stack_count = item.count.max(1);
                thread.set_item(entry);
                thread.set_item_sell_value(item.ui_id, res.sell_value);
                thread.set_item_armor_type(item.ui_id, res.armor_type);
            } else {
                thread.set_item(item.preview_entry());
            }
        }

        thread.invoke("setMissionRewardData", build_reward_data_args(front));
        thread.invoke(
            "setMissionRewardItems",
            build_reward_items_args(&front.provided_items),
        );
        thread.invoke(
            "setMissionRewardSelectedItems",
            build_reward_items_args(&front.selectable_items),
        );
        thread.invoke(
            "setMissionRewardAlignment",
            vec![
                Value::Number(front.light_points as f64),
                Value::Number(front.dark_points as f64),
            ],
        );
        thread.invoke("setMissionRewardWindowEnabled", vec![Value::Bool(true)]);
        self.window_open = true;
        self.movie = MovieShows::NotYet;
        true
    }

    pub(crate) fn open_next(
        &mut self,
        thread: &HudThread,
        install: Option<&tor_vfs::Install>,
        catalog: Option<&swtor_world::catalog::PrototypeCatalog>,
    ) {
        self.auto_open_suppressed = false;
        if !self.queue.is_empty() && !self.window_open {
            self.open_front(thread, install, catalog);
        }
    }

    pub(crate) fn dismiss(&mut self, thread: &HudThread) {
        if self.window_open {
            thread.invoke("setMissionRewardWindowEnabled", vec![Value::Bool(false)]);
            self.window_open = false;
        }
        self.auto_open_suppressed = true;
    }

    pub(crate) fn set_visible(
        &mut self,
        visible: bool,
        thread: &HudThread,
        install: Option<&tor_vfs::Install>,
        catalog: Option<&swtor_world::catalog::PrototypeCatalog>,
    ) {
        if visible {
            self.open_next(thread, install, catalog);
        } else {
            self.dismiss(thread);
        }
    }

    /// Clears all pending rewards in memory and on disk (`openhero_reset_quests`).
    pub(crate) fn clear(&mut self, thread: Option<&HudThread>) {
        self.queue.clear();
        self.auto_open_suppressed = false;
        let toon = self.loaded_toon.unwrap_or_else(crate::story::current_toon);
        self.save(toon);
        if let Some(t) = thread {
            if self.window_open {
                t.invoke("setMissionRewardWindowEnabled", vec![Value::Bool(false)]);
            }
            t.invoke("onChangedGuiMissionRewardCount", vec![Value::Number(0.0)]);
            self.last_count_sent = Some(0);
        }
        self.window_open = false;
    }

    /// Drops the unclaimed rewards of `quests` (a flashpoint wiped for
    /// testing), closing the window when it shows one of them.
    pub(crate) fn forget(&mut self, quests: &[u64], thread: Option<&HudThread>) {
        let shown = self
            .queue
            .first()
            .is_some_and(|r| quests.contains(&r.quest_id));
        let before = self.queue.len();
        self.queue.retain(|r| !quests.contains(&r.quest_id));
        if self.queue.len() == before {
            return;
        }
        let toon = self.loaded_toon.unwrap_or_else(crate::story::current_toon);
        self.save(toon);
        if shown
            && self.window_open
            && let Some(t) = thread
        {
            self.dismiss(t);
            self.auto_open_suppressed = false;
        }
        if let Some(t) = thread {
            self.sync_count(t);
        }
    }

    /// Validates and grants the front pending reward. A currency goes to
    /// `purse` and takes no place in the bag.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn accept_front(
        &mut self,
        mission_id: u32,
        item_spec: u32,
        game: &mut crate::Game,
        inventory: &mut PlayerInventory,
        purse: &mut super::currencies::Purse,
        missions: Option<&swtor_world::quests::Missions>,
        install: Option<&tor_vfs::Install>,
        catalog: Option<&swtor_world::catalog::PrototypeCatalog>,
        thread: Option<&HudThread>,
    ) -> bool {
        // The reward stays here until the scene is over.
        if game.saves_held() {
            return false;
        }
        let Some(front) = self.queue.first() else {
            return false;
        };
        if front.ui_id != mission_id {
            return false;
        }
        let selected: Option<ResolvedRewardItem> = if front.selectable_items.is_empty() {
            None
        } else {
            let Some(found) = front
                .selectable_items
                .iter()
                .find(|it| it.ui_id == item_spec)
            else {
                super::vendor::emit_chat(
                    thread,
                    0xFF6666,
                    "Choose one of the rewards first.".to_string(),
                );
                return false;
            };
            Some(found.clone())
        };

        let mut gains: Vec<(u32, u32)> = Vec::new();
        let mut items: Vec<ResolvedRewardItem> = Vec::new();
        for item in front.provided_items.iter().chain(selected.iter()) {
            match purse.currency_of(item.item_id) {
                Some(currency) => gains.push((currency, item.count.max(1))),
                None => items.push(item.clone()),
            }
        }
        let say = |colour: u32, text: String| {
            super::vendor::emit_chat(thread, colour, text);
        };
        let needed_slots: usize = items.iter().map(ResolvedRewardItem::slots_needed).sum();
        if inventory.bag_free() < needed_slots {
            say(0xFF6666, inventory_ui::inventory_full_text(install));
            return false;
        }
        // The currencies are on disk before the reward leaves its queue.
        match purse.earn(&gains) {
            Ok(lines) => lines
                .into_iter()
                .for_each(|(colour, line)| say(colour, line)),
            Err(e) => {
                warn!("mission reward: the currencies were not saved: {e}");
                say(
                    0xFF6666,
                    "Your currencies could not be saved, so the reward waits. Try again.".into(),
                );
                return false;
            }
        }

        let front = self.queue.remove(0);

        if front.experience > 0
            && let Some(ms) = missions
        {
            crate::experience::grant(game, &ms.rewards, front.experience, &front.title);
        }
        if front.credits > 0 {
            crate::taxi::queue_credits(front.credits);
        }

        for item in &items {
            materialize_reward_item(item, inventory, install, catalog);
        }
        if !items.is_empty() {
            inventory.dirty = true;
        }

        self.window_open = false;
        self.auto_open_suppressed = false;
        let toon = self.loaded_toon.unwrap_or_else(crate::story::current_toon);
        self.save(toon);

        if let Some(t) = thread {
            t.invoke("setMissionRewardWindowEnabled", vec![Value::Bool(false)]);
            self.sync_count(t);
        }
        true
    }
}

fn materialize_reward_item(
    item: &ResolvedRewardItem,
    inventory: &mut PlayerInventory,
    install: Option<&tor_vfs::Install>,
    catalog: Option<&swtor_world::catalog::PrototypeCatalog>,
) {
    let mut remaining = item.count.max(1);
    while remaining > 0 {
        let chunk = if item.max_stack <= 1 {
            1
        } else {
            remaining.min(item.max_stack)
        };
        remaining -= chunk;

        if let (Some(inst), Some(cat)) = (install, catalog) {
            if let Some(ref fqn) = item.fqn {
                inventory_ui::remember_item_id(fqn, item.item_id);
            }
            if inventory
                .add_item_id_to_bag_qty(inst, cat, item.item_id, chunk)
                .is_some()
            {
                continue;
            }
            if let Some(ref fqn) = item.fqn
                && let Some(mut entry) = inventory_ui::item_from_record(inst, cat, fqn)
            {
                entry.stack_count = chunk;
                let _ = inventory.put_in_bag(entry, Some(fqn));
                continue;
            }
        }

        let mut fallback = item.preview_entry();
        fallback.id = 0;
        fallback.stack_count = chunk;
        let _ = inventory.put_in_bag(fallback, item.fqn.as_deref());
    }
}

/// Drains queued mission rewards from `story`, updates count badge, and opens
/// `MissionRewardWindow` when appropriate.
#[allow(clippy::too_many_arguments)]
pub(super) fn sync(
    overlay: Option<ResMut<super::Overlay>>,
    mut pending: ResMut<PendingRewards>,
    game: Res<crate::Game>,
    mut index: ResMut<crate::QuestIndex>,
    install: Option<Res<viewer::SharedInstall>>,
    catalog: Option<Res<viewer::SharedCatalog>>,
    inventory: Option<Res<PlayerInventory>>,
    armory: Option<Res<crate::armory::Armory>>,
) {
    let toon = crate::story::current_toon();
    if pending.loaded_toon != Some(toon) {
        if pending.window_open
            && let Some(ref o) = overlay
        {
            o.thread
                .invoke("setMissionRewardWindowEnabled", vec![Value::Bool(false)]);
        }
        pending.load_for_toon(toon);
    }

    // Leaving a scene takes its missions back, so their rewards wait for its end.
    let drained = if game.saves_held() {
        Vec::new()
    } else {
        crate::story::take_queued_mission_rewards()
    };
    if !drained.is_empty() {
        let mut player = RewardPlayer::new(&game, player_class_key(&game));
        let tables = index.loaded().map(|m| &m.rewards);
        for q in drained {
            if let (Some(tables), Some(inst), Some(cat)) =
                (tables, install.as_deref(), catalog.as_deref())
            {
                if let Some(inv) = inventory.as_deref() {
                    player = player.with_inventory(inv, &inst.0, &cat.0);
                }
                if let Some(arm) = armory.as_deref() {
                    let ids = player_abilities(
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
                if let Some(resolved) = resolve_queued_reward(q, tables, &player, &inst.0, &cat.0) {
                    pending.enqueue(resolved, toon);
                }
            } else {
                let fallback = PendingReward {
                    quest_id: q.quest_id,
                    ui_id: (q.quest_id as u32).max(1),
                    title: q.title,
                    description: q.description,
                    level: q.level.max(1),
                    credits: q.credits,
                    experience: q.experience,
                    image: q.image,
                    light_points: q.light_points,
                    dark_points: q.dark_points,
                    provided_items: Vec::new(),
                    selectable_items: Vec::new(),
                };
                pending.enqueue(fallback, toon);
            }
        }
    }

    let Some(overlay) = overlay else {
        return;
    };
    if !overlay.shown {
        return;
    }

    pending.sync_count(&overlay.thread);

    if game.talk.is_some() {
        // A conversation hides the movie's windows, which closes none.
        pending.movie = MovieShows::NotYet;
    } else if pending.window_open {
        let open = overlay.thread.open_windows();
        let there = open.iter().any(|w| w.id == "MissionRewardWindow");
        if pending.movie.follow(there, Instant::now()) {
            // The same way out as with Escape. The reward waits for later.
            pending.dismiss(&overlay.thread);
        }
    }

    if !pending.queue.is_empty()
        && !pending.window_open
        && !pending.auto_open_suppressed
        && game.talk.is_none()
        && !crate::charselect::active()
    {
        pending.open_front(
            &overlay.thread,
            install.as_deref().map(|i| &*i.0),
            catalog.as_deref().map(|c| &*c.0),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn reward_item(
        item_id: u64,
        name: &str,
        count: u32,
        max_stack: u32,
        is_provided: bool,
    ) -> ResolvedRewardItem {
        ResolvedRewardItem {
            item_id,
            fqn: Some(format!("itm.test.{name}")),
            ui_id: (item_id as u32).max(1),
            name: name.into(),
            icon: "icn_test".into(),
            quality: 3,
            count,
            max_stack,
            is_provided,
        }
    }

    fn sample_reward(
        quest_id: u64,
        credits: i64,
        provided: Vec<ResolvedRewardItem>,
        selectable: Vec<ResolvedRewardItem>,
    ) -> PendingReward {
        PendingReward {
            quest_id,
            ui_id: (quest_id as u32).max(1),
            title: "Test Mission".into(),
            description: "Desc".into(),
            level: 2,
            credits,
            experience: 0,
            image: String::new(),
            light_points: 50,
            dark_points: 0,
            provided_items: provided,
            selectable_items: selectable,
        }
    }

    #[test]
    fn choice_validation_and_accept_grants_provided_plus_selected_only() {
        let mut pending = PendingRewards::default();
        let p = reward_item(0xe000_0000_0000_1001, "Medpac", 2, 99, true);
        let s1 = reward_item(0xe000_0000_0000_2001, "Knight Saber", 1, 1, false);
        let s2 = reward_item(0xe000_0000_0000_2002, "Consular Focus", 1, 1, false);
        pending.enqueue(
            sample_reward(0xe000_0000_0000_0055, 250, vec![p], vec![s1.clone(), s2]),
            None,
        );

        let mut game = crate::config::new_game(false);
        let mut inv = PlayerInventory::default();
        let mut purse = super::super::currencies::Purse::default();

        // Wrong mission_id rejected.
        assert!(!pending.accept_front(
            999, s1.ui_id, &mut game, &mut inv, &mut purse, None, None, None, None
        ));
        assert_eq!(pending.queue.len(), 1);

        // Missing/invalid choice rejected when selectable_items is non-empty.
        assert!(!pending.accept_front(
            0x55, 999_999, &mut game, &mut inv, &mut purse, None, None, None, None
        ));
        assert_eq!(pending.queue.len(), 1);
        assert_eq!(inv.bag_used(), 0);

        // Valid choice accepted: Medpac (stack 2) + Knight Saber only.
        assert!(pending.accept_front(
            0x55, s1.ui_id, &mut game, &mut inv, &mut purse, None, None, None, None
        ));
        assert!(pending.queue.is_empty());
        assert_eq!(inv.bag_used(), 2);
        assert_eq!(inv.bag[0].as_ref().unwrap().name, "Medpac");
        assert_eq!(inv.bag[0].as_ref().unwrap().stack_count, 2);
        assert_eq!(inv.bag[1].as_ref().unwrap().name, "Knight Saber");
        assert!(inv.dirty);
    }

    #[test]
    fn non_stackable_slot_counting_rejects_when_bag_lacks_exact_slots() {
        let mut pending = PendingRewards::default();
        // 3 non-stackable items need 3 bag slots; 1 stackable item (count 4, max_stack 99) needs 1.
        let non_stack = reward_item(0xe000_0000_0000_3001, "Mod Case", 3, 1, true);
        let stackable = reward_item(0xe000_0000_0000_3002, "Stim", 4, 99, false);
        assert_eq!(non_stack.slots_needed(), 3);
        assert_eq!(stackable.slots_needed(), 1);

        pending.enqueue(
            sample_reward(
                0xe000_0000_0000_0077,
                100,
                vec![non_stack],
                vec![stackable.clone()],
            ),
            None,
        );

        let mut game = crate::config::new_game(false);
        let mut inv = PlayerInventory::default();
        let mut purse = super::super::currencies::Purse::default();
        // Leave only 3 free slots out of 50 (need 4).
        for slot in inv.bag.iter_mut().take(inv.bag_capacity - 3) {
            *slot = Some(ItemEntry::default());
        }
        assert_eq!(inv.bag_free(), 3);
        assert!(!pending.accept_front(
            0x77,
            stackable.ui_id,
            &mut game,
            &mut inv,
            &mut purse,
            None,
            None,
            None,
            None,
        ));
        assert_eq!(pending.queue.len(), 1);
        assert_eq!(inv.bag_free(), 3);

        // Freeing 1 more slot (4 free) allows acceptance and materializes 3 + 1 = 4 slots.
        inv.bag[0] = None;
        assert_eq!(inv.bag_free(), 4);
        assert!(pending.accept_front(
            0x77,
            stackable.ui_id,
            &mut game,
            &mut inv,
            &mut purse,
            None,
            None,
            None,
            None,
        ));
        assert!(pending.queue.is_empty());
        assert_eq!(inv.bag_free(), 0);
    }

    #[test]
    fn a_currency_reward_fills_the_purse_and_needs_no_bag_slot() {
        let mut pending = PendingRewards::default();
        let relics = reward_item(0xe000_0000_0000_0040, "Relics of Ossus", 60, 1, true);
        pending.enqueue(
            sample_reward(0xe000_0000_0000_0033, 0, vec![relics], vec![]),
            None,
        );
        let mut game = crate::config::new_game(false);
        let mut inv = PlayerInventory::default();
        for slot in &mut inv.bag {
            *slot = Some(ItemEntry::default());
        }
        let mut purse = super::super::currencies::test_purse(None);
        assert!(pending.accept_front(
            0x33, 0, &mut game, &mut inv, &mut purse, None, None, None, None
        ));
        assert!(pending.queue.is_empty());
        let price = |amount| swtor_world::currencies::Price {
            currency: 64,
            amount,
            name: "Relics of Ossus".into(),
        };
        assert!(purse.can_pay(&[price(60)]).is_ok());
        assert!(purse.can_pay(&[price(61)]).is_err());
    }

    #[test]
    fn a_window_that_the_movie_closed_counts_as_closed_once() {
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        let mut movie = MovieShows::default();
        // It may take a long time to load.
        assert!(!movie.follow(false, at(0)));
        assert!(!movie.follow(false, at(9_000)));
        assert!(!movie.follow(true, at(9_100)));
        // The next reward opens it again at once.
        assert!(!movie.follow(false, at(9_200)));
        assert!(!movie.follow(true, at(9_300)));
        assert!(!movie.follow(false, at(9_400)));
        assert!(!movie.follow(false, at(9_800)));
        assert!(movie.follow(false, at(9_900)));
        assert!(!movie.follow(false, at(9_950)));
    }

    #[test]
    fn persistence_roundtrips_full_64bit_ids_and_clear_removes_file() {
        let tmp = std::env::temp_dir().join("openhero_test_pending_rewards.json");
        let _ = std::fs::remove_file(&tmp);

        let mut pending = PendingRewards {
            persistence_override: Some(tmp.clone()),
            loaded_toon: Some(Some(42)),
            ..Default::default()
        };
        let high_id = 0xe000_1234_5678_9abc_u64;
        let item = reward_item(high_id, "Relic", 1, 1, true);
        pending.enqueue(
            sample_reward(0xe000_0000_0000_0099, 500, vec![item], vec![]),
            Some(42),
        );
        assert!(tmp.exists());

        // Reload into a fresh instance (simulating logout + re-login).
        let mut reloaded = PendingRewards {
            persistence_override: Some(tmp.clone()),
            ..Default::default()
        };
        reloaded.load_for_toon(Some(42));
        assert_eq!(reloaded.queue.len(), 1);
        assert_eq!(reloaded.queue[0].provided_items[0].item_id, high_id);
        assert_eq!(
            reloaded.queue[0].provided_items[0].fqn.as_deref(),
            Some("itm.test.Relic")
        );

        // Forgetting another mission's rewards leaves this one.
        let quest = reloaded.queue[0].quest_id;
        reloaded.forget(&[quest + 1], None);
        assert_eq!(reloaded.queue.len(), 1);

        // Clearing (openhero_reset_quests) empties memory and deletes the file.
        reloaded.clear(None);
        assert!(reloaded.queue.is_empty());
        assert!(!tmp.exists());
    }
}
