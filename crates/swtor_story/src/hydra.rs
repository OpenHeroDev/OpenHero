//! The world's scripts (`hyd.…` records): what an event (a trigger
//! volume's "On Enter", a phase's "On Exit") does, read as data.
//!
//! A script maps event names to groups of actions. An action has a name
//! ("Set Quest State", "Play Conversation") and an argument: a record name,
//! or a key of the script's own toolbox, which names the quest variable a
//! "Set Quest State" sets (`qst.….arm_yourself.hook_go_tremels_office`).
//! Each group carries its conditions (a quest variable compared with a
//! value, joined by "and", "or", or "not"), an optional random-draw weight,
//! and an ordered list of timed action blocks.
//!
//! Trigger volumes are `\engine\trigger.trg` instances in an area's rooms;
//! the script they run is named on the instance ([`TRIGGER_SCRIPT`]).

use fmt_swtor::gom::fields::{Field, Value};

/// A script's own FQN reference (`hydScriptFQN`).
const SCRIPT_FQN: u64 = 0x4000_000a_4e63_e81c;
/// Whether the script is a space-combat script (`hydIsSpace`).
const IS_SPACE: u64 = 0x4000_000c_d6b8_0e69;
/// A script's events, by name (`hydScriptMap`).
const EVENTS: u64 = 0x4000_0001_e389_e2e3;
/// An event's authored hook name (`hydHook`).
const EVENT_HOOK: u64 = 0x4000_0001_e3c4_5ddd;
/// An event's groups (`hydScriptBlocks`).
const GROUPS: u64 = 0x4000_0001_e52e_3b17;
/// An event's trigger settings (`hydTriggerBlock`).
const TRIGGER_BLOCK: u64 = 0x4000_0002_c13a_aad0;
/// When true, evaluate and run all passing groups instead of stopping at first (`hydFireAllPassingBlocks`).
const FIRE_ALL_PASSING_BLOCKS: u64 = 0x4000_004f_8364_8418;

/// `hydTriggerBlock` member fields.
const TRIGGER_INSTIGATED_BY_PLAYER: u64 = 0x4000_0002_bb83_598f;
const TRIGGER_INSTIGATED_BY_COMPANION: u64 = 0x4000_0002_bb83_5990;
const TRIGGER_INSTIGATED_BY_NPC: u64 = 0x4000_0002_bb83_5991;
const TRIGGER_INSTIGATED_BY_CUSTOM: u64 = 0x4000_0002_bb83_5992;
const TRIGGER_CUSTOM_INSTIGATORS: u64 = 0x4000_0002_bb83_5993;
const TRIGGER_DEACTIVATE_FOR_INSTIGATOR_ONLY: u64 = 0x4000_0002_bb83_5994;
const TRIGGER_REACTIVATE_AFTER_TIMER: u64 = 0x4000_0002_bb83_5995;
const TRIGGER_REACTIVATE_TIME: u64 = 0x4000_0002_bb83_5996;
const TRIGGER_DEACTIVATE_FOR: u64 = 0x4000_0005_6451_3cfb;

/// A group's action blocks (`hydActionBlocks`), each holding timed actions.
const ACTION_BLOCKS: u64 = 0x4000_0001_e52e_42ef;
/// An action block's delay offset in seconds (`hydActionTime`).
const ACTION_TIME: u64 = 0x4000_0001_e9b9_3dcd;
/// An action block's ordered commands (`hydActions`).
const ACTIONS: u64 = 0x4000_0001_e534_715a;
/// An action or condition term's name (`hydAction`).
const ACTION_NAME: u64 = 0x4000_0001_e534_6fa0;
/// An action or condition term's value (`hydValue`).
const ACTION_ARG: u64 = 0x4000_0001_e534_6faf;
/// Marks an action or condition term as ignored (`hydIgnore`).
const IGNORE: u64 = 0x4000_0003_b970_d7ce;
/// Marks an action with `hydWait`.
const ACTION_WAIT: u64 = 0x4000_0002_c1e8_9e13;
/// Queue target actor key (`hydQueueObject`).
const QUEUE_OBJECT: u64 = 0x4000_0027_9756_f193;
/// Typed option maps on actions and condition terms.
const OPTION_INT_VALUES: u64 = 0x4000_0043_8bc8_1b80;
const OPTION_STR_VALUES: u64 = 0x4000_0043_8bc8_1b81;
const OPTION_ID_VALUES: u64 = 0x4000_0043_8bc8_1b82;
const OPTION_FLOAT_VALUES: u64 = 0x4000_0043_8bc8_1b83;
const OPTION_BOOL_VALUES: u64 = 0x4000_03d2_8484_f770;
const OPTION_STR_STR_MAPS: u64 = 0x4000_03d2_88e5_e090;

/// The script's toolbox: key -> a named entry (`hydToolbox`).
const TOOLBOX: u64 = 0x4000_001c_ed10_e6a0;
const TOOLBOX_NAME: u64 = 0x4000_0002_080c_e2d2;
/// A toolbox entry's record or quest variable id (`hydHintID`).
const TOOLBOX_REF: u64 = 0x4000_0002_080c_e2f1;
/// A toolbox entry's actor category (`hydObjectType`).
const TOOLBOX_OBJECT_TYPE: u64 = 0x4000_0002_f21c_80b6;
/// A toolbox entry's tag (`hydTag`).
const TOOLBOX_TAG: u64 = 0x4000_0043_d5fb_02d0;
/// A toolbox entry's search scope (`hydObjectSearchScope`).
const TOOLBOX_SEARCH_SCOPE: u64 = 0x4000_0002_eeb9_d0ae;
/// A toolbox entry's compiled id list (`hydCompiledIdList`).
const TOOLBOX_COMPILED_IDS: u64 = 0x4000_001c_ed10_e6a5;

/// A group's conditions (`hydConditionBlock`): flat terms, join operator,
/// weight, and optional compiled postfix program.
const GROUP_CONDITIONS: u64 = 0x4000_0001_e52e_4395;
const CONDITION_LIST: u64 = 0x4000_0002_9e1f_7013;
const CONDITION_JOIN: u64 = 0x4000_0002_9e1f_7025;
/// A group's random-draw weight (`hydConditionWeight`), stored inside `hydConditionBlock`.
const CONDITION_WEIGHT: u64 = 0x4000_0005_7fee_a290;
/// Compiled postfix condition program (`hydCompiledConditionList`).
const COMPILED_CONDITION_LIST: u64 = 0x4000_0034_bc12_6750;
/// Condition options / negation (`hydOptions`): `"not"` turns a condition test round;
/// on actions carries quantity, contact FQN, or other string options.
const CONDITION_NOT: u64 = 0x4000_0002_9014_4511;
/// What an action or a condition is about, as a toolbox key (`hydObject`).
const SUBJECT: u64 = 0x4000_001c_ed10_e6a4;

/// Built-in actor FNV-1a-64 uppercase keys (`hydObject`).
pub const ACTOR_OBJECT_SELF: i64 = 0x938f_edda_5b1f_49a8_u64 as i64;
pub const ACTOR_INSTIGATOR: i64 = 0x96f1_0654_88f8_e405_u64 as i64;
pub const ACTOR_PHASE_OWNER: i64 = 0x387e_bea0_867c_b7bf_u64 as i64;
pub const ACTOR_INSTIGATOR_GROUP: i64 = 0x278e_443a_c25f_c106_u64 as i64;
pub const ACTOR_INSTIGATOR_OWNER: i64 = 0x84c7_0d31_387d_164a_u64 as i64;

/// The subject key that names nothing / `OBJECT SELF`.
const NO_SUBJECT: i64 = ACTOR_OBJECT_SELF;

/// The room instance property naming the script a trigger volume runs.
pub const TRIGGER_SCRIPT: u32 = 0xd84f_b395;

/// Computes the 64-bit FNV-1a hash of an upper-cased actor selector string.
pub const fn fnv1a_64_upper(s: &str) -> u64 {
    let bytes = s.as_bytes();
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    let mut i = 0;
    while i < bytes.len() {
        let mut b = bytes[i];
        if b >= b'a' && b <= b'z' {
            b -= 32;
        }
        h ^= b as u64;
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
        i += 1;
    }
    h
}

/// Resolves a built-in FNV-1a-64 actor key to its canonical uppercase selector name.
pub fn builtin_actor_name(key: i64) -> Option<&'static str> {
    const SELF_KEY: i64 = fnv1a_64_upper("SELF") as i64;
    const PHASE_OWNER_GROUP_KEY: i64 = fnv1a_64_upper("PHASE OWNER GROUP") as i64;
    const PHASE_OCCUPANTS_KEY: i64 = fnv1a_64_upper("PHASE OCCUPANTS") as i64;
    const EFFECT_TARGET_KEY: i64 = fnv1a_64_upper("EFFECT TARGET") as i64;
    const INSTIGATOR_COMPANION_KEY: i64 = fnv1a_64_upper("INSTIGATOR COMPANION") as i64;
    const CURRENT_KEY: i64 = fnv1a_64_upper("CURRENT") as i64;
    const RAID_KEY: i64 = fnv1a_64_upper("RAID") as i64;

    match key {
        0 | ACTOR_OBJECT_SELF => Some("OBJECT SELF"),
        SELF_KEY => Some("SELF"),
        ACTOR_INSTIGATOR => Some("INSTIGATOR"),
        ACTOR_INSTIGATOR_GROUP => Some("INSTIGATOR GROUP"),
        ACTOR_INSTIGATOR_OWNER => Some("INSTIGATOR OWNER"),
        INSTIGATOR_COMPANION_KEY => Some("INSTIGATOR COMPANION"),
        ACTOR_PHASE_OWNER => Some("PHASE OWNER"),
        PHASE_OWNER_GROUP_KEY => Some("PHASE OWNER GROUP"),
        PHASE_OCCUPANTS_KEY => Some("PHASE OCCUPANTS"),
        EFFECT_TARGET_KEY => Some("EFFECT TARGET"),
        CURRENT_KEY => Some("CURRENT"),
        RAID_KEY => Some("RAID"),
        _ => None,
    }
}

