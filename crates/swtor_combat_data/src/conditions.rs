//! Live evaluator for the game's conditions (`cnd.*` records).
//!
//! A record holds a list of tests and says how they join: all of them, any of
//! them, or exactly one. Each test has a kind, and its other fields only mean
//! something for that kind. The kind therefore decides what is checked. A
//! record leaves out a field that holds its default, so a missing field is
//! read as that default and never as "not asked".
//!
//! Some answers cannot be worked out, either because OpenHero keeps nothing
//! the test asks about or because the caller did not say. Such a test is
//! unknown, and carries the name of its record and the reason. An unknown test
//! only makes the whole condition unknown when the other tests do not settle
//! it. [`evaluate_known_by_id`] passes the unknown on to a caller that must not
//! act on a guess. [`evaluate_by_id`] logs it once and gives a guess, for a
//! caller where a refusal could block a story.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, OnceLock};

use fmt_swtor::gom::fields::{Field, Fields, Value};
use fmt_swtor::gom::known;
use fmt_swtor::qst;
use tor_vfs::Install;

use swtor_world::catalog::{PrototypeCatalog, PrototypeSource};

#[path = "condition_places.rs"]
mod condition_places;
pub use condition_places::Place;

/// Maximum nesting depth when following `cndNestedConditionalId` references.
const MAX_NESTING_DEPTH: usize = 16;

const CND_HAS_CONTACT_ID: u64 = 0x4000_0042_b743_3340;
const CND_CONTACT_STATUS_CONTACT_ID: u64 = 0x4000_004e_2b65_777a;
const CND_CONTACT_STATUS_STATUSES: u64 = 0x4000_004e_2b65_777b;
const CND_INFLUENCE_CONTACT_ID: u64 = 0x4000_004e_0c0f_288d;
const CND_INFLUENCE_VALUE: u64 = 0x4000_004e_0c0f_288e;
const CND_INFLUENCE_COMPARISON: u64 = 0x4000_004e_0c0f_288f;
const CND_INFLUENCE_COMPARE_CONTACT_ID: u64 = 0x4000_0042_b75b_0101;
const CND_CURRENCY_AMOUNT: u64 = 0x4000_004e_6364_5617;
const CND_CURRENCY_TYPE: u64 = 0x4000_004e_6364_5618;
const CND_CURRENCY_OP: u64 = 0x4000_004e_6364_561b;
const CND_WEV_EVENT_ID: u64 = 0x4000_004f_07b0_e208;
const CND_FORCE_ALIGNMENT_COMPARISON: u64 = 0x4000_004e_04ee_5c1b;
const CND_FORCE_ALIGNMENT_VALUE: u64 = 0x4000_004e_04ee_5c1c;
const CND_SERVER_ALIGNMENT_RANK: u64 = 0x4000_0043_31eb_58c0;
const CND_SERVER_ALIGNMENT_OP: u64 = 0x4000_0043_31eb_58c1;
const CND_CONDITIONAL_ID: u64 = 0x4000_03d2_e9ae_7d13;
const CND_CONDITIONAL_INTEGER: u64 = 0x4000_03d2_f2be_2131;
const CND_CONDITIONAL_COMPARISON_OP: u64 = 0x4000_03d2_f2be_2130;
const CND_GLOBAL_VARIABLE_ID: u64 = 0x4000_004e_0c0f_2895;
const CND_GLOBAL_VARIABLE_COMPARISON: u64 = 0x4000_004e_0c0f_2894;
const CND_GLOBAL_VARIABLE_BOOLEAN_VALUE: u64 = 0x4000_004e_0c0f_2892;
const CND_GLOBAL_VARIABLE_INTEGER_VALUE: u64 = 0x4000_004e_0c0f_2891;
/// The other variable, when a variable is compared with a variable.
const CND_GLOBAL_VARIABLE_VARIABLE_ID: u64 = 0x4000_004e_0c0f_2893;
const CND_GLOBAL_VARIABLE_WITH_VARIABLE: u64 = 0x4000_004e_0ea6_c358;
const CND_HAS_ITEM_TARGET: u64 = 0x4000_004e_0ea6_c35c;
const CND_OF_CLASS_COMBAT_CLASSES: u64 = 0x4000_0044_bee2_e1c0;
const CND_OF_FACTION_USE_CURRENT: u64 = 0x4000_0043_665b_1d21;
const CND_WITH_EFFECT_EFFECTS: u64 = 0x4000_0042_9f09_b929;
const CND_WITH_EFFECT_TAGS: u64 = 0x4000_0042_9f09_b92a;
const CND_TALENT_ID: u64 = 0x4000_004f_63c9_8b0a;
const CND_PHASE_TYPE: u64 = 0x4000_004f_2fb0_c048;
const CND_FLASHPOINT_DIFFICULTY: u64 = 0x4000_0042_ef4c_4b00;
const CND_RAID_DIFFICULTY: u64 = 0x4000_0042_ef4c_4b01;
const CND_SUBSCRIPTION_LEVEL: u64 = 0x4000_0043_9428_baf1;
const CND_AREA_FOCUS: u64 = 0x4000_0043_9428_baf0;
const CND_ENTITLEMENT: u64 = 0x4000_004f_42e5_be48;
const CND_DAY_OF_THE_WEEK: u64 = 0x4000_004f_3622_60f9;
const CND_ITEM_RATING: u64 = 0x4000_004f_3622_60f8;
const CND_ITEM_RATING_OP: u64 = 0x4000_004f_3622_60fb;
const CND_REPUTATION_RANK: u64 = 0x4000_004e_0c0f_2888;
const CND_REPUTATION_OP: u64 = 0x4000_004e_0c0f_288c;
const CND_COMMAND_RANK: u64 = 0x4000_0043_31eb_58c3;
const CND_COMMAND_RANK_OP: u64 = 0x4000_0043_31eb_58c4;
const CND_VALOR_RANK: u64 = 0x4000_004e_2b65_7778;
const CND_ACTIVITY_TYPE: u64 = 0x4000_004e_d2c7_0ba8;
const CND_WARZONE_TEAM: u64 = 0x4000_004f_5b09_3f68;
const CND_PERK_TAG_OP: u64 = 0x4000_004f_5c32_a439;
const CND_PERK_TAG_COUNT: u64 = 0x4000_004f_5c32_a43a;
const CND_APARTMENT_ACCESS: u64 = 0x4000_004f_59c3_c719;
const CND_BIND_POINT_OP: u64 = 0x4000_004f_77b0_4cd8;
const CND_BIND_POINT: u64 = 0x4000_004f_77b0_4cd9;
const CND_TARGET_ROLE: u64 = 0x4000_0045_2d41_bbf0;
const CND_ACTIVE_QUESTS: u64 = 0x4000_0044_f0b7_aff0;
const CND_TARGET_ADVANCED_CLASS: u64 = 0x4000_03d2_5f81_b761;
const CND_CHARACTER_TYPE: u64 = 0x4000_0046_2dbe_4982;
const CND_CLIENT_LANGUAGE: u64 = 0x4000_03d3_658f_e5e3;

/// A contact record's field for the companion it stands for (`cntNpcSpec`).
const CONTACT_NPC_SPEC: u64 = 0x4000_004e_0305_9eef;

/// A moment, in milliseconds since 1601, and how the current time must
/// compare with it.
const CND_TARGET_DATE_TIME: u64 = 0x4000_0043_86bf_3290;
const CND_IS_DATE_TIME_OP: u64 = 0x4000_0043_86bf_3291;
/// Milliseconds from 1601 to 1970.
const EPOCH_1601_MS: i64 = 11_644_473_600_000;

/// The faction ids `cnd.global.is_rep` and `cnd.global.is_imp` compare with.
const FACTION_REPUBLIC: i64 = 1_086_966_210_362_573_345;
const FACTION_EMPIRE: i64 = -1_855_280_666_668_608_219;