/// Actor category from `hydObjectType` (`0x40000002f21c80b6`), covering all 40
/// authored enum values.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum ActorType {
    #[default]
    Unknown,
    Placeable,
    Npc,
    Stage,
    Player,
    Variable,
    Spawner,
    Item,
    Ability,
    Mapnote,
    Worldbuild,
    Hook,
    Ambient,
    ObjectSelf,
    Instigator,
    Speaker,
    Listener,
    Companion,
    Transmission,
    Conversation,
    VariableString,
    Group,
    Quest,
    Trigger,
    Encounter,
    PhaseOwner,
    PhaseOccupants,
    NearestPhaseOccupant,
    DynPlaceable,
    Gyp,
    WzArbiter,
    WzCounter,
    WzControlState,
    WzScore,
    WzTeam,
    VariableItem,
    WzTimer,
    Region,
    RegionOccupants,
    DynPlaceableActual,
    Other(i64),
}

impl ActorType {
    /// Decodes a `hydObjectType` enum integer (1..=40).
    pub fn from_raw(v: i64) -> Self {
        match v {
            1 => Self::Unknown,
            2 => Self::Placeable,
            3 => Self::Npc,
            4 => Self::Stage,
            5 => Self::Player,
            6 => Self::Variable,
            7 => Self::Spawner,
            8 => Self::Item,
            9 => Self::Ability,
            10 => Self::Mapnote,
            11 => Self::Worldbuild,
            12 => Self::Hook,
            13 => Self::Ambient,
            14 => Self::ObjectSelf,
            15 => Self::Instigator,
            16 => Self::Speaker,
            17 => Self::Listener,
            18 => Self::Companion,
            19 => Self::Transmission,
            20 => Self::Conversation,
            21 => Self::VariableString,
            22 => Self::Group,
            23 => Self::Quest,
            24 => Self::Trigger,
            25 => Self::Encounter,
            26 => Self::PhaseOwner,
            27 => Self::PhaseOccupants,
            28 => Self::NearestPhaseOccupant,
            29 => Self::DynPlaceable,
            30 => Self::Gyp,
            31 => Self::WzArbiter,
            32 => Self::WzCounter,
            33 => Self::WzControlState,
            34 => Self::WzScore,
            35 => Self::WzTeam,
            36 => Self::VariableItem,
            37 => Self::WzTimer,
            38 => Self::Region,
            39 => Self::RegionOccupants,
            40 => Self::DynPlaceableActual,
            other => Self::Other(other),
        }
    }
}

/// Lookup scope from `hydObjectSearchScope` (`0x40000002eeb9d0ae`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum SearchScope {
    #[default]
    Instance,
    TagNearest,
    TagAll,
    TagReference,
    Other(i64),
}

impl SearchScope {
    pub fn from_raw(v: i64) -> Self {
        match v {
            1 => Self::Instance,
            2 => Self::TagNearest,
            3 => Self::TagAll,
            4 => Self::TagReference,
            other => Self::Other(other),
        }
    }
}

/// Deactivation scope from `hydTriggerDeactivateFor` (`0x4000000564513cfb`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum DeactivateFor {
    #[default]
    Uninitialized,
    Instigator,
    Group,
    Everyone,
    Other(i64),
}

impl DeactivateFor {
    pub fn from_raw(v: i64) -> Self {
        match v {
            1 => Self::Uninitialized,
            2 => Self::Instigator,
            3 => Self::Group,
            4 => Self::Everyone,
            other => Self::Other(other),
        }
    }
}

/// Event trigger settings decoded from `hydTriggerBlock` (`0x40000002c13aaad0`).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct TriggerBlock {
    pub instigated_by_player: bool,
    pub instigated_by_companion: bool,
    pub instigated_by_npc: bool,
    pub instigated_by_custom: bool,
    pub custom_instigators: Vec<String>,
    pub deactivate_for_instigator_only: bool,
    pub reactivate_after_timer: bool,
    /// Cooldown duration in seconds (`hydTriggerReactivateTime`).
    pub reactivate_time: f32,
    pub deactivate_for: DeactivateFor,
}

impl TriggerBlock {
    /// Whether a player crossing is permitted by this trigger block.
    pub fn allows_player(&self) -> bool {
        self.instigated_by_player
            || (!self.instigated_by_companion
                && !self.instigated_by_npc
                && !self.instigated_by_custom)
    }

    /// Whether a companion crossing is permitted by this trigger block.
    pub fn allows_companion(&self, companion_fqn: Option<&str>) -> bool {
        if !self.instigated_by_companion {
            return false;
        }
        if self.custom_instigators.is_empty() {
            return true;
        }
        companion_fqn.is_some_and(|fqn| {
            self.custom_instigators
                .iter()
                .any(|c| c.eq_ignore_ascii_case(fqn))
        })
    }

    /// Whether an NPC crossing is permitted by this trigger block.
    pub fn allows_npc(&self, npc_fqn: Option<&str>) -> bool {
        if !self.instigated_by_npc && !self.instigated_by_custom {
            return false;
        }
        if self.instigated_by_custom && !self.custom_instigators.is_empty() {
            return npc_fqn.is_some_and(|fqn| {
                self.custom_instigators
                    .iter()
                    .any(|c| c.eq_ignore_ascii_case(fqn))
            });
        }
        self.instigated_by_npc
    }
}

/// Typed option maps attached to a Hydra action or condition term.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct ActionOptions {
    pub int_values: Vec<(i64, i64)>,
    pub string_values: Vec<(i64, String)>,
    pub id_values: Vec<(i64, u64)>,
    pub float_values: Vec<(i64, f32)>,
    pub bool_values: Vec<(i64, bool)>,
    pub string_to_string_maps: Vec<(i64, Vec<(String, String)>)>,
}

impl ActionOptions {
    pub fn is_empty(&self) -> bool {
        self.int_values.is_empty()
            && self.string_values.is_empty()
            && self.id_values.is_empty()
            && self.float_values.is_empty()
            && self.bool_values.is_empty()
            && self.string_to_string_maps.is_empty()
    }

    /// First integer option value, if any (e.g. item count on `Give Items`/`Take Items`).
    pub fn first_int(&self) -> Option<i64> {
        self.int_values.first().map(|(_, v)| *v)
    }

    /// First reference id option value, if any (e.g. mission ref on `Set Quest State`).
    pub fn first_id(&self) -> Option<u64> {
        self.id_values.first().map(|(_, v)| *v)
    }

    /// Look up an integer option value by its key.
    pub fn int_by_key(&self, key: i64) -> Option<i64> {
        self.int_values
            .iter()
            .find_map(|(k, v)| (*k == key).then_some(*v))
    }

    /// Look up a string option value by its key.
    pub fn string_by_key(&self, key: i64) -> Option<&str> {
        self.string_values
            .iter()
            .find_map(|(k, v)| (*k == key).then_some(v.as_str()))
    }

    /// Look up a reference id option value by its key.
    pub fn id_by_key(&self, key: i64) -> Option<u64> {
        self.id_values
            .iter()
            .find_map(|(k, v)| (*k == key).then_some(*v))
    }
}

/// One action of a script.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Action {
    /// "Set Quest State", "Play Conversation", …
    pub name: String,
    /// Its argument as stored, resolved through the toolbox when it is a
    /// key of it (a quest variable's or a record's full name).
    pub arg: String,
    /// What it acts on, when the toolbox names it (the spawner a "Play
    /// Ambush Conversation" plays on).
    pub subject: Option<Term>,
    /// Raw `hydObject` actor key (for built-in selectors like `INSTIGATOR`
    /// or `PHASE OWNER` that are not stored in `hydToolbox`).
    pub subject_key: Option<i64>,
    /// True when `hydIgnore` is set on this action.
    pub ignored: bool,
    /// True when `hydWait` is set on this action.
    pub wait: bool,
    /// Optional `hydQueueObject` actor key.
    pub queue_object: Option<i64>,
    /// Optional `hydOptions` string (e.g. quantity or contact FQN).
    pub options_str: Option<String>,
    /// Optional typed option maps (`hydOption*Values`).
    pub options: ActionOptions,
}

/// One timed action block of a group (`hydActionBlocks[]`).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct ActionBlock {
    /// Delay offset in seconds from event dispatch (`hydActionTime`).
    pub action_time: f32,
    /// Commands in this block, in authored order.
    pub actions: Vec<Action>,
}

/// A toolbox entry: a record's or a quest variable's full name, its id,
/// actor category, tag, search scope, and compiled id list.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Term {
    pub name: String,
    pub id: Option<u64>,
    pub actor_type: ActorType,
    pub tag: Option<String>,
    pub search_scope: Option<SearchScope>,
    pub compiled_ids: Vec<u64>,
}

/// One test of a group: `subject op value`, such as
/// `qst.….high_tech_savages.is_on_quest == true`. `value` is a literal
/// (`true`, `False`, a number) or another variable's full name.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Condition {
    pub subject: Option<Term>,
    /// Raw `hydObject` actor key (for built-in selectors not in `hydToolbox`).
    pub subject_key: Option<i64>,
    /// "==", "!=", "<", … or a named test ("Is Phase Owner"). HTML entities
    /// (`&lt;`, `&gt;`) are normalized to `<`, `>`.
    pub op: String,
    pub value: String,
    /// The test is turned round: it holds when `subject op value` does not.
    pub negated: bool,
    /// True when `hydIgnore` is set on this condition term.
    pub ignored: bool,
}