/// The content access `cnd.global.has_content_access.*` asks for: Knights of
/// the Fallen Empire, Knights of the Eternal Throne, Onslaught, Legacy of the
/// Sith and the expansion after it. The other numbers in the records are
/// promotions and collections.
const EXPANSIONS_HELD: [i64; 9] = [7000, 1922, 7001, 1932, 7020, 7021, 1940, 1942, 1943];

/// The id [`PlayerContext::faction`] holds for a Republic or Imperial
/// character.
pub fn faction_id(republic: bool) -> i64 {
    if republic {
        FACTION_REPUBLIC
    } else {
        FACTION_EMPIRE
    }
}

/// Now, as a `cnd.*` record writes a moment.
fn now_ms_since_1601() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| {
            i64::try_from(d.as_millis()).unwrap_or(i64::MAX - EPOCH_1601_MS)
        })
        + EPOCH_1601_MS
}

/// The day of the week of a moment, as `cnd.utility.day.*` number them: 1 is
/// Sunday and 7 is Saturday. The day is the UTC one.
fn day_of_the_week(ms_since_1601: i64) -> i64 {
    // 1 January 1601 was a Monday.
    (ms_since_1601.div_euclid(86_400_000) + 1).rem_euclid(7) + 1
}

/// A group of [`PlayerContext`] fields that are empty both when the player has
/// nothing and when the caller did not look.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fact {
    /// `completed_quests`, `active_quests` and `quest_variables`.
    Missions,
    /// `summoned_companion_id`, `companion_role`, `companion_items`,
    /// `unlocked_contacts` and `contact_influence`.
    Companions,
    /// `equipped_items` and `inventory_items`, or the same two by name.
    Items,
    /// `abilities`, which holds talents too.
    Abilities,
    /// `effects` and `effect_tags`.
    Effects,
    /// `active_world_events` and `active_world_event_ids`.
    Events,
}

/// What a companion does, as the role tests number it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    Heal = 2,
    Tank = 3,
    Damage = 4,
}

/// Character and world state tested by a `cnd.*` condition tree. A field that
/// is `None`, a level of 0 and a group missing from `filled` all mean that the
/// caller does not know, and a test that needs one is then unknown.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PlayerContext {
    /// The groups of fields the caller has filled in.
    pub filled: Vec<Fact>,
    pub class_id: Option<u64>,
    pub advanced_class_id: Option<u64>,
    pub discipline_id: Option<u64>,
    pub faction: Option<i64>,
    /// The side a script put the player on for now, when it is not `faction`.
    pub current_faction: Option<i64>,
    pub level: u8,
    /// Whether the area lowers the player's level.
    pub level_lowered: Option<bool>,
    pub area_id: Option<u64>,
    pub summoned_companion_id: Option<u64>,
    pub companion_role: Option<Role>,
    /// What the summoned companion wears.
    pub companion_items: Vec<u64>,
    pub equipped_items: Vec<u64>,
    pub inventory_items: Vec<u64>,
    /// The same two by record name (`itm.*`), for a caller that has no ids.
    pub equipped_item_names: Vec<String>,
    pub inventory_item_names: Vec<String>,
    /// The average rating of the gear the player wears.
    pub item_rating: Option<i64>,
    /// How many the player has of an item, by its record name. An item that is
    /// carried and not listed here is one whose number is not known.
    pub item_counts: HashMap<String, i64>,
    /// The abilities and talents the player has, by their records' ids or by
    /// their names hashed as [`play::rotation::ability`] does.
    pub abilities: Vec<u64>,
    /// The effects on the player, as the simulation names them: the name of
    /// the effect's ability, hashed by [`play::rotation::ability`].
    pub effects: Vec<u64>,
    pub effect_tags: Vec<i64>,
    /// Completed quest record IDs (`qst.*`).
    pub completed_quests: Vec<u64>,
    /// Active quest record IDs mapped to their current step number.
    pub active_quests: HashMap<u64, i64>,
    /// Active quest variable IDs mapped to their integer values.
    pub quest_variables: HashMap<u64, i64>,
    /// Unlocked companions, by their `npc.*` spec or their `nco.*` contact.
    pub unlocked_contacts: Vec<u64>,
    /// Influence totals, by the same ids.
    pub contact_influence: HashMap<u64, i64>,
    /// The status a script gave a contact, by the same ids and as
    /// [`contact_status_number`] numbers it.
    pub contact_statuses: HashMap<u64, i64>,
    /// Character Force alignment points (positive for Light, negative for Dark).
    pub alignment: Option<i64>,
    /// The combat styles the character has (`class.pc.advanced.*`).
    pub combat_styles: Option<Vec<u64>>,
    /// Whether the character may choose one more combat style.
    pub can_add_style: Option<bool>,
    pub walking: Option<bool>,
    pub resting: Option<bool>,
    /// Active world-event tags (for example `"Rakghoul_Alderaan"` or `"all"`).
    pub active_world_events: Vec<String>,
    /// Active world-event record IDs (`wev.*`).
    pub active_world_event_ids: Vec<u64>,
    /// How much the player has of each currency, by the currency's number.
    /// Credits are number 1. A currency that is not listed is one they have
    /// none of.
    pub currencies: Option<HashMap<i64, i64>>,
}

impl PlayerContext {
    /// Returns `true` if `quest_id` is in the completed quest set.
    pub fn is_quest_completed(&self, quest_id: u64) -> bool {
        self.completed_quests.contains(&quest_id)
    }

    /// The value of a quest variable: what was stored for it, else what the
    /// character's missions say when it is one of the terms the game works
    /// out (on the mission, finished it, neither). `None` when nothing says.
    fn quest_variable(&self, id: u64) -> Option<i64> {
        if let Some(value) = self.quest_variables.get(&id) {
            return Some(*value);
        }
        let quest = quest_of_variable(id);
        let (held, done) = (self.has_active_quest(quest), self.is_quest_completed(quest));
        Some(i64::from(match id & 0xffff {
            qst::QUEST_TERM_HELD => held,
            qst::QUEST_TERM_COMPLETED => done,
            qst::QUEST_TERM_NOT_STARTED => !held && !done,
            _ => return None,
        }))
    }

    /// Returns `true` if `quest_id` is currently active in the quest log.
    pub fn has_active_quest(&self, quest_id: u64) -> bool {
        self.active_quests.contains_key(&quest_id)
    }

    /// Returns `true` if `contact_id` is unlocked or currently summoned.
    pub fn has_contact(&self, contact_id: u64) -> bool {
        self.unlocked_contacts.contains(&contact_id)
            || self.summoned_companion_id == Some(contact_id)
    }

    /// Returns the recorded influence total for `contact_id`, defaulting to `0`.
    pub fn contact_influence(&self, contact_id: u64) -> i64 {
        self.contact_influence
            .get(&contact_id)
            .copied()
            .unwrap_or(0)
    }

    /// Returns `true` when the given world event ID or record name matches an
    /// active world event or the `"all"` wildcard tag.
    pub fn has_world_event(&self, event_id: Option<u64>, event_name: Option<&str>) -> bool {
        if self
            .active_world_events
            .iter()
            .any(|tag| tag.eq_ignore_ascii_case("all"))
        {
            return true;
        }
        if let Some(id) = event_id
            && (self.active_world_event_ids.contains(&id)
                // A script starts an event by its number, written with a sign.
                || self.active_world_events.iter().any(|tag| {
                    let tag = tag.trim();
                    tag.parse::<i64>().is_ok_and(|n| n as u64 == id)
                        || tag.parse::<u64>().is_ok_and(|n| n == id)
                }))
        {
            return true;
        }
        if let Some(name) = event_name {
            let lower = name.to_ascii_lowercase();
            return self.active_world_events.iter().any(|tag| {
                let tag_lower = tag.to_ascii_lowercase();
                !tag_lower.is_empty() && (lower == tag_lower || lower.contains(&tag_lower))
            });
        }
        false
    }

    fn place(&self) -> Option<Place> {
        self.area_id.and_then(Place::of)
    }
}

/// The quest a quest variable belongs to.
fn quest_of_variable(variable: u64) -> u64 {
    0xe000_0000_0000_0000 | (variable >> 16)
}

/// The name of a discipline's `dis.*` record, from the install names of its
/// advanced class and of its package: the Powertech's Pyrotech is `firebug`.
pub fn discipline_record(advanced: &str, key: &str) -> String {
    let key = match (advanced, key) {
        ("powertech", "pyrotech") => "firebug",
        (_, key) => key,
    };
    format!("dis.{advanced}.{key}")
}

/// The name of a class's `class.pc.*` record, from either of the names
/// OpenHero uses for it: the Jedi Consular's record is `jedi_wizard`.
pub fn class_record(class: &str) -> String {
    let class = class.strip_prefix("class.pc.").unwrap_or(class);
    format!(
        "class.pc.{}",
        crate::classes::ClassRoster::roster_story_key(class)
    )
}

/// The name of a combat style's `class.pc.advanced.*` record: the Sage's is
/// `force_wizard`.
pub fn style_record(advanced: &str) -> String {
    format!(
        "class.pc.advanced.{}",
        crate::classes::ClassRoster::roster_advanced_key(advanced)
    )
}

/// The number a `cnd.*` record knows a contact's status by, from the status a
/// script sets (`cntAllianceStatus_Dead`). `None` for a status whose number is
/// not known.
pub fn contact_status_number(status: &str) -> Option<i64> {
    let status = status.trim().to_ascii_lowercase();
    let word = status.strip_prefix("cntalliancestatus_").unwrap_or(&status);
    Some(match word {
        "hidden" => 2,
        "unavailable" => 3,
        "known" => 5,
        "joined" => 6,
        "summonable" => 7,
        "guest" => 8,
        "dead" => 9,
        _ => return None,
    })
}

/// The value the quest variable `variable` starts at, where its quest's record
/// gives one. The answer is remembered.
pub fn starting_value(install: &Install, catalog: &PrototypeCatalog, variable: u64) -> Option<i64> {
    InstallRecords { install, catalog }.starting_value(variable)
}

/// A test, or a whole condition, that could not be worked out.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Unknown {
    /// The name of the record that holds the test.
    record: String,
    why: String,
}

impl std::fmt::Display for Unknown {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: {}", self.record, self.why)
    }
}

/// What a test came to. `holds` is a guess when `unknown` says why.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Answer {
    holds: bool,
    unknown: Option<Unknown>,
}

/// One test's result: the answer, or a guess and why it is one.
type Tested = Result<bool, (bool, String)>;

/// Where the evaluator reads the game's records.
trait Records {
    fn record(&self, id: u64) -> Option<(String, Fields)>;
    fn name(&self, id: u64) -> Option<String>;

    /// The record of a condition. The same few are asked for many times.
    fn condition(&self, id: u64) -> Option<Arc<(String, Fields)>> {
        self.record(id).map(Arc::new)
    }

    /// The record of the quest with this text id.
    fn quest_of_text(&self, text: u64) -> Option<u64>;

    /// The value a quest variable starts at, where its quest gives one.
    fn starting_value(&self, variable: u64) -> Option<i64> {
        let (_, fields) = self.record(quest_of_variable(variable))?;
        qst::read(&fields)?.default_of(variable)
    }

    /// The companion a contact stands for.
    fn companion_of_contact(&self, contact: u64) -> Option<u64> {
        let (_, fields) = self.record(contact)?;
        id_of(&fields.fields, CONTACT_NPC_SPEC)
    }
}

/// The record that links each quest's text id to its record, and the map in
/// it that does.
const QUEST_LINKS_RECORD: &str = "qstSharedInformationPrototype";
const QUEST_LINKS: u64 = 0x4000_0034_b21e_56a2;

/// Each quest's record id by the quest's text id (`fmt_swtor::qst::TITLE`),
/// read once.
pub fn quest_owners(install: &Install, catalog: &PrototypeCatalog) -> &'static HashMap<u64, u64> {
    static OWNERS: OnceLock<HashMap<u64, u64>> = OnceLock::new();
    OWNERS.get_or_init(|| {
        let fields = catalog.fields_by_name(install, QUEST_LINKS_RECORD).ok();
        match fields.as_ref().and_then(|f| get(&f.fields, QUEST_LINKS)) {
            Some(Value::Map(entries)) => entries
                .iter()
                .filter_map(|(text, quest)| Some((int_value(text)? as u64, ref_id(quest)?)))
                .collect(),
            _ => HashMap::new(),
        }
    })
}

struct InstallRecords<'a> {
    install: &'a Install,
    catalog: &'a PrototypeCatalog,
}

/// A lookup that reads a whole record is remembered, since the same few are
/// asked for again for every spawner of an area.
fn remembered(
    cache: &'static OnceLock<Mutex<HashMap<u64, Option<u64>>>>,
    id: u64,
    read: impl FnOnce() -> Option<u64>,
) -> Option<u64> {
    let cache = cache.get_or_init(Default::default);
    if let Some(known) = cache.lock().ok().and_then(|c| c.get(&id).copied()) {
        return known;
    }
    let value = read();
    if let Ok(mut c) = cache.lock() {
        c.insert(id, value);
    }
    value
}

/// The condition records that were read, by their ids.
type KeptConditions = Mutex<HashMap<u64, Arc<(String, Fields)>>>;

/// The condition `id`, which is read only the first time. A record that could
/// not be read is asked for again the next time.
fn kept_condition(
    kept: &KeptConditions,
    id: u64,
    read: impl FnOnce() -> Option<(String, Fields)>,
) -> Option<Arc<(String, Fields)>> {
    if let Some(known) = kept.lock().ok().and_then(|k| k.get(&id).cloned()) {
        return Some(known);
    }
    let record = Arc::new(read()?);
    if let Ok(mut kept) = kept.lock() {
        kept.insert(id, Arc::clone(&record));
    }
    Some(record)
}

impl Records for InstallRecords<'_> {
    fn record(&self, id: u64) -> Option<(String, Fields)> {
        self.catalog.fields_and_name_by_id(self.install, id).ok()
    }

    fn condition(&self, id: u64) -> Option<Arc<(String, Fields)>> {
        // A modder's own records are files that can change at any time.
        if self.install.has_node_overrides() {
            return self.record(id).map(Arc::new);
        }
        static KEPT: OnceLock<KeptConditions> = OnceLock::new();
        kept_condition(KEPT.get_or_init(Default::default), id, || self.record(id))
    }

    fn name(&self, id: u64) -> Option<String> {
        self.catalog.name_by_id(self.install, id)
    }

    fn quest_of_text(&self, text: u64) -> Option<u64> {
        quest_owners(self.install, self.catalog).get(&text).copied()
    }

    fn starting_value(&self, variable: u64) -> Option<i64> {
        static STARTS: OnceLock<Mutex<HashMap<u64, Option<u64>>>> = OnceLock::new();
        remembered(&STARTS, variable, || {
            let (_, fields) = self.record(quest_of_variable(variable))?;
            Some(qst::read(&fields)?.default_of(variable)? as u64)
        })
        .map(|n| n as i64)
    }

    fn companion_of_contact(&self, contact: u64) -> Option<u64> {
        static COMPANIONS: OnceLock<Mutex<HashMap<u64, Option<u64>>>> = OnceLock::new();
        remembered(&COMPANIONS, contact, || {
            id_of(&self.record(contact)?.1.fields, CONTACT_NPC_SPEC)
        })
    }
}

/// Records from a [`PrototypeSource`], for the reader of a character's kit.
/// Such a source has no list of quests, so quest variables stay unknown there.
struct SourceRecords<'a, S: PrototypeSource + ?Sized>(&'a S);