/// One group of an event: its timed action blocks, flattened actions,
/// conditions, and optional random-draw weight.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Group {
    /// Flattened actions across all `action_blocks` (preserved for callers
    /// that do not need per-block timing).
    pub actions: Vec<Action>,
    /// Ordered timed action blocks preserving per-block `hydActionTime` offsets.
    pub action_blocks: Vec<ActionBlock>,
    pub conditions: Vec<Condition>,
    /// The conditions join with "or" rather than "and".
    pub any: bool,
    /// Raw logical join operator (`"and"`, `"or"`, `"not"`).
    pub condition_op: String,
    /// Optional random-draw weight (`hydConditionWeight`).
    pub weight: Option<i64>,
    /// Optional compiled postfix condition token list (`hydCompiledConditionList`).
    pub compiled_condition: Vec<u64>,
}

impl Group {
    /// Whether the group may run, given each condition's truth (`None`
    /// when it can't be told). Ignored terms are skipped; unknown conditions
    /// count as holding for backward compatibility.
    pub fn holds(&self, test: &mut dyn FnMut(&Condition) -> Option<bool>) -> bool {
        let mut active = self.conditions.iter().filter(|c| !c.ignored).peekable();
        if active.peek().is_none() {
            return true;
        }
        let mut results = active.map(|c| test(c).unwrap_or(true));
        if self.any {
            results.any(|r| r)
        } else {
            results.all(|r| r)
        }
    }

    /// Three-valued condition evaluation (`Some(true)`, `Some(false)`, or
    /// `None` for unknown), skipping `ignored` terms and honoring `"and"`,
    /// `"or"`, and `"not"` join operators.
    ///
    /// - In `"and"`, any `Some(false)` yields `Some(false)` even if another
    ///   term is `None`; otherwise any `None` yields `None`; otherwise `Some(true)`.
    /// - In `"or"`, any `Some(true)` yields `Some(true)` even if another
    ///   term is `None`; otherwise any `None` yields `None`; otherwise `Some(false)`.
    /// - In `"not"`, none of the conditions may hold: evaluates as `"or"` and
    ///   inverts `Some(b)` while leaving `None` as `None` (any `Some(true)`
    ///   yields `Some(false)` even if another term is `None`; all `Some(false)`
    ///   yields `Some(true)`; otherwise `None`).
    pub fn eval_three_valued(
        &self,
        test: &mut dyn FnMut(&Condition) -> Option<bool>,
    ) -> Option<bool> {
        let active: Vec<&Condition> = self.conditions.iter().filter(|c| !c.ignored).collect();
        if active.is_empty() {
            return Some(true);
        }
        let op = self.condition_op.trim();
        let is_not = op.eq_ignore_ascii_case("not");
        if is_not || self.any || op.eq_ignore_ascii_case("or") {
            let mut saw_unknown = false;
            for c in active {
                match test(c) {
                    Some(true) => return Some(!is_not),
                    Some(false) => {}
                    None => saw_unknown = true,
                }
            }
            if saw_unknown { None } else { Some(is_not) }
        } else {
            let mut saw_unknown = false;
            for c in active {
                match test(c) {
                    Some(false) => return Some(false),
                    Some(true) => {}
                    None => saw_unknown = true,
                }
            }
            if saw_unknown { None } else { Some(true) }
        }
    }

    /// The conversations the group plays (skipping ignored actions).
    pub fn conversations(&self) -> Vec<String> {
        self.actions
            .iter()
            .filter(|a| !a.ignored && a.name.contains("Conversation") && a.arg.starts_with("cnv."))
            .map(|a| a.arg.clone())
            .collect()
    }

    /// The quest variables the group sets ("Set Quest State", skipping ignored actions).
    pub fn sets(&self) -> Vec<(String, String)> {
        self.actions
            .iter()
            .filter(|a| !a.ignored && a.name.eq_ignore_ascii_case("Set Quest State"))
            .filter_map(|a| split_variable(&a.arg))
            .collect()
    }

    /// The quest variables the group assigns (`= 1 …most_recently_used_holo`),
    /// as `(variable id, new value)`. Handles `=`, `+=`, `+`, and `-=` with a
    /// literal number or truth, skipping ignored actions.
    pub fn assignments(&self, current: impl Fn(u64) -> i64) -> Vec<(u64, i64)> {
        self.actions
            .iter()
            .filter(|a| !a.ignored)
            .filter_map(|a| {
                let id = a.subject.as_ref()?.id?;
                let v = a.arg.trim();
                let n = if v.eq_ignore_ascii_case("true") {
                    1
                } else if v.eq_ignore_ascii_case("false") {
                    0
                } else {
                    v.parse::<i64>().ok()?
                };
                Some(match a.name.trim() {
                    "=" => (id, n),
                    "+=" | "+" => (id, current(id) + n),
                    "-=" | "-" => (id, current(id) - n),
                    _ => return None,
                })
            })
            .collect()
    }
}

/// One event of a script and every action its groups hold.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Event {
    pub name: String,
    pub actions: Vec<Action>,
    pub groups: Vec<Group>,
    /// Trigger audience and reactivation settings (`hydTriggerBlock`).
    pub trigger: Option<TriggerBlock>,
    /// When true, evaluate and run all passing groups (`hydFireAllPassingBlocks`).
    pub fire_all_passing_blocks: bool,
}