impl<S: PrototypeSource + ?Sized> Records for SourceRecords<'_, S> {
    fn record(&self, id: u64) -> Option<(String, Fields)> {
        self.0.fields_and_name_by_id(id).ok()
    }

    fn name(&self, id: u64) -> Option<String> {
        self.record(id).map(|(name, _)| name)
    }

    fn quest_of_text(&self, _text: u64) -> Option<u64> {
        None
    }
}

/// Whether the `cnd.*` record `condition_id` holds, for a caller where a
/// refusal could block a story. A test that cannot be worked out is logged
/// once with its record's name, and a guess takes its place. The guess is that
/// a test nothing works out is met, and that a player whose value is not known
/// does not have it. `None` when the install does not hold the record.
pub fn evaluate_by_id(
    install: &Install,
    catalog: &PrototypeCatalog,
    condition_id: u64,
    ctx: &PlayerContext,
) -> Option<bool> {
    let records = InstallRecords { install, catalog };
    let condition = records.condition(condition_id)?;
    let (name, fields) = &*condition;
    let answer = evaluate(name, fields, ctx, &records, 0);
    if let Some(unknown) = &answer.unknown {
        log_once(
            &unknown.to_string(),
            if answer.holds { "met" } else { "not met" },
        );
    }
    Some(answer.holds)
}

/// [`evaluate_by_id`] for a caller that must not act on a guess: an error
/// says which record could not be worked out, and why.
pub fn evaluate_known_by_id(
    install: &Install,
    catalog: &PrototypeCatalog,
    condition_id: u64,
    ctx: &PlayerContext,
) -> Result<bool, String> {
    known_answer(condition_id, ctx, &InstallRecords { install, catalog })
}

/// [`evaluate_known_by_id`] for records that come from a [`PrototypeSource`].
/// It logs a condition that could not be worked out once.
pub fn evaluate_known_in<S: PrototypeSource + ?Sized>(
    source: &S,
    condition_id: u64,
    ctx: &PlayerContext,
) -> Result<bool, String> {
    let answer = known_answer(condition_id, ctx, &SourceRecords(source));
    if let Err(why) = &answer {
        log_once(why, "not met");
    }
    answer
}

fn known_answer(id: u64, ctx: &PlayerContext, records: &dyn Records) -> Result<bool, String> {
    let condition = records
        .condition(id)
        .ok_or_else(|| format!("no record {id:#018x}"))?;
    let (name, fields) = &*condition;
    let answer = evaluate(name, fields, ctx, records, 0);
    match answer.unknown {
        None => Ok(answer.holds),
        Some(unknown) => Err(unknown.to_string()),
    }
}

/// Logs a test that could not be worked out, once per record and reason.
fn log_once(why: &str, taken: &str) {
    static TOLD: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();
    if TOLD
        .get_or_init(Default::default)
        .lock()
        .is_ok_and(|mut told| told.insert(why.to_string()))
    {
        eprintln!("condition {why}. The condition is taken as {taken}.");
    }
}

/// How a record joins its tests.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Logic {
    All,
    Any,
    One,
}

fn evaluate(
    record: &str,
    fields: &Fields,
    ctx: &PlayerContext,
    records: &dyn Records,
    depth: usize,
) -> Answer {
    let unknown = |holds: bool, why: String| Answer {
        holds,
        unknown: Some(Unknown {
            record: record.to_string(),
            why,
        }),
    };
    let logic = match int_of(&fields.fields, known::CND_LOGIC).unwrap_or(1) {
        1 => Logic::All,
        2 => Logic::Any,
        3 => Logic::One,
        n => return unknown(true, format!("way {n} to join its tests is not known")),
    };
    let tests = match get(&fields.fields, known::CND_CONDITIONS) {
        Some(Value::List(tests)) if !tests.is_empty() => tests,
        _ => return unknown(true, "it holds no test".to_string()),
    };

    let mut answers: Vec<Answer> = Vec::with_capacity(tests.len());
    for test in tests {
        let Value::Object(clause) = test else {
            answers.push(unknown(true, "a test that is not an object".to_string()));
            continue;
        };
        let mut answer = match int_of(clause, known::CND_CONDITION_TYPE).unwrap_or(1) {
            KIND_NESTED => match id_of(clause, known::CND_NESTED_CONDITIONAL_ID) {
                None => unknown(true, "a nested condition with no id".to_string()),
                Some(_) if depth >= MAX_NESTING_DEPTH => {
                    unknown(true, "its conditions are nested too deeply".to_string())
                }
                Some(id) => match records.condition(id) {
                    Some(nested) => evaluate(&nested.0, &nested.1, ctx, records, depth + 1),
                    None => unknown(true, format!("no nested record {id:#018x}")),
                },
            },
            kind => match test_clause(kind, clause, ctx, records) {
                Ok(holds) => Answer {
                    holds,
                    unknown: None,
                },
                Err((guess, why)) => unknown(guess, why),
            },
        };
        answer.holds ^= flag(clause, known::CND_NEGATE);
        // One known answer can settle the rest, so nested records after it
        // are not read.
        let settles = answer.unknown.is_none()
            && match logic {
                Logic::All => !answer.holds,
                Logic::Any => answer.holds,
                Logic::One => false,
            };
        if settles {
            return answer;
        }
        answers.push(answer);
    }
    let met = answers.iter().filter(|a| a.holds).count();
    Answer {
        holds: match logic {
            Logic::All => met == answers.len(),
            Logic::Any => met > 0,
            Logic::One => met == 1,
        },
        unknown: answers.into_iter().find_map(|a| a.unknown),
    }
}

// The kinds of test, by their number in `cndConditionType`.
const KIND_FORCE_ALIGNMENT: i64 = 1;
const KIND_REPUTATION: i64 = 2;
const KIND_INFLUENCE: i64 = 3;
const KIND_GLOBAL_VARIABLE: i64 = 4;
const KIND_HAS_ITEMS: i64 = 5;
const KIND_SUMMONED_COMPANION: i64 = 6;
const KIND_CONTACT_STATUS: i64 = 7;
const KIND_VALOR_RANK: i64 = 8;
const KIND_CLASS: i64 = 9;
const KIND_FACTION: i64 = 10;
const KIND_WITH_EFFECT: i64 = 11;
const KIND_NESTED: i64 = 20;
const KIND_HAS_CONTACT: i64 = 21;
const KIND_FLASHPOINT_DIFFICULTY: i64 = 22;
const KIND_RAID_DIFFICULTY: i64 = 23;
const KIND_PAID_PERMISSION: i64 = 25;
const KIND_LEVEL: i64 = 27;
const KIND_ACHIEVEMENT: i64 = 28;
const KIND_CURRENCY: i64 = 29;
const KIND_SERVER_ALIGNMENT: i64 = 31;
const KIND_COMMAND_RANK: i64 = 32;
const KIND_MATCHES_SERVER_ALIGNMENT: i64 = 33;
const KIND_ACTIVITY_HIGHLIGHT: i64 = 34;
const KIND_DISCIPLINE: i64 = 35;
const KIND_WORLD_EVENT: i64 = 38;
const KIND_DATE_TIME: i64 = 42;
const KIND_AREA: i64 = 44;
const KIND_PHASE_TYPE: i64 = 46;
const KIND_AREA_FOCUS: i64 = 48;
const KIND_SUBSCRIPTION: i64 = 49;
const KIND_ITEM_RATING: i64 = 50;
const KIND_DAY_OF_THE_WEEK: i64 = 51;
const KIND_CONQUEST: i64 = 52;
const KIND_ENTITLEMENT: i64 = 59;
const KIND_TEST_SERVER: i64 = 60;
const KIND_GROUP_LEADER: i64 = 61;
const KIND_APARTMENT_KEY: i64 = 62;
const KIND_APARTMENT_OWNER: i64 = 63;
const KIND_GUILD_APARTMENT: i64 = 64;
const KIND_WARZONE_TEAM: i64 = 66;
const KIND_GUILD_GROUP: i64 = 69;
const KIND_GUILD_LEVEL: i64 = 70;
const KIND_GUILD_PERK: i64 = 72;
const KIND_GUILD_PERK_TAG: i64 = 73;
const KIND_ABILITY: i64 = 74;
const KIND_TALENT: i64 = 75;
const KIND_PVP_CHALLENGE: i64 = 76;
const KIND_BIND_POINT: i64 = 77;
const KIND_LEVEL_LOWERED: i64 = 78;
const KIND_IN_GUILD: i64 = 79;
const KIND_LOOT_DISCIPLINE: i64 = 87;
const KIND_REPUTATION_CAP: i64 = 88;
const KIND_STORE_CONNECTED: i64 = 90;
const KIND_CONQUEST_PLANET: i64 = 91;
const KIND_CONQUEST_REVIEW: i64 = 92;
const KIND_SEASON: i64 = 93;
const KIND_SEASON_OBJECTIVE: i64 = 94;
const KIND_SEASON_LEVEL: i64 = 95;
const KIND_SEASON_OBJECTIVE_CAP: i64 = 98;
const KIND_CAN_ADD_STYLE: i64 = 101;
const KIND_HAS_STYLE: i64 = 102;
const KIND_ACTIVE_QUEST_COUNT: i64 = 104;
const KIND_PVP_SEASON: i64 = 105;
const KIND_PVP_SEASON_OBJECTIVE: i64 = 106;
const KIND_SUMMONED_ROLE: i64 = 110;
const KIND_QUEST_ELIGIBLE_COUNT: i64 = 116;
const KIND_QUEST_ELIGIBLE: i64 = 117;
const KIND_ON_QUEST: i64 = 118;
const KIND_COMPLETED_QUEST: i64 = 119;
const KIND_ACTIVE_COMPANION: i64 = 120;
const KIND_ACTIVE_ROLE: i64 = 121;
const KIND_OBSERVABLE_EFFECT: i64 = 123;
const KIND_WALKING: i64 = 124;
const KIND_IS_COMPANION: i64 = 125;
const KIND_IS_PLAYER: i64 = 127;
const KIND_IS_PET: i64 = 128;
const KIND_IN_GROUP: i64 = 131;
const KIND_GROUP_FINDER_QUEUE: i64 = 132;
const KIND_GROUP_FINDER_GROUP: i64 = 134;
const KIND_CONTENT_DIFFICULTY: i64 = 136;
const KIND_LANGUAGE: i64 = 142;
const KIND_CHARACTER_TYPE: i64 = 144;
const KIND_RESTING: i64 = 145;

/// What a kind of test asks about that OpenHero has no state for, or that no
/// caller can say. These tests are refused by name.
fn refused(kind: i64) -> &'static str {
    match kind {
        37 => "whether the player may travel to a shared phase",
        40 => "whether a legacy unlock is owned",
        41 => "how much of the shop currency the player has",
        45 => "whether the player is in a phase",
        47 => "whether a collection item is unlocked",
        53 => "the summoned companion's level",
        67 => "whether a stronghold room is open",
        81 => "the player's crew skills",
        82 | 86 => "an item that is still in a loot window",
        83 => "how much room is left in the inventory",
        84 | 99 | 103 => "the item worn in one slot",
        85 => "loot the player was unlucky with",
        89 => "whether the player is on a mission of one category",
        97 => "a timed run",
        100 => "whether a combat style can be swapped for its mirror",
        111 => "whether the player has a ship",
        112 | 122 => "whether the player is on a chapter mission",
        113 => "how long the character has been played",
        114 => "whether a stronghold was bought",
        115 => "a weekly currency limit",
        126 => "whether the target is one kind of object",
        129 => "the player's body type",
        130 => "how far the player is through a story era",
        133 => "when the player last logged in",
        143 => "whether the player is on a taxi",
        _ => "something OpenHero does not know",
    }
}