impl Event {
    /// The group the game runs: the first, in order, whose conditions hold.
    pub fn first_group(&self, mut test: impl FnMut(&Condition) -> Option<bool>) -> Option<&Group> {
        self.groups.iter().find(|g| g.holds(&mut test))
    }
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Script {
    pub name: String,
    /// The script's own GOM reference id (`hydScriptFQN`).
    pub fqn_id: Option<u64>,
    /// Whether this script is flagged as a space-combat script (`hydIsSpace`).
    pub is_space: bool,
    pub events: Vec<Event>,
    /// The toolbox's entries: what its conditions and actions name.
    pub toolbox: Vec<Term>,
}

fn get(fields: &[Field], id: u64) -> Option<&Value> {
    fields.iter().find(|f| f.id == id).map(|f| &f.value)
}

fn str_of(v: Option<&Value>) -> Option<&str> {
    match v {
        Some(Value::Str(s)) => Some(s),
        _ => None,
    }
}

fn bool_of(v: Option<&Value>) -> bool {
    matches!(v, Some(Value::Bool(true)))
}

fn float_of(v: Option<&Value>) -> Option<f32> {
    match v {
        Some(Value::Float(f)) => Some(*f),
        Some(Value::Int(i)) => Some(*i as f32),
        _ => None,
    }
}

fn objects(v: Option<&Value>) -> impl Iterator<Item = &Vec<Field>> {
    let items: &[Value] = match v {
        Some(Value::List(items)) => items,
        _ => &[],
    };
    items.iter().filter_map(|i| match i {
        Value::Object(f) => Some(f),
        _ => None,
    })
}

fn normalize_op(op: &str) -> String {
    let trimmed = op.trim();
    if trimmed.contains('&') {
        trimmed.replace("&lt;", "<").replace("&gt;", ">")
    } else {
        trimmed.to_string()
    }
}

fn read_trigger_block(fields: &[Field]) -> TriggerBlock {
    let custom_instigators = match get(fields, TRIGGER_CUSTOM_INSTIGATORS) {
        Some(Value::List(items)) => items
            .iter()
            .filter_map(|i| match i {
                Value::Str(s) => Some(s.clone()),
                Value::Int(n) => Some(n.to_string()),
                Value::Ref(r) | Value::Ref2(r) => Some(format!("0x{r:016x}")),
                _ => None,
            })
            .collect(),
        _ => vec![],
    };
    let deactivate_for = match get(fields, TRIGGER_DEACTIVATE_FOR) {
        Some(Value::Enum(e)) => DeactivateFor::from_raw(*e),
        _ => DeactivateFor::Uninitialized,
    };
    TriggerBlock {
        instigated_by_player: bool_of(get(fields, TRIGGER_INSTIGATED_BY_PLAYER)),
        instigated_by_companion: bool_of(get(fields, TRIGGER_INSTIGATED_BY_COMPANION)),
        instigated_by_npc: bool_of(get(fields, TRIGGER_INSTIGATED_BY_NPC)),
        instigated_by_custom: bool_of(get(fields, TRIGGER_INSTIGATED_BY_CUSTOM)),
        custom_instigators,
        deactivate_for_instigator_only: bool_of(get(
            fields,
            TRIGGER_DEACTIVATE_FOR_INSTIGATOR_ONLY,
        )),
        reactivate_after_timer: bool_of(get(fields, TRIGGER_REACTIVATE_AFTER_TIMER)),
        reactivate_time: float_of(get(fields, TRIGGER_REACTIVATE_TIME)).unwrap_or(0.0),
        deactivate_for,
    }
}

fn read_action_options(fields: &[Field]) -> ActionOptions {
    let mut opts = ActionOptions::default();
    if let Some(Value::Map(entries)) = get(fields, OPTION_INT_VALUES) {
        for (k, v) in entries {
            if let (Value::Int(k), Value::Int(v)) = (k, v) {
                opts.int_values.push((*k, *v));
            }
        }
    }
    if let Some(Value::Map(entries)) = get(fields, OPTION_STR_VALUES) {
        for (k, v) in entries {
            if let (Value::Int(k), Value::Str(v)) = (k, v) {
                opts.string_values.push((*k, v.clone()));
            }
        }
    }
    if let Some(Value::Map(entries)) = get(fields, OPTION_ID_VALUES) {
        for (k, v) in entries {
            if let (Value::Int(k), Value::Ref(v) | Value::Ref2(v)) = (k, v) {
                opts.id_values.push((*k, *v));
            }
        }
    }
    if let Some(Value::Map(entries)) = get(fields, OPTION_FLOAT_VALUES) {
        for (k, v) in entries {
            if let (Value::Int(k), Value::Float(v)) = (k, v) {
                opts.float_values.push((*k, *v));
            }
        }
    }
    if let Some(Value::Map(entries)) = get(fields, OPTION_BOOL_VALUES) {
        for (k, v) in entries {
            if let (Value::Int(k), Value::Bool(v)) = (k, v) {
                opts.bool_values.push((*k, *v));
            }
        }
    }
    if let Some(Value::Map(entries)) = get(fields, OPTION_STR_STR_MAPS) {
        for (k, v) in entries {
            if let (Value::Int(k), Value::Map(inner)) = (k, v) {
                let pairs: Vec<(String, String)> = inner
                    .iter()
                    .filter_map(|(ik, iv)| match (ik, iv) {
                        (Value::Str(a), Value::Str(b)) => Some((a.clone(), b.clone())),
                        _ => None,
                    })
                    .collect();
                if !pairs.is_empty() {
                    opts.string_to_string_maps.push((*k, pairs));
                }
            }
        }
    }
    opts
}

/// A script from its record's fields.
pub fn read(name: &str, fields: &[Field]) -> Script {
    let fqn_id = match get(fields, SCRIPT_FQN) {
        Some(Value::Ref(id) | Value::Ref2(id)) => Some(*id),
        _ => None,
    };
    let is_space = bool_of(get(fields, IS_SPACE));

    let mut toolbox: Vec<(i64, Term)> = vec![];
    if let Some(Value::Map(entries)) = get(fields, TOOLBOX) {
        for (k, v) in entries {
            if let (Value::Int(k), Value::Object(f)) = (k, v) {
                let Some(n) = str_of(get(f, TOOLBOX_NAME)) else {
                    continue;
                };
                let id = match get(f, TOOLBOX_REF) {
                    Some(Value::Ref(id) | Value::Ref2(id)) => Some(*id),
                    _ => None,
                };
                let actor_type = match get(f, TOOLBOX_OBJECT_TYPE) {
                    Some(Value::Enum(e)) => ActorType::from_raw(*e),
                    _ => ActorType::Unknown,
                };
                let tag = str_of(get(f, TOOLBOX_TAG))
                    .filter(|s| !s.is_empty())
                    .map(str::to_string);
                let search_scope = match get(f, TOOLBOX_SEARCH_SCOPE) {
                    Some(Value::Enum(e)) => Some(SearchScope::from_raw(*e)),
                    _ => None,
                };
                let compiled_ids = match get(f, TOOLBOX_COMPILED_IDS) {
                    Some(Value::List(items)) => items
                        .iter()
                        .filter_map(|i| match i {
                            Value::Ref(id) | Value::Ref2(id) => Some(*id),
                            Value::Int(n) => Some(*n as u64),
                            _ => None,
                        })
                        .collect(),
                    _ => vec![],
                };
                toolbox.push((
                    *k,
                    Term {
                        name: n.to_string(),
                        id,
                        actor_type,
                        tag,
                        search_scope,
                        compiled_ids,
                    },
                ));
            }
        }
    }
    let term = |k: i64| {
        toolbox
            .iter()
            .find(|(t, _)| *t == k)
            .map(|(_, term)| term.clone())
    };
    let resolve = |arg: &str| {
        arg.trim()
            .parse::<i64>()
            .ok()
            .and_then(term)
            .map_or_else(|| arg.to_string(), |t| t.name)
    };
    let subject = |f: &[Field]| match get(f, SUBJECT) {
        Some(Value::Int(k)) if *k != NO_SUBJECT => term(*k),
        _ => None,
    };
    let subject_key = |f: &[Field]| match get(f, SUBJECT) {
        Some(Value::Int(k)) => Some(*k),
        _ => None,
    };
    let mut events = vec![];
    if let Some(Value::Map(entries)) = get(fields, EVENTS) {
        for (k, v) in entries {
            let (Value::Str(event_key), Value::Object(f)) = (k, v) else {
                continue;
            };
            let event_name = str_of(get(f, EVENT_HOOK))
                .filter(|s| !s.is_empty())
                .map_or_else(|| event_key.clone(), str::to_string);
            let trigger = match get(f, TRIGGER_BLOCK) {
                Some(Value::Object(tbf)) => Some(read_trigger_block(tbf)),
                _ => None,
            };
            let fire_all_passing_blocks = bool_of(get(f, FIRE_ALL_PASSING_BLOCKS));
            let mut groups = vec![];
            for group in objects(get(f, GROUPS)) {
                let mut g = Group::default();
                for block in objects(get(group, ACTION_BLOCKS)) {
                    let action_time = float_of(get(block, ACTION_TIME)).unwrap_or(0.0);
                    let mut block_actions = vec![];
                    for action in objects(get(block, ACTIONS)) {
                        let Some(name) = str_of(get(action, ACTION_NAME)) else {
                            continue;
                        };
                        let arg = str_of(get(action, ACTION_ARG)).unwrap_or("");
                        let act = Action {
                            name: name.to_string(),
                            arg: resolve(arg),
                            subject: subject(action),
                            subject_key: subject_key(action),
                            ignored: bool_of(get(action, IGNORE)),
                            wait: bool_of(get(action, ACTION_WAIT)),
                            queue_object: match get(action, QUEUE_OBJECT) {
                                Some(Value::Int(q)) => Some(*q),
                                _ => None,
                            },
                            options_str: str_of(get(action, CONDITION_NOT))
                                .filter(|s| !s.is_empty())
                                .map(str::to_string),
                            options: read_action_options(action),
                        };
                        g.actions.push(act.clone());
                        block_actions.push(act);
                    }
                    g.action_blocks.push(ActionBlock {
                        action_time,
                        actions: block_actions,
                    });
                }
                if let Some(Value::Object(c)) = get(group, GROUP_CONDITIONS) {
                    let join = str_of(get(c, CONDITION_JOIN)).unwrap_or("and").trim();
                    g.condition_op = join.to_string();
                    g.any = join.eq_ignore_ascii_case("or");
                    g.weight = match get(c, CONDITION_WEIGHT) {
                        Some(Value::Int(w)) => Some(*w),
                        _ => None,
                    };
                    if let Some(Value::List(prog)) = get(c, COMPILED_CONDITION_LIST) {
                        g.compiled_condition = prog
                            .iter()
                            .filter_map(|tok| match tok {
                                Value::Ref(id) | Value::Ref2(id) => Some(*id),
                                Value::Int(n) => Some(*n as u64),
                                _ => None,
                            })
                            .collect();
                    }
                    for test in objects(get(c, CONDITION_LIST)) {
                        let Some(op) = str_of(get(test, ACTION_NAME)) else {
                            continue;
                        };
                        g.conditions.push(Condition {
                            subject: subject(test),
                            subject_key: subject_key(test),
                            op: normalize_op(op),
                            value: resolve(str_of(get(test, ACTION_ARG)).unwrap_or("")),
                            negated: str_of(get(test, CONDITION_NOT))
                                .is_some_and(|n| n.trim().eq_ignore_ascii_case("not")),
                            ignored: bool_of(get(test, IGNORE)),
                        });
                    }
                }
                groups.push(g);
            }
            events.push(Event {
                name: event_name,
                actions: groups.iter().flat_map(|g| g.actions.clone()).collect(),
                groups,
                trigger,
                fire_all_passing_blocks,
            });
        }
    }
    Script {
        name: name.to_string(),
        fqn_id,
        is_space,
        events,
        toolbox: toolbox.into_iter().map(|(_, t)| t).collect(),
    }
}

/// The placed objects that a script's toolbox names, by the toolbox's keys. An
/// action can name one by the words its author gave it, such as `guard north`.
/// The key is [`fnv1a_64_upper`] of those words. The value is the id that the
/// object has in the area's room.
pub fn placed_by_key(fields: &[Field]) -> std::collections::HashMap<i64, u64> {
    let Some(Value::Map(entries)) = get(fields, TOOLBOX) else {
        return Default::default();
    };
    entries
        .iter()
        .filter_map(|(key, entry)| {
            let (Value::Int(key), Value::Object(entry)) = (key, entry) else {
                return None;
            };
            match get(entry, TOOLBOX_REF) {
                Some(Value::Ref(id) | Value::Ref2(id)) if *id != 0 => Some((*key, *id)),
                _ => None,
            }
        })
        .collect()
}

impl Script {
    /// A toolbox entry by its full name (a condition's value may name
    /// another variable: `qst.companion.….kira_carsen`).
    pub fn term_named(&self, name: &str) -> Option<&Term> {
        self.toolbox
            .iter()
            .find(|t| t.name.eq_ignore_ascii_case(name.trim()))
    }

    /// An event by name ("On Use"), when the script has it.
    pub fn event_named(&self, name: &str) -> Option<&Event> {
        self.events
            .iter()
            .find(|e| e.name.eq_ignore_ascii_case(name))
    }

    fn event(&self, name: &str) -> impl Iterator<Item = &Action> {
        self.events
            .iter()
            .filter(move |e| e.name.eq_ignore_ascii_case(name))
            .flat_map(|e| &e.actions)
    }

    /// The quest variables an event sets ("Set Quest State"), each as its
    /// quest's name and the variable's (`hook_go_tremels_office`).
    pub fn sets(&self, event: &str) -> Vec<(String, String)> {
        self.event(event)
            .filter(|a| !a.ignored && a.name.eq_ignore_ascii_case("Set Quest State"))
            .filter_map(|a| split_variable(&a.arg))
            .collect()
    }