/// Runs one test. An error holds a guess and why the answer is not known.
fn test_clause(kind: i64, clause: &[Field], ctx: &PlayerContext, records: &dyn Records) -> Tested {
    let int = |id: u64| int_of(clause, id).unwrap_or(0);
    // A comparison that is left out is the first one, "not equal to".
    let op = |id: u64| int_of(clause, id).unwrap_or(1);
    let reference = |id: u64| id_of(clause, id);
    // The answer when the caller filled in what the test needs, else the same
    // answer as a guess.
    let given = |fact: Fact, holds: bool| {
        if ctx.filled.contains(&fact) {
            Ok(holds)
        } else {
            Err((
                holds,
                format!("the caller did not say what the player's {fact:?} are"),
            ))
        }
    };
    let not_known = |what: &str| (false, format!("the player's {what} is not known"));
    let is_companion = |contact: u64| {
        ctx.summoned_companion_id.is_some_and(|summoned| {
            summoned == contact || records.companion_of_contact(contact) == Some(summoned)
        })
    };
    let has_contact = |contact: u64| {
        ctx.has_contact(contact)
            || records
                .companion_of_contact(contact)
                .is_some_and(|c| ctx.has_contact(c))
    };
    let influence = |contact: u64| {
        let id = if ctx.contact_influence.contains_key(&contact) {
            contact
        } else {
            records.companion_of_contact(contact).unwrap_or(contact)
        };
        ctx.contact_influence(id)
    };
    let in_stronghold = || match ctx.area_id {
        Some(_) => Ok(ctx.place() == Some(Place::Stronghold)),
        None => Err((true, "the player's area is not known".to_string())),
    };

    match kind {
        KIND_FORCE_ALIGNMENT => {
            let points = ctx.alignment.ok_or_else(|| not_known("alignment"))?;
            let target = int(CND_FORCE_ALIGNMENT_VALUE);
            // This comparison has an order of its own: darker than, at least
            // as dark, equal, at least as light, lighter than.
            match op(CND_FORCE_ALIGNMENT_COMPARISON) {
                1 => Ok(points < target),
                2 => Ok(points <= target),
                3 => Ok(points == target),
                4 => Ok(points >= target),
                5 => Ok(points > target),
                n => Err((true, format!("alignment comparison {n} is not known"))),
            }
        }
        KIND_INFLUENCE => {
            let contact = reference(CND_INFLUENCE_CONTACT_ID).or(ctx.summoned_companion_id);
            let target = match reference(CND_INFLUENCE_COMPARE_CONTACT_ID) {
                Some(other) => influence(other),
                None => int(CND_INFLUENCE_VALUE),
            };
            given(
                Fact::Companions,
                compare(
                    contact.map_or(0, influence),
                    target,
                    op(CND_INFLUENCE_COMPARISON),
                )?,
            )
        }
        KIND_GLOBAL_VARIABLE => test_variable(clause, ctx, records),
        KIND_HAS_ITEMS => test_items(clause, ctx, records),
        KIND_SUMMONED_COMPANION | KIND_ACTIVE_COMPANION => {
            let field = if kind == KIND_ACTIVE_COMPANION {
                CND_CONDITIONAL_ID
            } else {
                known::CND_SUMMONED_COMPANION_ID
            };
            given(
                Fact::Companions,
                // With no companion named, any companion will do.
                match reference(field) {
                    Some(contact) => is_companion(contact),
                    None => ctx.summoned_companion_id.is_some(),
                },
            )
        }
        KIND_CONTACT_STATUS => {
            let contact = reference(CND_CONTACT_STATUS_CONTACT_ID)
                .ok_or_else(|| (false, "a contact with no id".to_string()))?;
            let status = ctx.contact_statuses.get(&contact).or_else(|| {
                let companion = records.companion_of_contact(contact)?;
                ctx.contact_statuses.get(&companion)
            });
            test_contact_status(clause, has_contact(contact), status.copied())
                .and_then(|h| given(Fact::Companions, h))
        }
        KIND_HAS_CONTACT => {
            let contact = reference(CND_HAS_CONTACT_ID)
                .ok_or_else(|| (true, "a contact with no id".to_string()))?;
            given(Fact::Companions, has_contact(contact))
        }
        KIND_SUMMONED_ROLE | KIND_ACTIVE_ROLE => given(
            Fact::Companions,
            ctx.companion_role
                .is_some_and(|role| role as i64 == int(CND_TARGET_ROLE)),
        ),
        KIND_CLASS => test_class(clause, ctx),
        KIND_FACTION => {
            let mine = if flag(clause, CND_OF_FACTION_USE_CURRENT) {
                ctx.current_faction.or(ctx.faction)
            } else {
                ctx.faction
            };
            Ok(mine.ok_or_else(|| not_known("faction"))? == int(known::CND_OF_FACTION))
        }
        KIND_WITH_EFFECT | KIND_OBSERVABLE_EFFECT => test_effects(clause, ctx, records),
        KIND_LEVEL => {
            if ctx.level == 0 {
                return Err(not_known("level"));
            }
            compare(
                i64::from(ctx.level),
                int(known::CND_TARGET_LEVEL),
                op(known::CND_LEVEL_OP),
            )
        }
        KIND_LEVEL_LOWERED => ctx.level_lowered.ok_or_else(|| {
            (
                true,
                "whether the area lowers the player's level is not known".into(),
            )
        }),
        KIND_DISCIPLINE | KIND_LOOT_DISCIPLINE => {
            // Loot is only ever picked for the discipline the player uses.
            let mine = ctx.discipline_id.ok_or_else(|| not_known("discipline"))?;
            Ok(reference(known::CND_DISCIPLINE_ID) == Some(mine))
        }
        KIND_WORLD_EVENT => {
            let event = reference(CND_WEV_EVENT_ID)
                .ok_or_else(|| (true, "a world event with no id".to_string()))?;
            given(
                Fact::Events,
                ctx.has_world_event(Some(event), records.name(event).as_deref()),
            )
        }
        KIND_CURRENCY => match &ctx.currencies {
            Some(held) => compare(
                held.get(&int(CND_CURRENCY_TYPE)).copied().unwrap_or(0),
                int(CND_CURRENCY_AMOUNT),
                op(CND_CURRENCY_OP),
            ),
            None => Err((true, "the player's currencies are not read yet".to_string())),
        },
        KIND_DATE_TIME => compare(
            now_ms_since_1601(),
            int(CND_TARGET_DATE_TIME),
            op(CND_IS_DATE_TIME_OP),
        ),
        KIND_DAY_OF_THE_WEEK => {
            Ok(day_of_the_week(now_ms_since_1601()) == int(CND_DAY_OF_THE_WEEK))
        }
        KIND_AREA => {
            let here = ctx.area_id.ok_or_else(|| not_known("area"))?;
            Ok(reference(known::CND_AREA_ID) == Some(here))
        }
        KIND_PHASE_TYPE => {
            let wanted = op(CND_PHASE_TYPE);
            if ctx.area_id.is_none() {
                return Err((true, "the player's area is not known".to_string()));
            }
            // The phases inside an open planet are not told apart.
            if matches!(wanted, 1..=3 | 14) {
                return Err((
                    true,
                    "whether the player is in a phase is not known".to_string(),
                ));
            }
            Ok(match ctx.place() {
                None => false,
                Some(Place::Flashpoint) => wanted == 4,
                Some(Place::Warzone) => matches!(wanted, 5 | 15),
                Some(Place::SpaceMission) => wanted == 6,
                Some(Place::Operation) => wanted == 7,
                Some(Place::Ship) => matches!(wanted, 8 | 9),
                Some(Place::Starfighter) => wanted == 10,
                Some(Place::Arena) => wanted == 11,
                Some(Place::Stronghold) => wanted == 12,
                Some(Place::Flagship) => wanted == 13,
            })
        }
        // A flashpoint runs in its story mode (3), and OpenHero is played
        // alone, so its "solo only" difficulty (4) is met as well. Elsewhere
        // there is no difficulty (6).
        KIND_FLASHPOINT_DIFFICULTY => {
            ctx.area_id.ok_or_else(|| not_known("area"))?;
            let mode = ctx.area_id.and_then(crate::level_sync::mode_of);
            let now = mode.map_or(6, |mode| mode.difficulty());
            let wanted = op(CND_FLASHPOINT_DIFFICULTY);
            Ok(wanted == now || (now == 3 && wanted == 4))
        }
        // An operation runs in its story mode for eight players (1).
        KIND_RAID_DIFFICULTY => {
            ctx.area_id.ok_or_else(|| not_known("area"))?;
            Ok(ctx.place() == Some(Place::Operation) && int(CND_RAID_DIFFICULTY) == 1)
        }
        // The open world's own difficulty is story (1), veteran (2) or master
        // (3). OpenHero only has story.
        KIND_CONTENT_DIFFICULTY => compare(
            1,
            int(CND_CONDITIONAL_INTEGER),
            op(CND_CONDITIONAL_COMPARISON_OP),
        ),
        // Every OpenHero character is a standard one (1), and not one made for
        // a Master Mode challenge (2).
        KIND_CHARACTER_TYPE => Ok(op(CND_CHARACTER_TYPE) == 1),
        KIND_ITEM_RATING => compare(
            ctx.item_rating.ok_or_else(|| not_known("item rating"))?,
            int(CND_ITEM_RATING),
            op(CND_ITEM_RATING_OP),
        ),
        KIND_ABILITY | KIND_TALENT => {
            let field = if kind == KIND_TALENT {
                CND_TALENT_ID
            } else {
                known::CND_ABILITY_ID
            };
            let id = reference(field).ok_or_else(|| (true, "an ability with no id".to_string()))?;
            if ctx.abilities.contains(&id) {
                return Ok(true);
            }
            if let Some(name) = records.name(id) {
                if ctx.abilities.contains(&play::rotation::ability(&name).0) {
                    return Ok(true);
                }
                // A character's kit holds its class's abilities. A species' own
                // abilities, a mount and the like are learned elsewhere.
                if ["abl.racials.", "abl.player."]
                    .iter()
                    .any(|p| name.starts_with(p))
                {
                    return Err((
                        false,
                        format!("whether the player learned {name} is not known"),
                    ));
                }
            }
            given(Fact::Abilities, false)
        }
        KIND_CAN_ADD_STYLE => ctx.can_add_style.ok_or_else(|| {
            (
                true,
                "whether the player may add a combat style is not known".into(),
            )
        }),
        KIND_HAS_STYLE => {
            let styles = ctx
                .combat_styles
                .as_ref()
                .ok_or_else(|| (true, "the player's combat styles are not known".to_string()))?;
            Ok(reference(CND_TARGET_ADVANCED_CLASS).is_some_and(|id| styles.contains(&id)))
        }
        KIND_ON_QUEST | KIND_COMPLETED_QUEST => {
            let quest = reference(CND_CONDITIONAL_ID)
                .ok_or_else(|| (false, "a mission with no id".to_string()))?;
            given(
                Fact::Missions,
                if kind == KIND_ON_QUEST {
                    ctx.has_active_quest(quest)
                } else {
                    ctx.is_quest_completed(quest)
                },
            )
        }
        KIND_ACTIVE_QUEST_COUNT => given(
            Fact::Missions,
            compare(
                ctx.active_quests.len() as i64,
                int(CND_ACTIVE_QUESTS),
                op(known::CND_LEVEL_OP),
            )?,
        ),
        KIND_QUEST_ELIGIBLE | KIND_QUEST_ELIGIBLE_COUNT => Err((
            true,
            "whether a mission could be given is not worked out".to_string(),
        )),
        KIND_WALKING => ctx.walking.ok_or_else(|| {
            (
                true,
                "whether the player is walking is not known".to_string(),
            )
        }),
        KIND_RESTING => ctx.resting.ok_or_else(|| {
            (
                true,
                "whether the player is resting is not known".to_string(),
            )
        }),
        KIND_ACHIEVEMENT => Err((
            false,
            "OpenHero does not keep the achievements the player earned".to_string(),
        )),

        // The player of a stronghold owns it, and an owner holds the gold key
        // (2). Silver (3) and bronze (4) are for guests, and the last (5) is
        // for a guild's flagship.
        KIND_APARTMENT_KEY => Ok(in_stronghold()? && op(CND_APARTMENT_ACCESS) == 2),
        KIND_APARTMENT_OWNER => in_stronghold(),
        KIND_GUILD_APARTMENT => {
            in_stronghold()?;
            Ok(ctx.place() == Some(Place::Flagship))
        }
        // The player cannot choose where a stronghold's visitors arrive, so it
        // is always the default place (0).
        KIND_BIND_POINT => compare(0, int(CND_BIND_POINT), op(CND_BIND_POINT_OP)),

        // OpenHero has no accounts. The player has what a subscriber (3) with
        // every expansion has, and no promotion or shop purchase.
        KIND_SUBSCRIPTION => Ok(op(CND_SUBSCRIPTION_LEVEL) == 3),
        KIND_PAID_PERMISSION => Ok(true),
        KIND_ENTITLEMENT => Ok(EXPANSIONS_HELD.contains(&int(CND_ENTITLEMENT))),
        KIND_TEST_SERVER | KIND_STORE_CONNECTED => Ok(false),
        // Every area is a "player versus environment" one (2). OpenHero has no
        // "player versus player" copies of an area (3).
        KIND_AREA_FOCUS => Ok(op(CND_AREA_FOCUS) == 2),
        // The game runs with the English texts (2).
        KIND_LANGUAGE => Ok(op(CND_CLIENT_LANGUAGE) == 2),
        KIND_IS_PLAYER => Ok(true),
        KIND_IS_COMPANION | KIND_IS_PET => Ok(false),

        // OpenHero is played alone: it has no groups, guilds or matches.
        KIND_GROUP_LEADER
        | KIND_IN_GROUP
        | KIND_GROUP_FINDER_QUEUE
        | KIND_GROUP_FINDER_GROUP
        | KIND_GUILD_GROUP
        | KIND_GUILD_LEVEL
        | KIND_GUILD_PERK
        | KIND_IN_GUILD
        | KIND_PVP_CHALLENGE => Ok(false),
        KIND_GUILD_PERK_TAG => compare(0, int(CND_PERK_TAG_COUNT), op(CND_PERK_TAG_OP)),
        // The player is on no team (1).
        KIND_WARZONE_TEAM => Ok(op(CND_WARZONE_TEAM) == 1),

        // The live service runs these, and OpenHero runs none of them.
        KIND_CONQUEST
        | KIND_CONQUEST_PLANET
        | KIND_CONQUEST_REVIEW
        | KIND_SEASON
        | KIND_SEASON_OBJECTIVE
        | KIND_SEASON_OBJECTIVE_CAP
        | KIND_PVP_SEASON
        | KIND_PVP_SEASON_OBJECTIVE => Ok(false),
        KIND_SEASON_LEVEL => compare(0, int(known::CND_TARGET_LEVEL), op(known::CND_LEVEL_OP)),
        // No kind of activity is highlighted (1).
        KIND_ACTIVITY_HIGHLIGHT => Ok(op(CND_ACTIVITY_TYPE) == 1),
        // No side leads the server, so its alignment is neutral and nobody's
        // matches it.
        KIND_SERVER_ALIGNMENT => compare(
            0,
            int(CND_SERVER_ALIGNMENT_RANK),
            op(CND_SERVER_ALIGNMENT_OP),
        ),
        KIND_MATCHES_SERVER_ALIGNMENT => Ok(false),

        // OpenHero has no reputation, valor or renown, so each rank is 0.
        KIND_REPUTATION => compare(0, int(CND_REPUTATION_RANK), op(CND_REPUTATION_OP)),
        KIND_REPUTATION_CAP => Ok(false),
        KIND_VALOR_RANK => Ok(int(CND_VALOR_RANK) <= 0),
        KIND_COMMAND_RANK => compare(0, int(CND_COMMAND_RANK), op(CND_COMMAND_RANK_OP)),

        kind => Err((
            true,
            format!(
                "a test of kind {kind} asks about {}, which is not worked out",
                refused(kind)
            ),
        )),
    }
}