    /// The conversations an event plays.
    pub fn conversations(&self, event: &str) -> Vec<String> {
        self.event(event)
            .filter(|a| !a.ignored && a.name.contains("Conversation") && a.arg.starts_with("cnv."))
            .map(|a| a.arg.clone())
            .collect()
    }
}

/// The truth of a condition, with `value_of` giving a toolbox entry's
/// value (`None` when it can't be told). A value that is no literal
/// (`true`, `False`, a number) is another entry of the script's toolbox.
/// Named tests ("Is Phase Owner") and unreadable sides are unknown. A
/// negated condition's known truth is turned round; an unknown one stays
/// unknown.
pub fn test_condition(
    script: &Script,
    c: &Condition,
    value_of: &dyn Fn(&Term) -> Option<i64>,
) -> Option<bool> {
    test_unnegated(script, c, value_of).map(|holds| holds != c.negated)
}

fn test_unnegated(
    script: &Script,
    c: &Condition,
    value_of: &dyn Fn(&Term) -> Option<i64>,
) -> Option<bool> {
    let left = value_of(c.subject.as_ref()?)?;
    let literal = |v: &str| -> Option<i64> {
        let v = v.trim();
        if v.eq_ignore_ascii_case("true") {
            Some(1)
        } else if v.eq_ignore_ascii_case("false") {
            Some(0)
        } else {
            v.parse::<i64>()
                .ok()
                .or_else(|| v.parse::<f64>().ok().map(|f| f as i64))
        }
    };
    let right = literal(&c.value).or_else(|| value_of(script.term_named(&c.value)?))?;
    Some(match c.op.as_str() {
        "==" => left == right,
        "!=" => left != right,
        "<" | "&lt;" => left < right,
        ">" | "&gt;" => left > right,
        "<=" | "&lt;=" => left <= right,
        ">=" | "&gt;=" => left >= right,
        _ => return None,
    })
}

/// `companion_summoned` of `qst.companion.globalcompaniontracker`. The game
/// keeps the `npc.companion.*` record of the companion beside the player in it.
/// The scripts compare it with the tracker's other variables, such as `vette`,
/// and each of those starts at the record of the companion it is named after.
pub const COMPANION_SUMMONED: u64 = 0x80f1_41ca_6f4c_0067;
/// `current_companion` of the same quest, which scripts use in the same way.
pub const CURRENT_COMPANION: u64 = 0x80f1_41ca_6f4c_0066;

/// The variables the companion roster answers, and their value: the record of
/// the summoned companion, or 0 when no companion is out.
pub fn companion_variables(log: &sim::quests::Log) -> [(u64, i64); 2] {
    let summoned = log.companions().summoned_id().map_or(0, |id| id as i64);
    [COMPANION_SUMMONED, CURRENT_COMPANION].map(|variable| (variable, summoned))
}

/// [`quest_value_from`] for a caller that cannot read the quests' records. A
/// variable that nothing has set is 0 (false).
pub fn quest_value(t: &Term, log: &sim::quests::Log) -> Option<i64> {
    quest_value_from(t, log, &|_| None)
}

/// A quest variable's value for a character's quest log: whether the quest is
/// held (`is_on_quest`) or done (`has_completed_quest`), or what a script or a
/// conversation set it to. A variable that nothing has set has the value
/// `start` gives for its id, which its quest's record holds, or 0 (false).
/// Eligibility and entries that are not quest variables are unknown.
pub fn quest_value_from(
    t: &Term,
    log: &sim::quests::Log,
    start: &dyn Fn(u64) -> Option<i64>,
) -> Option<i64> {
    let id = t.id?;
    let (_, var) = split_variable(&t.name)?;
    let quest = crate::talk::quest_of_variable(id);
    let progress = log.progress(quest);
    Some(match var.to_ascii_lowercase().as_str() {
        "is_on_quest" => i64::from(matches!(progress, Some(sim::quests::Progress::At(_)))),
        "has_completed_quest" => i64::from(log.has_finished(quest)),
        "is_eligible_for_quest" => return None,
        _ => {
            if let Some((_, summoned)) = companion_variables(log)
                .into_iter()
                .find(|(variable, _)| *variable == id)
            {
                return Some(summoned);
            }
            log.variable(quest, id).or_else(|| start(id)).unwrap_or(0)
        }
    })
}

/// A quest variable's full name as its quest's name and its own:
/// `qst.a.b.hook_x` is (`qst.a.b`, `hook_x`).
pub fn split_variable(full: &str) -> Option<(String, String)> {
    let (quest, var) = full.rsplit_once('.')?;
    quest
        .starts_with("qst.")
        .then(|| (quest.to_string(), var.to_string()))
}

/// A trigger volume an area's rooms place, and the script it runs.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Trigger {
    pub script: String,
    /// Its centre, in the frame and unit spawners use (metres).
    pub centre: [f32; 3],
    /// Half its size along each local axis, in metres.
    pub half: [f32; 3],
    /// Y-axis yaw rotation in radians.
    pub yaw_rad: f32,
}

/// A non-Hydra trigger volume (such as a phase gateway transition trigger).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct PhaseTrigger {
    pub name: String,
    /// Its centre, in the frame and unit spawners use (metres).
    pub centre: [f32; 3],
    /// Half its size along each local axis, in metres.
    pub half: [f32; 3],
    /// Y-axis yaw rotation in radians.
    pub yaw_rad: f32,
    /// What the volume is for: [`TRIGGER_PHASE_INSIDE`],
    /// [`TRIGGER_PHASE_GATE`] or another kind. 0 when the room gives none.
    pub kind: i32,
}

/// The instance property that gives a trigger volume's kind.
const TRIGGER_KIND: u32 = 0x80af_3c1a;
/// A volume that covers the inside of a phase.
pub const TRIGGER_PHASE_INSIDE: i32 = 3;
/// A volume that stands in the entrance of a phase.
pub const TRIGGER_PHASE_GATE: i32 = 4;

/// The instance properties giving a trigger volume's size along x, y and
/// z, in the rooms' unit (tens of metres). Each id is the hash of the
/// property's name: `Width`, `Height` and `Depth`. The name is in lower case,
/// and every step of the hash multiplies by 65599 and adds the next letter.
const TRIGGER_SIZE: [u32; 3] = [0xd9dd_f326, 0x16b4_f247, 0x1b20_5d23];

fn to_local_obb(p: [f32; 3], centre: [f32; 3], yaw_rad: f32) -> [f32; 3] {
    let dx = p[0] - centre[0];
    let dy = p[1] - centre[1];
    let dz = p[2] - centre[2];
    if yaw_rad == 0.0 {
        return [dx, dy, dz];
    }
    let (sin_y, cos_y) = yaw_rad.sin_cos();
    [dx * cos_y - dz * sin_y, dy, dx * sin_y + dz * cos_y]
}

fn obb_contains(centre: [f32; 3], half: [f32; 3], yaw_rad: f32, p: [f32; 3]) -> bool {
    let local = to_local_obb(p, centre, yaw_rad);
    (0..3).all(|i| local[i].abs() <= half[i])
}

fn obb_intersects_segment(
    centre: [f32; 3],
    half: [f32; 3],
    yaw_rad: f32,
    a: [f32; 3],
    b: [f32; 3],
) -> bool {
    let la = to_local_obb(a, centre, yaw_rad);
    let lb = to_local_obb(b, centre, yaw_rad);
    let mut t_min = 0.0_f32;
    let mut t_max = 1.0_f32;
    for i in 0..3 {
        let d = lb[i] - la[i];
        if d.abs() < 1e-8 {
            if la[i].abs() > half[i] {
                return false;
            }
        } else {
            let inv = 1.0 / d;
            let mut t0 = (-half[i] - la[i]) * inv;
            let mut t1 = (half[i] - la[i]) * inv;
            if t0 > t1 {
                std::mem::swap(&mut t0, &mut t1);
            }
            t_min = t_min.max(t0);
            t_max = t_max.min(t1);
            if t_min > t_max {
                return false;
            }
        }
    }
    t_min <= t_max
}

impl Trigger {
    /// Whether a point (same frame as [`Trigger::centre`]) lies inside the
    /// yaw-oriented trigger box.
    pub fn contains(&self, p: [f32; 3]) -> bool {
        obb_contains(self.centre, self.half, self.yaw_rad, p)
    }

    /// Whether the closed line segment from `a` to `b` intersects the
    /// yaw-oriented trigger box (so fast movement cannot skip thin volumes).
    pub fn intersects_segment(&self, a: [f32; 3], b: [f32; 3]) -> bool {
        obb_intersects_segment(self.centre, self.half, self.yaw_rad, a, b)
    }
}

impl PhaseTrigger {
    /// A point in the volume's own axes, from its centre: x and z along its
    /// sides, y up, in metres.
    pub fn to_local(&self, p: [f32; 3]) -> [f32; 3] {
        to_local_obb(p, self.centre, self.yaw_rad)
    }

    /// Whether a point lies inside this yaw-oriented phase trigger box.
    pub fn contains(&self, p: [f32; 3]) -> bool {
        obb_contains(self.centre, self.half, self.yaw_rad, p)
    }

    /// Whether the closed line segment from `a` to `b` intersects this
    /// yaw-oriented phase trigger box.
    pub fn intersects_segment(&self, a: [f32; 3], b: [f32; 3]) -> bool {
        obb_intersects_segment(self.centre, self.half, self.yaw_rad, a, b)
    }
}

fn collect_triggers<T>(
    parsed: &swtor_world::areas::ParsedArea,
    build: &mut dyn FnMut(&str, i32, [f32; 3], [f32; 3], f32) -> Option<T>,
) -> Vec<T> {
    use fmt_swtor::area::Prop;
    let assets = parsed.area.asset_map();
    let mut out = vec![];
    for (_, instances) in &parsed.rooms {
        let Some(Ok(instances)) = instances else {
            continue;
        };
        let objects: std::collections::HashMap<u64, &fmt_swtor::area::Instance> =
            instances.iter().map(|i| (i.id, i)).collect();
        for inst in instances {
            let is_trigger = assets
                .get(&inst.asset)
                .is_some_and(|p| p.to_ascii_lowercase().ends_with("trigger.trg"));
            if !is_trigger {
                continue;
            }
            let Some(script) = inst.props.iter().find_map(|(id, v)| match v {
                Prop::Str(s) if *id == TRIGGER_SCRIPT => {
                    let trimmed = s.trim();
                    (!trimmed.is_empty()).then_some(trimmed)
                }
                _ => None,
            }) else {
                continue;
            };
            let Some((at, turn)) = swtor_world::spawners::world_transform(&objects, inst.id) else {
                continue;
            };
            let scale = inst.scale().unwrap_or([1.0; 3]);
            let size = TRIGGER_SIZE.map(|id| {
                inst.props
                    .iter()
                    .find_map(|(p, v)| match v {
                        Prop::Word(b) if *p == id => Some(f32::from_le_bytes(*b)),
                        _ => None,
                    })
                    .unwrap_or(0.1)
            });
            let m = swtor_world::spawners::GR2_TO_METRES;
            let centre = [at.x * m, at.y * m, at.z * m];
            let half = [0, 1, 2].map(|i| (size[i] * scale[i]).abs() * m * 0.5);
            let fwd = turn.rotate(fmt_swtor::math::V3::new(0.0, 0.0, 1.0));
            let yaw_rad = fwd.x.atan2(fwd.z);
            let kind = inst
                .props
                .iter()
                .find_map(|(p, v)| match v {
                    Prop::Group(n) if *p == TRIGGER_KIND => i32::try_from(*n).ok(),
                    Prop::Int(n) if *p == TRIGGER_KIND => Some(*n),
                    _ => None,
                })
                .unwrap_or(0);
            if let Some(item) = build(script, kind, centre, half, yaw_rad) {
                out.push(item);
            }
        }
    }
    out
}

/// Every trigger volume of an area that runs a Hydra script (`hyd.*`),
/// skipping world/dynamic event triggers unless enabled via `OPENHERO_EVENTS`.
pub fn area_triggers(parsed: &swtor_world::areas::ParsedArea) -> Vec<Trigger> {
    let events = swtor_world::spawners::active_events_from_env();
    let event_refs: Vec<&str> = events.iter().map(String::as_str).collect();
    area_triggers_with_events(parsed, &event_refs)
}

/// As [`area_triggers`], filtering event triggers against `active_events`.
pub fn area_triggers_with_events(
    parsed: &swtor_world::areas::ParsedArea,
    active_events: &[&str],
) -> Vec<Trigger> {
    collect_triggers(parsed, &mut |script, _, centre, half, yaw_rad| {
        (script.starts_with("hyd.")
            && swtor_world::spawners::event_content_active(script, active_events))
        .then(|| Trigger {
            script: script.to_string(),
            centre,
            half,
            yaw_rad,
        })
    })
}