/// A mission variable compared with a value or with another variable.
fn test_variable(clause: &[Field], ctx: &PlayerContext, records: &dyn Records) -> Tested {
    let mut unknown = None;
    let mut value = |id: u64| {
        let id = log_variable_id(id, records);
        if id & 0xffff == qst::QUEST_TERM_ELIGIBLE && !ctx.quest_variables.contains_key(&id) {
            unknown = Some("whether a mission could be given is not worked out".to_string());
        }
        ctx.quest_variable(id)
            .or_else(|| records.starting_value(id))
            .unwrap_or(0)
    };
    let variable = id_of(clause, CND_GLOBAL_VARIABLE_ID)
        .ok_or_else(|| (true, "a mission variable with no id".to_string()))?;
    let actual = value(variable);
    let target = if flag(clause, CND_GLOBAL_VARIABLE_WITH_VARIABLE) {
        let other = id_of(clause, CND_GLOBAL_VARIABLE_VARIABLE_ID)
            .ok_or_else(|| (true, "a second mission variable with no id".to_string()))?;
        value(other)
    } else {
        // A left out value is "false", and "false" is 0.
        int_of(clause, CND_GLOBAL_VARIABLE_INTEGER_VALUE)
            .unwrap_or_else(|| i64::from(flag(clause, CND_GLOBAL_VARIABLE_BOOLEAN_VALUE)))
    };
    let op = int_of(clause, CND_GLOBAL_VARIABLE_COMPARISON).unwrap_or(1);
    let holds = compare(actual, target, op)?;
    match unknown {
        Some(why) => Err((holds, why)),
        None if ctx.filled.contains(&Fact::Missions) => Ok(holds),
        None => Err((
            holds,
            "the caller did not say what the player's Missions are".to_string(),
        )),
    }
}

/// A quest variable's id as the character's log holds it. A `cnd.*` record
/// names the quest by its text id, and the log by its record. Both keep the
/// variable's own number in the low 16 bits.
fn log_variable_id(id: u64, records: &dyn Records) -> u64 {
    records
        .quest_of_text(id & !0xffff)
        .map_or(id, |quest| quest << 16 | (id & 0xffff))
}

/// Whether the player, or their companion, has any of the listed items.
fn test_items(clause: &[Field], ctx: &PlayerContext, records: &dyn Records) -> Tested {
    let worn_only = flag(clause, known::CND_HAS_ITEMS_EQUIPPED);
    let Some(Value::Map(items)) = get(clause, known::CND_HAS_ITEMS).filter(|v| !is_unset(v)) else {
        return Err((true, "a test for items that lists none".to_string()));
    };
    let companion = match int_of(clause, CND_HAS_ITEM_TARGET).unwrap_or(1) {
        1 => false,
        2 => true,
        _ => {
            return Err((
                true,
                "what the player's target wears is not known".to_string(),
            ));
        }
    };
    let named = |id: u64| {
        let (worn, carried) = (&ctx.equipped_item_names, &ctx.inventory_item_names);
        if worn.is_empty() && (worn_only || carried.is_empty()) {
            return false;
        }
        records
            .name(id)
            .is_some_and(|name| worn.contains(&name) || (!worn_only && carried.contains(&name)))
    };
    let has = |id: u64| {
        if companion {
            ctx.companion_items.contains(&id)
        } else {
            ctx.equipped_items.contains(&id)
                || (!worn_only && ctx.inventory_items.contains(&id))
                || named(id)
        }
    };
    // The listed items the player has, and how many of each the test asks for.
    let mut found: Vec<(u64, i64)> = items
        .iter()
        .filter_map(|(id, count)| Some((ref_id(id)?, int_value(count).unwrap_or(1))))
        .filter(|(id, _)| has(*id))
        .collect();
    if !companion && found.iter().any(|(_, count)| *count > 1) {
        let number = |id: u64| {
            let name = records.name(id)?;
            ctx.item_counts.get(&name).copied()
        };
        found.retain(|(id, count)| *count <= 1 || number(*id).is_none_or(|n| n >= *count));
        for (id, count) in &mut found {
            if number(*id).is_some() {
                *count = 1;
            }
        }
    }
    let found = found.iter().map(|(_, count)| *count).min();
    let fact = if companion {
        Fact::Companions
    } else {
        Fact::Items
    };
    if !ctx.filled.contains(&fact) {
        return Err((
            found.is_some(),
            format!("the caller did not say what the player's {fact:?} are"),
        ));
    }
    match found {
        Some(count) if count > 1 => Err((
            true,
            format!("it asks for {count} of an item, and the player has an unknown number"),
        )),
        found => Ok(found.is_some()),
    }
}

/// Whether a contact is at one of the listed statuses. `status` is the one a
/// script gave the contact. Without it, all OpenHero keeps is whether the
/// player has the companion, which makes it one that can be summoned (7).
fn test_contact_status(clause: &[Field], has_contact: bool, status: Option<i64>) -> Tested {
    let statuses: Vec<i64> = match get(clause, CND_CONTACT_STATUS_STATUSES) {
        Some(Value::List(items)) => items.iter().filter_map(int_value).collect(),
        _ => Vec::new(),
    };
    if let Some(status) = status
        && !statuses.is_empty()
    {
        return Ok(statuses.contains(&status));
    }
    // Known (5), joined (6), summonable (7), a guest (8), waiting with an
    // alert (10) and reactivated (12) are the statuses of someone the player
    // has met. The others are of someone out of reach.
    let met = |status: &i64| matches!(status, 5..=8 | 10 | 12);
    let vague = |status: &i64| {
        if has_contact {
            *status != 7 && met(status)
        } else {
            // A contact who is not a companion yet can still be known.
            !matches!(status, 6 | 7 | 12)
        }
    };
    if has_contact && statuses.contains(&7) {
        return Ok(true);
    }
    if statuses.is_empty() || statuses.iter().any(vague) {
        return Err((
            has_contact,
            "OpenHero only keeps whether the player has a contact, and not its status".to_string(),
        ));
    }
    Ok(false)
}

fn test_class(clause: &[Field], ctx: &PlayerContext) -> Tested {
    let listed = |id: u64| match get(clause, id) {
        Some(Value::Map(entries)) if !entries.is_empty() => Some(
            entries
                .iter()
                .filter_map(|(k, _)| ref_id(k))
                .collect::<Vec<_>>(),
        ),
        _ => None,
    };
    let mut asked = false;
    let mut holds = true;
    for (field, mine, what) in [
        (known::CND_OF_CLASS_CLASSES, ctx.class_id, "class"),
        (
            known::CND_OF_CLASS_ADV_CLASSES,
            ctx.advanced_class_id,
            "combat style",
        ),
    ] {
        let Some(wanted) = listed(field) else {
            continue;
        };
        asked = true;
        match mine {
            Some(mine) => holds &= wanted.contains(&mine),
            None => return Err((false, format!("the player's {what} is not known"))),
        }
    }
    if !holds {
        return Ok(false);
    }
    if listed(CND_OF_CLASS_COMBAT_CLASSES).is_some() {
        return Err((
            true,
            "it asks which class the player's combat style comes from".to_string(),
        ));
    }
    if asked {
        Ok(true)
    } else {
        Err((true, "a test for a class that lists none".to_string()))
    }
}

thread_local! {
    static ASKED_ABOUT_EFFECTS: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Whether a condition tested on this thread since the last call looked at the
/// player's effects. A caller that keeps answers needs to ask again for changed
/// effects only then.
pub fn take_asked_about_effects() -> bool {
    ASKED_ABOUT_EFFECTS.take()
}

/// Whether the player is under any of the listed effects, or under one with
/// any of the listed tags.
fn test_effects(clause: &[Field], ctx: &PlayerContext, records: &dyn Records) -> Tested {
    ASKED_ABOUT_EFFECTS.set(true);
    let keys = |id: u64| match get(clause, id) {
        Some(Value::Map(entries)) => entries.as_slice(),
        _ => &[],
    };
    let (effects, tags) = (keys(CND_WITH_EFFECT_EFFECTS), keys(CND_WITH_EFFECT_TAGS));
    if effects.is_empty() && tags.is_empty() {
        return Err((true, "a test for an effect that lists none".to_string()));
    }
    if !ctx.filled.contains(&Fact::Effects) {
        return Err((
            true,
            "the caller did not say what the player's Effects are".to_string(),
        ));
    }
    let tagged = tags
        .iter()
        .filter_map(|(tag, _)| int_value(tag))
        .any(|tag| ctx.effect_tags.contains(&tag));
    if tagged || ctx.effects.is_empty() {
        return Ok(tagged);
    }
    Ok(effects
        .iter()
        .filter_map(|(ability, _)| records.name(ref_id(ability)?))
        .any(|name| ctx.effects.contains(&play::rotation::ability(&name).0)))
}

fn get(fields: &[Field], id: u64) -> Option<&Value> {
    fields.iter().find(|f| f.id == id).map(|f| &f.value)
}

fn int_of(fields: &[Field], id: u64) -> Option<i64> {
    get(fields, id).and_then(int_value)
}

fn flag(fields: &[Field], id: u64) -> bool {
    matches!(get(fields, id), Some(Value::Bool(true)))
}

/// A field that names a record or a variable. Some of them are stored as
/// plain numbers.
fn id_of(fields: &[Field], id: u64) -> Option<u64> {
    let value = get(fields, id)?;
    ref_id(value)
        .or_else(|| int_value(value).map(|n| n as u64))
        .filter(|id| *id != 0)
}

/// Whether a value says nothing: records carry many of their fields empty.
fn is_unset(v: &Value) -> bool {
    match v {
        Value::List(items) => items.is_empty(),
        Value::Map(entries) => entries.is_empty(),
        _ => false,
    }
}

fn ref_id(v: &Value) -> Option<u64> {
    match v {
        Value::Ref(id) | Value::Ref2(id) => Some(*id),
        _ => None,
    }
}

fn int_value(v: &Value) -> Option<i64> {
    match v {
        Value::Int(n) | Value::Enum(n) | Value::Time(n) => Some(*n),
        Value::Bool(b) => Some(i64::from(*b)),
        _ => None,
    }
}

/// Compares two numbers the way a `cndComparison` value says: 1 is "not equal
/// to", 2 "less than", 3 "at most", 4 "equal to", 5 "at least" and 6 "greater
/// than".
fn compare(actual: i64, target: i64, op: i64) -> Tested {
    Ok(match op {
        1 => actual != target,
        2 => actual < target,
        3 => actual <= target,
        4 => actual == target,
        5 => actual >= target,
        6 => actual > target,
        n => return Err((true, format!("comparison {n} is not known"))),
    })
}

#[cfg(test)]
mod kept_condition_tests {
    use super::*;

    #[test]
    fn a_condition_is_read_once_and_a_failed_read_is_tried_again() {
        let kept = KeptConditions::default();
        let record = || {
            let fields = Fields {
                header_ids: Vec::new(),
                class: 0,
                fields: Vec::new(),
            };
            ("cnd.test".to_string(), fields)
        };
        assert!(kept_condition(&kept, 1, || None).is_none());
        let first = kept_condition(&kept, 1, || Some(record())).expect("it was read");
        assert_eq!(*first, record());
        let again = kept_condition(&kept, 1, || panic!("it is known")).expect("it is known");
        assert!(Arc::ptr_eq(&first, &again));
        // Another condition is a record of its own.
        assert!(kept_condition(&kept, 2, || None).is_none());
    }
}

#[cfg(test)]
#[path = "conditions_tests.rs"]
mod tests;