/// Every non-Hydra trigger volume of an area (such as phase gateway triggers).
pub fn phase_triggers(parsed: &swtor_world::areas::ParsedArea) -> Vec<PhaseTrigger> {
    collect_triggers(parsed, &mut |script, kind, centre, half, yaw_rad| {
        (!script.starts_with("hyd.")).then(|| PhaseTrigger {
            name: script.to_string(),
            centre,
            half,
            yaw_rad,
            kind,
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn f(id: u64, value: Value) -> Field {
        Field { id, kind: 0, value }
    }

    #[test]
    fn an_enter_event_sets_a_hook_and_plays_a_conversation() {
        let action = |name: &str, arg: &str| {
            Value::Object(vec![
                f(ACTION_NAME, Value::Str(name.into())),
                f(ACTION_ARG, Value::Str(arg.into())),
            ])
        };
        let fields = vec![
            f(
                EVENTS,
                Value::Map(vec![(
                    Value::Str("On Enter".into()),
                    Value::Object(vec![f(
                        GROUPS,
                        Value::List(vec![Value::Object(vec![f(
                            ACTION_BLOCKS,
                            Value::List(vec![Value::Object(vec![f(
                                ACTIONS,
                                Value::List(vec![
                                    action("Set Quest State", "-26"),
                                    action("Play Conversation", "cnv.x.vemrin2"),
                                ]),
                            )])]),
                        )])]),
                    )]),
                )]),
            ),
            f(
                TOOLBOX,
                Value::Map(vec![(
                    Value::Int(-26),
                    Value::Object(vec![f(
                        TOOLBOX_NAME,
                        Value::Str("qst.x.arm_yourself.hook_go_tremels_office".into()),
                    )]),
                )]),
            ),
        ];
        let s = read("hyd.x.trig", &fields);
        assert_eq!(
            s.sets("On Enter"),
            [(
                "qst.x.arm_yourself".to_string(),
                "hook_go_tremels_office".to_string()
            )]
        );
        assert_eq!(s.conversations("on enter"), ["cnv.x.vemrin2"]);
        assert!(s.sets("On Exit").is_empty());
    }

    #[test]
    fn an_object_runs_the_first_group_whose_conditions_hold() {
        let action = |name: &str, arg: &str| {
            Value::Object(vec![
                f(ACTION_NAME, Value::Str(name.into())),
                f(ACTION_ARG, Value::Str(arg.into())),
                f(SUBJECT, Value::Int(NO_SUBJECT)),
            ])
        };
        let test = |key: i64, op: &str, value: &str| {
            Value::Object(vec![
                f(ACTION_NAME, Value::Str(op.into())),
                f(ACTION_ARG, Value::Str(value.into())),
                f(SUBJECT, Value::Int(key)),
            ])
        };
        let group = |actions: Vec<Value>, tests: Vec<Value>| {
            Value::Object(vec![
                f(
                    ACTION_BLOCKS,
                    Value::List(vec![Value::Object(vec![f(ACTIONS, Value::List(actions))])]),
                ),
                f(
                    GROUP_CONDITIONS,
                    Value::Object(vec![
                        f(CONDITION_LIST, Value::List(tests)),
                        f(CONDITION_JOIN, Value::Str("and".into())),
                    ]),
                ),
            ])
        };
        let entry = |name: &str, id: u64| {
            Value::Object(vec![
                f(TOOLBOX_NAME, Value::Str(name.into())),
                f(TOOLBOX_REF, Value::Ref(id)),
            ])
        };
        let fields = vec![
            f(
                EVENTS,
                Value::Map(vec![(
                    Value::Str("On Use".into()),
                    Value::Object(vec![f(
                        GROUPS,
                        Value::List(vec![
                            group(
                                vec![action("Play Conversation", "cnv.x.satele")],
                                vec![test(1, "==", "true")],
                            ),
                            group(
                                vec![action("Play Conversation", "cnv.x.orgus")],
                                vec![test(2, "==", "true"), test(3, "==", "false")],
                            ),
                            group(vec![action("Broadcast String", "181")], vec![]),
                        ]),
                    )]),
                )]),
            ),
            f(
                TOOLBOX,
                Value::Map(vec![
                    (Value::Int(1), entry("qst.a.qm_arrived", 0xa1)),
                    (Value::Int(2), entry("qst.b.is_on_quest", 0xb1)),
                    (Value::Int(3), entry("qst.b.go_get_supplies", 0xb68)),
                ]),
            ),
        ];
        let s = read("hyd.x.inst_council_convos", &fields);
        let on_use = s.event_named("on use").unwrap();
        let cond = &on_use.groups[1].conditions[1];
        assert_eq!(cond.subject.as_ref().unwrap().id, Some(0xb68));
        assert_eq!((cond.op.as_str(), cond.value.as_str()), ("==", "false"));
        // Story B held, its supplies not yet sent for: Orgus's scene.
        let state = |c: &Condition| {
            let name = &c.subject.as_ref()?.name;
            let v = name.ends_with("is_on_quest");
            Some(v == c.value.eq_ignore_ascii_case("true"))
        };
        let picked = on_use.first_group(state).unwrap();
        assert_eq!(picked.conversations(), ["cnv.x.orgus"]);
        // Nothing holds but the unconditioned last group: no conversation.
        let picked = on_use.first_group(|_| Some(false)).unwrap();
        assert!(picked.conversations().is_empty());
        assert_eq!(on_use.actions.len(), 3);
        // Against a quest log: B held (its terms), its variable unset.
        let mut log = sim::quests::Log::default();
        let quest_b = crate::talk::quest_of_variable(0xb1);
        log.take(quest_b);
        let value = |t: &Term| quest_value(t, &log);
        let test = |c: &Condition| test_condition(&s, c, &value);
        let picked = on_use.first_group(test).unwrap();
        assert_eq!(picked.conversations(), ["cnv.x.orgus"]);
        log.set_variable(quest_b, 0xb68, 1);
        let value = |t: &Term| quest_value(t, &log);
        let test = |c: &Condition| test_condition(&s, c, &value);
        assert!(on_use.first_group(test).unwrap().conversations().is_empty());
    }

    #[test]
    fn an_unset_variable_has_its_starting_value() {
        let term = |name: &str, id: u64| Term {
            name: name.into(),
            id: Some(id),
            ..Default::default()
        };
        let count = term("qst.a.count", 0xa1_0070);
        let start = |id: u64| (id == 0xa1_0070).then_some(3);
        let mut log = sim::quests::Log::default();
        assert_eq!(quest_value_from(&count, &log, &start), Some(3));
        assert_eq!(quest_value(&count, &log), Some(0));
        log.set_variable(crate::talk::quest_of_variable(0xa1_0070), 0xa1_0070, 0);
        assert_eq!(quest_value_from(&count, &log, &start), Some(0));
    }

    #[test]
    fn the_roster_says_which_companion_is_summoned() {
        const VETTE: u64 = 0xe000_79bb_f907_221b;
        let tracker = |var: &str, id: u64| Term {
            name: format!("qst.companion.globalcompaniontracker.{var}"),
            id: Some(id),
            ..Default::default()
        };
        // The constant `vette` starts at the record of her companion.
        let constant = tracker("vette", 0x80f1_41ca_6f4c_0070);
        let start = |id: u64| (id == 0x80f1_41ca_6f4c_0070).then_some(VETTE as i64);
        let script = Script {
            toolbox: vec![constant.clone()],
            ..Default::default()
        };
        let mut log = sim::quests::Log::default();
        log.companions_mut().grant(VETTE);
        for (var, id) in [
            ("companion_summoned", COMPANION_SUMMONED),
            ("current_companion", CURRENT_COMPANION),
        ] {
            let c = Condition {
                subject: Some(tracker(var, id)),
                op: "==".into(),
                value: constant.name.clone(),
                ..Default::default()
            };
            let holds = |log: &sim::quests::Log| {
                test_condition(&script, &c, &|t| quest_value_from(t, log, &start))
            };
            log.companions_mut().dismiss();
            assert_eq!(holds(&log), Some(false));
            log.companions_mut().summon(VETTE);
            assert_eq!(holds(&log), Some(true));
        }
    }

    #[test]
    fn a_negated_condition_holds_when_its_test_fails() {
        let test = |key: i64, op: &str, value: &str, not: bool| {
            let mut fields = vec![
                f(ACTION_NAME, Value::Str(op.into())),
                f(ACTION_ARG, Value::Str(value.into())),
                f(SUBJECT, Value::Int(key)),
            ];
            if not {
                fields.push(f(CONDITION_NOT, Value::Str("not".into())));
            }
            Value::Object(fields)
        };
        let fields = vec![
            f(
                EVENTS,
                Value::Map(vec![(
                    Value::Str("On Custom:Floor_1".into()),
                    Value::Object(vec![f(
                        GROUPS,
                        Value::List(vec![Value::Object(vec![f(
                            GROUP_CONDITIONS,
                            Value::Object(vec![
                                f(
                                    CONDITION_LIST,
                                    Value::List(vec![
                                        test(NO_SUBJECT, "Has Tag", "tag.x.is_polymorphed", true),
                                        test(1, "==", "true", true),
                                        test(1, "==", "false", false),
                                    ]),
                                ),
                                f(CONDITION_JOIN, Value::Str("and".into())),
                            ]),
                        )])]),
                    )]),
                )]),
            ),
            f(
                TOOLBOX,
                Value::Map(vec![(
                    Value::Int(1),
                    Value::Object(vec![
                        f(TOOLBOX_NAME, Value::Str("qst.a.is_on_quest".into())),
                        f(TOOLBOX_REF, Value::Ref(0xa1)),
                    ]),
                )]),
            ),
        ];
        let s = read("hyd.x.inst_wonka", &fields);
        let floor = s.event_named("On Custom:Floor_1").unwrap();
        let conds = &floor.groups[0].conditions;
        assert_eq!(
            conds.iter().map(|c| c.negated).collect::<Vec<_>>(),
            [true, true, false]
        );
        let log = sim::quests::Log::default();
        let value = |t: &Term| quest_value(t, &log);
        assert_eq!(test_condition(&s, &conds[0], &value), None);
        assert_eq!(test_condition(&s, &conds[1], &value), Some(true));
        assert_eq!(test_condition(&s, &conds[2], &value), Some(true));
        let mut log = sim::quests::Log::default();
        log.take(crate::talk::quest_of_variable(0xa1));
        let value = |t: &Term| quest_value(t, &log);
        assert_eq!(test_condition(&s, &conds[1], &value), Some(false));
        assert_eq!(test_condition(&s, &conds[2], &value), Some(false));
    }

    #[test]
    fn a_group_assigns_quest_variables() {
        let set = |name: &str, arg: &str, id: u64| Action {
            name: name.into(),
            arg: arg.into(),
            subject: Some(Term {
                name: format!("qst.x.v{id}"),
                id: Some(id),
                ..Default::default()
            }),
            ..Default::default()
        };
        let g = Group {
            actions: vec![
                set("=", "2", 0xa),
                set("+=", "3", 0xb),
                set("=", "True", 0xc),
                set("Play Conversation", "cnv.x", 0xd),
            ],
            ..Default::default()
        };
        assert_eq!(
            g.assignments(|_| 4),
            [(0xa, 2), (0xb, 7), (0xc, 1)],
            "the conversation is no assignment"
        );
    }

    #[test]
    fn decodes_all_extended_hydra_fields() {
        let fields = vec![
            f(SCRIPT_FQN, Value::Ref(0xe000_1234_5678_9abc)),
            f(IS_SPACE, Value::Bool(true)),
            f(
                TOOLBOX,
                Value::Map(vec![(
                    Value::Int(42),
                    Value::Object(vec![
                        f(TOOLBOX_NAME, Value::Str("dyn.x.door".into())),
                        f(TOOLBOX_REF, Value::Ref(0x1111_2222)),
                        f(TOOLBOX_OBJECT_TYPE, Value::Enum(29)),
                        f(TOOLBOX_TAG, Value::Str("tag_door".into())),
                        f(TOOLBOX_SEARCH_SCOPE, Value::Enum(2)),
                        f(
                            TOOLBOX_COMPILED_IDS,
                            Value::List(vec![Value::Ref(0xaaaa), Value::Ref(0xbbbb)]),
                        ),
                    ]),
                )]),
            ),
            f(
                EVENTS,
                Value::Map(vec![(
                    Value::Str("On Enter".into()),
                    Value::Object(vec![
                        f(EVENT_HOOK, Value::Str("On Enter".into())),
                        f(FIRE_ALL_PASSING_BLOCKS, Value::Bool(true)),
                        f(
                            TRIGGER_BLOCK,
                            Value::Object(vec![
                                f(TRIGGER_INSTIGATED_BY_PLAYER, Value::Bool(true)),
                                f(TRIGGER_INSTIGATED_BY_COMPANION, Value::Bool(true)),
                                f(TRIGGER_INSTIGATED_BY_NPC, Value::Bool(false)),
                                f(TRIGGER_INSTIGATED_BY_CUSTOM, Value::Bool(true)),
                                f(
                                    TRIGGER_CUSTOM_INSTIGATORS,
                                    Value::List(vec![Value::Str("npc.x.droid".into())]),
                                ),
                                f(TRIGGER_DEACTIVATE_FOR_INSTIGATOR_ONLY, Value::Bool(true)),
                                f(TRIGGER_REACTIVATE_AFTER_TIMER, Value::Bool(true)),
                                f(TRIGGER_REACTIVATE_TIME, Value::Float(15.0)),
                                f(TRIGGER_DEACTIVATE_FOR, Value::Enum(2)),
                            ]),
                        ),
                        f(
                            GROUPS,
                            Value::List(vec![Value::Object(vec![
                                f(
                                    GROUP_CONDITIONS,
                                    Value::Object(vec![
                                        f(CONDITION_WEIGHT, Value::Int(50)),
                                        f(CONDITION_JOIN, Value::Str("or".into())),
                                        f(
                                            COMPILED_CONDITION_LIST,
                                            Value::List(vec![Value::Ref(1), Value::Ref(2)]),
                                        ),
                                        f(
                                            CONDITION_LIST,
                                            Value::List(vec![
                                                Value::Object(vec![
                                                    f(ACTION_NAME, Value::Str("&gt;=".into())),
                                                    f(ACTION_ARG, Value::Str("3".into())),
                                                    f(SUBJECT, Value::Int(42)),
                                                    f(IGNORE, Value::Bool(true)),
                                                ]),
                                                Value::Object(vec![
                                                    f(
                                                        ACTION_NAME,
                                                        Value::Str("Is In State".into()),
                                                    ),
                                                    f(ACTION_ARG, Value::Str("On".into())),
                                                    f(SUBJECT, Value::Int(ACTOR_INSTIGATOR)),
                                                ]),
                                            ]),
                                        ),
                                    ]),
                                ),
                                f(
                                    ACTION_BLOCKS,
                                    Value::List(vec![
                                        Value::Object(vec![
                                            f(ACTION_TIME, Value::Float(0.0)),
                                            f(
                                                ACTIONS,
                                                Value::List(vec![Value::Object(vec![
                                                    f(ACTION_NAME, Value::Str("Give Items".into())),
                                                    f(
                                                        ACTION_ARG,
                                                        Value::Str("alert_unlock".into()),
                                                    ),
                                                    f(SUBJECT, Value::Int(ACTOR_INSTIGATOR)),
                                                    f(ACTION_WAIT, Value::Bool(true)),
                                                    f(QUEUE_OBJECT, Value::Int(ACTOR_PHASE_OWNER)),
                                                    f(CONDITION_NOT, Value::Str("2".into())),
                                                    f(
                                                        OPTION_INT_VALUES,
                                                        Value::Map(vec![(
                                                            Value::Int(1),
                                                            Value::Int(5),
                                                        )]),
                                                    ),
                                                ])]),
                                            ),
                                        ]),
                                        Value::Object(vec![
                                            f(ACTION_TIME, Value::Float(2.5)),
                                            f(
                                                ACTIONS,
                                                Value::List(vec![Value::Object(vec![
                                                    f(ACTION_NAME, Value::Str("Play SFX".into())),
                                                    f(ACTION_ARG, Value::Str("Play_beep".into())),
                                                    f(IGNORE, Value::Bool(true)),
                                                ])]),
                                            ),
                                        ]),
                                    ]),
                                ),
                            ])]),
                        ),
                    ]),
                )]),
            ),
        ];

        let s = read("hyd.x.full", &fields);
        assert_eq!(s.fqn_id, Some(0xe000_1234_5678_9abc));
        assert!(s.is_space);
        assert_eq!(s.toolbox.len(), 1);
        let term = &s.toolbox[0];
        assert_eq!(term.actor_type, ActorType::DynPlaceable);
        assert_eq!(term.tag.as_deref(), Some("tag_door"));
        assert_eq!(term.search_scope, Some(SearchScope::TagNearest));
        assert_eq!(term.compiled_ids, [0xaaaa, 0xbbbb]);

        let ev = s.event_named("On Enter").unwrap();
        assert!(ev.fire_all_passing_blocks);
        let tb = ev.trigger.as_ref().unwrap();
        assert!(tb.instigated_by_player);
        assert!(tb.instigated_by_companion);
        assert!(!tb.instigated_by_npc);
        assert!(tb.instigated_by_custom);
        assert_eq!(tb.custom_instigators, ["npc.x.droid"]);
        assert!(tb.deactivate_for_instigator_only);
        assert!(tb.reactivate_after_timer);
        assert_eq!(tb.reactivate_time, 15.0);
        assert_eq!(tb.deactivate_for, DeactivateFor::Instigator);
        assert!(tb.allows_player());
        assert!(tb.allows_npc(Some("npc.x.droid")));
        assert!(!tb.allows_npc(Some("npc.x.other")));

        // Custom-only trigger (player/companion/npc all false) must reject the player.
        let custom_only = TriggerBlock {
            instigated_by_custom: true,
            custom_instigators: vec!["npc.x.payload_mote".into()],
            ..Default::default()
        };
        assert!(!custom_only.allows_player());
        assert!(!custom_only.allows_companion(None));
        assert!(custom_only.allows_npc(Some("npc.x.payload_mote")));
        assert!(!custom_only.allows_npc(Some("npc.x.other")));

        let g = &ev.groups[0];
        assert_eq!(g.weight, Some(50));
        assert!(g.any);
        assert_eq!(g.condition_op, "or");
        assert_eq!(g.compiled_condition, [1, 2]);
        assert_eq!(g.conditions[0].op, ">=");
        assert!(g.conditions[0].ignored);
        assert_eq!(g.conditions[1].subject_key, Some(ACTOR_INSTIGATOR));
        assert_eq!(builtin_actor_name(ACTOR_INSTIGATOR), Some("INSTIGATOR"));
        assert_eq!(builtin_actor_name(ACTOR_PHASE_OWNER), Some("PHASE OWNER"));
        assert_eq!(
            builtin_actor_name(0xd7af_8649_2b34_8934_u64 as i64),
            Some("PHASE OCCUPANTS")
        );
        assert_eq!(
            builtin_actor_name(0xaf70_6974_e7fa_4485_u64 as i64),
            Some("EFFECT TARGET")
        );
        assert_eq!(
            builtin_actor_name(0x9622_5e7b_cf01_bdbf_u64 as i64),
            Some("INSTIGATOR COMPANION")
        );
        assert_eq!(
            builtin_actor_name(0xade7_482c_70c0_4711_u64 as i64),
            Some("RAID")
        );

        assert_eq!(g.action_blocks.len(), 2);
        assert_eq!(g.action_blocks[0].action_time, 0.0);
        assert_eq!(g.action_blocks[1].action_time, 2.5);
        let a0 = &g.action_blocks[0].actions[0];
        assert!(a0.wait);
        assert_eq!(a0.queue_object, Some(ACTOR_PHASE_OWNER));
        assert_eq!(a0.options_str.as_deref(), Some("2"));
        assert_eq!(a0.options.first_int(), Some(5));
        assert!(g.action_blocks[1].actions[0].ignored);
    }

    #[test]
    fn three_valued_condition_logic_and_ignore() {
        let g_and = Group {
            condition_op: "and".into(),
            conditions: vec![
                Condition {
                    op: "ignored".into(),
                    ignored: true,
                    ..Default::default()
                },
                Condition {
                    op: "unknown".into(),
                    ..Default::default()
                },
                Condition {
                    op: "false".into(),
                    ..Default::default()
                },
            ],
            ..Default::default()
        };
        // False short-circuits AND even with unknown present.
        let res = g_and.eval_three_valued(&mut |c| match c.op.as_str() {
            "false" => Some(false),
            _ => None,
        });
        assert_eq!(res, Some(false));

        let g_or = Group {
            any: true,
            condition_op: "or".into(),
            conditions: vec![
                Condition {
                    op: "unknown".into(),
                    ..Default::default()
                },
                Condition {
                    op: "true".into(),
                    ..Default::default()
                },
            ],
            ..Default::default()
        };
        // True short-circuits OR even with unknown present.
        let res = g_or.eval_three_valued(&mut |c| match c.op.as_str() {
            "true" => Some(true),
            _ => None,
        });
        assert_eq!(res, Some(true));
    }

    #[test]
    fn three_valued_not_group_requires_none_of_its_conditions_to_hold() {
        let cond = |op: &str| Condition {
            op: op.into(),
            ..Default::default()
        };
        let eval = |g: &Group| {
            g.eval_three_valued(&mut |c| match c.op.as_str() {
                "true" => Some(true),
                "false" => Some(false),
                _ => None,
            })
        };

        // One true and one false condition must fail (none of its conditions may hold).
        let g_mixed = Group {
            condition_op: "not".into(),
            conditions: vec![cond("false"), cond("true")],
            ..Default::default()
        };
        assert_eq!(eval(&g_mixed), Some(false));

        // All false conditions pass.
        let g_all_false = Group {
            condition_op: "not".into(),
            conditions: vec![cond("false"), cond("false")],
            ..Default::default()
        };
        assert_eq!(eval(&g_all_false), Some(true));

        // True short-circuits NOT to false even with unknown present.
        let g_true_unknown = Group {
            condition_op: "not".into(),
            conditions: vec![cond("unknown"), cond("true")],
            ..Default::default()
        };
        assert_eq!(eval(&g_true_unknown), Some(false));

        // False + unknown cannot be decided.
        let g_false_unknown = Group {
            condition_op: "not".into(),
            conditions: vec![cond("false"), cond("unknown")],
            ..Default::default()
        };
        assert_eq!(eval(&g_false_unknown), None);

        // Ignored true conditions are skipped.
        let g_ignored_true = Group {
            condition_op: "not".into(),
            conditions: vec![
                Condition {
                    op: "true".into(),
                    ignored: true,
                    ..Default::default()
                },
                cond("false"),
            ],
            ..Default::default()
        };
        assert_eq!(eval(&g_ignored_true), Some(true));
    }

    /// A room names a property by the hash of its name. A width that is read as
    /// a height leaves the red wall of a doorway hanging in the air.
    #[test]
    fn a_volume_is_read_as_width_then_height_then_depth() {
        let hash = |name: &str| {
            name.bytes().fold(0u32, |hash, letter| {
                hash.wrapping_mul(65599).wrapping_add(u32::from(letter))
            })
        };
        assert_eq!(TRIGGER_SIZE, ["width", "height", "depth"].map(hash));
        assert_eq!(fmt_swtor::area::POSITION, hash("position"));
    }

    #[test]
    fn a_trigger_holds_the_points_inside_its_box() {
        let t = Trigger {
            script: "hyd.x".into(),
            centre: [-270.0, 18.0, 87.0],
            half: [4.0, 6.0, 9.0],
            yaw_rad: 0.0,
        };
        assert!(t.contains([-268.0, 15.0, 80.0]));
        assert!(!t.contains([-260.0, 15.0, 80.0]));
    }

    #[test]
    fn oriented_trigger_contains_and_segment_sweep() {
        // Thin trigger rotated 90 degrees around Y:
        // local half = [0.2, 2.0, 10.0], so after +90 deg yaw:
        // local +Z aligns with world +X (half length 10 along X),
        // local +X aligns with world -Z (half thickness 0.2 along Z).
        let t = Trigger {
            script: "hyd.x.thin_wall".into(),
            centre: [10.0, 0.0, 20.0],
            half: [0.2, 2.0, 10.0],
            yaw_rad: std::f32::consts::FRAC_PI_2,
        };
        // Point along world X at +8m from centre is inside the rotated box
        // (would be outside an unrotated AABB of half.x = 0.2).
        assert!(t.contains([18.0, 0.0, 20.0]));
        // Point along world Z at +5m from centre is outside the rotated box
        // (would be inside an unrotated AABB of half.z = 10.0).
        assert!(!t.contains([10.0, 0.0, 25.0]));

        // Fast movement segment crossing straight through the 0.4m thick wall
        // from z=15 to z=25 at x=15 (neither endpoint is inside).
        assert!(!t.contains([15.0, 0.0, 15.0]));
        assert!(!t.contains([15.0, 0.0, 25.0]));
        assert!(t.intersects_segment([15.0, 0.0, 15.0], [15.0, 0.0, 25.0]));

        // Segment parallel to the wall at z=21 misses completely.
        assert!(!t.intersects_segment([0.0, 0.0, 21.0], [20.0, 0.0, 21.0]));

        // Segment beyond the end of the rotated wall (x=25) misses.
        assert!(!t.intersects_segment([25.0, 0.0, 15.0], [25.0, 0.0, 25.0]));
    }
}
