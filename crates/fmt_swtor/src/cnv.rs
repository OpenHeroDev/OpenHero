//! Conversations (`cnv.` game objects): their nodes and how they link.
//!
//! A conversation's fields hold a map of nodes keyed by node number. Each
//! node is an object whose fields give its number, the nodes that follow
//! it, who speaks, the voice bank and sound, and its line as a string
//! reference (`str.cnv...` table plus string id; the text itself lives in
//! the string tables, [`crate::stb`]).
//!
//! Field ids, worked out on the Jedi Knight's ship droid conversation:
//! the follow-on field is the one whose numbers are other nodes' numbers
//! (11 of its 13 there; the other two are link nodes, in a second map,
//! that only jump to another node). Every
//! conversation prototype decodes (17,081 of 17,081).
//!
//! A line's camera is part of the conversation too: which mark of the stage
//! it cuts to ("Set Camera CAMn"), which it pans to and over how many
//! seconds ("Move Camera To Mark CAMm"). Those field ids are not known
//! either, so the instructions are found by shape ([`camera_action`]): an
//! embedded object holding a mark-shaped name (`CAM1`, `AUTO3`, ...) is one,
//! and so is one pairing a mark number or a reference with a duration of
//! [`SECONDS_MIN`]–[`SECONDS_MAX`] seconds. A duration makes it a pan and
//! its absence a cut. [verify] all of it: `tor cnv <name>` prints what a
//! conversation's nodes carry.
//!
//! A conversation that names its stage (`stg.…`) says so in one of its
//! strings; [`Conversation::stage`] takes the first. [verify] that too.

use crate::gom::fields::{Field, Fields, Value};
use crate::stg::looks_like_mark_name;

/// The map of nodes, keyed by node number.
pub const NODES: u64 = 0x4000_0007_6683_c66d;
/// The root object; its follow-on field lists the start nodes in order.
pub const ROOT: u64 = 0x4000_0035_5028_1a20;
/// A node's quest conditions: quest -> a flag, and quest -> step ids
/// (the quest's own step id field is `...4164287098`).
pub const QUEST_FLAG: u64 = 0x4000_0034_c458_52d2;
pub const QUEST_STEPS: u64 = 0x4000_0041_6428_709a;
/// Quests a node gives the player when it plays (`cnvNodeQuestGrants`:
/// quest -> true).
pub const QUEST_GRANTS: u64 = 0x4000_0034_c458_52d0;
/// Quests a node completes when it plays (`cnvNodeQuestEnds`: quest -> true).
pub const QUEST_ENDS: u64 = 0x4000_0034_c458_52d1;
/// The quest a node's action changes (`cnvActionQuest`).
pub const ACTION_QUEST: u64 = 0x4000_0034_b21f_4106;
/// The node's action as a compiled expression (`cnvActionExpressionCompiled`),
/// postfix like the condition stream. Its first entry names a quest
/// variable: the quest id's low 48 bits shifted up 16, with the variable's
/// number in the low 16 bits.
pub const ACTION_EXPRESSION: u64 = 0x4000_0034_bc12_6752;
/// The quest hook a node fires as it plays: a task whose hook id
/// (`qstHookId`) it is takes the count beside it
/// ([`NODE_HOOK_COUNT`]). The quest is the node's [`ACTION_QUEST`]. The
/// Consular's hologram conversations credit "Recover the Northeast
/// Hologram" (or the one the statue used was) this way.
pub const NODE_HOOK: u64 = 0x4000_004d_0336_685a;
pub const NODE_HOOK_COUNT: u64 = 0x4000_004d_0336_685b;
/// The quest whose reward the node hands out (`cnvRewardQuest`).
pub const REWARD_QUEST: u64 = 0x4000_0030_6f48_5733;
/// A flag on start nodes, almost never with quest conditions (9,410 have
/// only it, 12,452 only quest conditions, 137 both). Likely "an ambient
/// one-liner": 77% of the starts it marks are a line with nothing after
/// it, against 15% of quest-conditioned starts and 27% of the rest.
pub const PLAIN_START: u64 = 0x4000_0002_e82b_5106;
/// A list of cinematic timeline tracks on a node (`400000031a4f51c8`).
/// Earlier notes treated this field as an opaque list of extra conditions.
pub const TIMELINES: u64 = 0x4000_0003_1a4f_51c8;
/// Alias kept for callers that checked the older name.
pub const OTHER_CONDITIONS: u64 = TIMELINES;
/// Inside a timeline track: its list of timed keyframes and its condition block.
pub const TRACK_KEYFRAMES: u64 = 0x4000_0001_e52e_42ef;
pub const TRACK_CONDITIONS: u64 = 0x4000_0001_e52e_4395;
pub const TRACK_COND_LIST: u64 = 0x4000_0002_9e1f_7013;
pub const TRACK_COND_LOGIC: u64 = 0x4000_0002_9e1f_7025;
/// Inside a keyframe: its action list and its timestamp in seconds (0.0 when absent).
pub const KEYFRAME_ACTIONS: u64 = 0x4000_0001_e534_715a;
pub const KEYFRAME_TIME: u64 = 0x4000_0001_e9b9_3dcd;
/// Inside a cinematic action: action name, argument, target actor slot,
/// optional semicolon-delimited parameters (`start=2.10;`), and optional flag.
pub const ACTION_NAME: u64 = 0x4000_0001_e534_6fa0;
pub const ACTION_ARG: u64 = 0x4000_0001_e534_6faf;
pub const ACTION_ACTOR: u64 = 0x4000_001c_ed10_e6a4;
pub const ACTION_PARAMS: u64 = 0x4000_0002_9014_4511;
pub const ACTION_FLAG: u64 = 0x4000_0003_b970_d7ce;
/// Special actor slot ids used inside cinematic actions across live
/// conversations (`c2n2`, `kira_carsen`, and others). The ids are FNV-1a
/// 64-bit hashes of the slot's name: `PLAYER 1`, `speaker` and `listener`.
pub const ACTOR_SPEAKER: i64 = -1_933_245_424_770_544_766;
pub const ACTOR_LISTENER: i64 = -2_509_535_007_270_242_735;
pub const ACTOR_PLAYER: i64 = -4_446_954_125_917_094_877;
/// The other party members in a group conversation, `PLAYER 2` to `PLAYER 4`.
/// The viewer draws none of them yet, but naming them keeps them out of the
/// `unknown:` pile.
pub const ACTOR_PLAYER_2: i64 = -4_446_953_026_405_466_666;
pub const ACTOR_PLAYER_3: i64 = -4_446_951_926_893_838_455;
pub const ACTOR_PLAYER_4: i64 = -4_446_950_827_382_210_244;
/// Companion slots `CC 1` through `CC 4` (FNV-1a 64-bit hashes of `"CC 1"`..`"CC 4"`).
pub const ACTOR_CC_1: i64 = -5_163_877_678_957_264_968;
pub const ACTOR_CC_2: i64 = -5_163_874_380_422_380_335;
pub const ACTOR_CC_3: i64 = -5_163_875_479_934_008_546;
pub const ACTOR_CC_4: i64 = -5_163_872_181_399_123_913;
/// Conversation-level stage list, cast map, and stage-group default actor marks.
pub const STAGES: u64 = 0x4000_0002_c61a_e9a5;
pub const CAST: u64 = 0x4000_001c_ed10_e6a0;
pub const CAST_FQN: u64 = 0x4000_0002_080c_e2d2;
pub const STAGE_GROUP: u64 = 0x4000_000b_b7fe_66fe;
/// A stage group member's holocall role (`Non-Holocom`, `Cell (Personal
/// Holocall)`), beside its mark.
pub const STAGE_HOLOCALL: u64 = 0x4000_0005_dfa8_4076;
/// A stage group member's posture (`Normal`, `ConversationHolocom`, ...).
pub const STAGE_POSTURE: u64 = 0x4000_0004_572c_2d11;
pub const STAGE_PLAYER_MARKS: u64 = 0x4000_000b_b7fe_66f7;
pub const STAGE_NPC_MARKS: u64 = 0x4000_000b_b7fe_66f9;
pub const STAGE_MARK_INNER: u64 = 0x4000_000b_b7fe_66fd;
pub const STAGE_MARK_STAGE: u64 = 0x4000_000b_b7fe_66fb;
pub const STAGE_MARK_NAME: u64 = 0x4000_000b_b7fe_66fc;
/// Who the speaker addresses on a player or reaction node.
pub const LISTENER: u64 = 0x4000_000b_ada8_873f;
/// Compiled node condition stream (holds class predicate references among others).
pub const CONDITION_STREAM: u64 = 0x4000_0034_bc12_6753;

/// A node's whole condition, compiled the same way as [`CONDITION_STREAM`]
/// but with every term: besides class, gender and group it tests quest
/// variables, which an earlier choice sets (Ranna Taoven's starts #67 and
/// #68 differ only here: one needs Dark Temptations' variable `0xce`, the
/// other `0xcd`). Read by [`eval_condition`].
pub const FULL_CONDITION_STREAM: u64 = 0x4000_0034_bc12_6754;

/// Class predicate reference ids seen in `CONDITION_STREAM`. All four
/// Republic ids and all four Empire ids are named by pairing a node's own
/// `Is Class` track condition with the one class reference its stream holds
/// (`crates/swtor_world/examples/cnv_audit.rs`): 6,014 nodes agree, and no
/// class names two ids. `jedi_wizard` is the Consular and `spy` the Imperial
/// Agent, as the game names them.
pub const CLASS_REF_JEDI_KNIGHT: u64 = 0x9267_32e5_5b40_0065;
pub const CLASS_REF_JEDI_WIZARD: u64 = 0x9267_32e5_5b40_0066;
pub const CLASS_REF_TROOPER: u64 = 0x9267_32e5_5b40_0067;
pub const CLASS_REF_SMUGGLER: u64 = 0x9267_32e5_5b40_0068;
pub const CLASS_REF_SITH_WARRIOR: u64 = 0x9267_32e5_5b40_0069;
pub const CLASS_REF_SITH_SORCERER: u64 = 0x9267_32e5_5b40_006a;
pub const CLASS_REF_BOUNTY_HUNTER: u64 = 0x9267_32e5_5b40_006b;
pub const CLASS_REF_SPY: u64 = 0x9267_32e5_5b40_006c;

/// Gender predicate reference ids seen in `CONDITION_STREAM`, named the same
/// way as the class ids (`crates/swtor_world/examples/cnv_gender_probe.rs`).
/// The nodes whose tracks carry an `Is Gender female` condition hold the
/// female id 657 times and the male id never. The nodes whose tracks carry
/// an `Is Gender male` condition hold the male id 848 times and the female
/// id 4 times. Across the install, 6,348 node streams hold the female id
/// and 8,148 the male id.
pub const GENDER_REF_FEMALE: u64 = 0x0f74_c2d6_8f49_0065;
pub const GENDER_REF_MALE: u64 = 0x0f74_c2d6_8f49_0066;
/// Condition-stream predicate: the player is in a group.
pub const GROUP_REF: u64 = 0x0f74_c2d6_8f49_006f;
/// Condition-stream predicate: the player is on their own.
pub const SOLO_REF: u64 = 0x0f74_c2d6_8f49_0070;

/// Link nodes: a second map whose entries only jump to another node.
pub const LINKS: u64 = 0x4000_0007_6683_c66e;
/// Where a link node jumps to.
pub const LINK_TO: u64 = 0x4000_0000_24cd_478e;
/// A node's own number.
pub const NODE_ID: u64 = 0x4000_0000_24c9_78e5;
/// The numbers of the nodes that can follow.
pub const NEXT: u64 = 0x4000_0000_24c9_78b9;
/// Who speaks: a game object reference.
pub const SPEAKER: u64 = 0x4000_000b_ada8_873c;
/// The conversation's own speaker, on its root object: the NPC whose
/// lines carry no speaker of their own.
pub const DEFAULT_SPEAKER: u64 = 0x4000_000b_ada8_873b;
/// The node is the player's (a reply, spoken or not).
pub const PLAYER_NODE: u64 = 0x4000_0000_259e_02f8;
/// The node is empty: nothing is said or shown for it, playback goes on to
/// what follows without a prompt (a player node so marked is passed through,
/// not offered on the wheel).
pub const EMPTY_NODE: u64 = 0x4000_0000_27bb_9cbb;
/// `cnvGenericNodeNumber`: a player reply spoken with one of the shared
/// generic lines: the number of a node of [`GENERIC_LINES`] whose children
/// are that line as each class says it ([`generic_line`]).
pub const GENERIC_NODE: u64 = 0x4000_0000_3126_72a7;
/// The conversation holding the player's generic lines ("What's going
/// on?" as each class words it), voiced per class and gender in
/// [`generic_bank_path`].
pub const GENERIC_LINES: &str = "cnv.misc.generic_lines";
/// The voice bank (`.acb` name) and the sound within it.
pub const VOICE_BANK: u64 = 0x4000_0004_7332_dbd7;
pub const SOUND: u64 = 0x4000_0004_7332_dbd6;
/// `cnvAmbientTag`: marks a node an area's script can start an ambient talk
/// at. It is the 64-bit FNV-1a hash of the ambient line's name in capitals.
/// Checked on Tython's companion talks: `forge_rem` and `jedi_temp` give the
/// tags of two of their nodes.
pub const AMBIENT_TAG: u64 = 0x4000_0011_238b_658a;
/// The effect a node's voice is played with (`cnvVoiceEffectId`), such as a
/// radio's or a hologram's. It is the 64-bit FNV-1a hash of the effect's name
/// in capitals. 0 leaves the choice to how the speaker looks.
pub const VOICE_EFFECT: u64 = 0x4000_000a_ce00_f95f;
/// The node's line: a map of one object holding the string id and table.
pub const LINE: u64 = 0x4000_0013_a787_ee87;
pub const LINE_STRING: u64 = 0x4000_0011_5ce8_7488;
pub const LINE_TABLE: u64 = 0x4000_0011_5ce8_7489;
/// Node posture override (`cnvPosture`, for example `"Normal"`, `"po_use_pda"`, `"po_kneel"`).
pub const POSTURE: u64 = 0x4000_0004_572c_2d11;
/// Node holocom mode (`cnvHolocomScale`, for example `"Non-Holocom"`, `"Phone Booth (holopad)"`, `"Force Ghost"`).
pub const HOLOCOM_SCALE: u64 = 0x4000_0005_dfa8_4076;
/// Top-level conversation presentation style (`client.gom` enum
/// `0x4000004553812580`: `2` = Standard, `3` = KOTOR / Classic, `4` = Comlink).
pub const CONVERSATION_TYPE: u64 = 0x4000_0045_5381_2581;
/// Alignment reward on a player choice node (`client.gom` enum
/// `0x4000000e8e2f1a19`: `1` = None, `2` = Light Side, `3` = Dark Side).
pub const FORCE_REWARD: u64 = 0x4000_000e_a744_d62a;
/// How big a side choice's reward is: one of four ids, on nearly every node
/// with a [`FORCE_REWARD`] (3,173 of 3,185) and almost no other node.
pub const FORCE_REWARD_SIZE: u64 = 0x4000_000b_8c27_9053;
/// Transaction cost (`bf1`) and reward (`bf2`) objects on a player choice node.
/// Each holds optional credit amount, item ref->count map, and companion ref->influence map.
pub const TRANSACTION_COST: u64 = 0x4000_0042_946e_6bf1;
pub const TRANSACTION_REWARD: u64 = 0x4000_0042_946e_6bf2;
pub const TRANSACTION_CREDITS: u64 = 0x4000_0042_946e_6bfb;
pub const TRANSACTION_ITEMS: u64 = 0x4000_0042_9a7b_a580;
pub const TRANSACTION_INFLUENCE: u64 = 0x4000_0042_9a7b_a581;
/// Hydra script hooks attached to a conversation node (`cnvNodeHydraHooks`).
pub const NODE_HYDRA_HOOKS: u64 = 0x4000_004e_2bd6_139d;
pub const NODE_HYDRA_HOOK_HYDRA: u64 = 0x4000_004e_2bd6_1399;
pub const NODE_HYDRA_HOOK_HOOK: u64 = 0x4000_004e_2bd6_139a;
pub const NODE_HYDRA_HOOK_IS_QUEST_ACTION: u64 = 0x4000_004e_2bd6_139b;
pub const NODE_HYDRA_HOOK_FIRE_IMMEDIATELY: u64 = 0x4000_004e_2bd6_139c;
/// Slash command executed by a node (`cnvSlashCommandName`, `cnvSlashCommandArgument`).
pub const SLASH_COMMAND_NAME: u64 = 0x4000_002a_0e06_2ca2;
pub const SLASH_COMMAND_ARGUMENT: u64 = 0x4000_002a_0e06_2ca3;

/// The numbers taken as a camera mark's number, when an instruction gives a
/// number instead of a name.
pub const MARK_NUMBER_MIN: i64 = 1;
pub const MARK_NUMBER_MAX: i64 = 128;
/// The floats taken as a pan's seconds.
pub const SECONDS_MIN: f32 = 0.05;
pub const SECONDS_MAX: f32 = 60.0;

/// What a camera instruction does with its mark.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CameraActionKind {
    /// Cut to the mark.
    Set,
    /// Pan to the mark over [`CameraAction::seconds`].
    Move,
}

/// A camera instruction a line carries: the mark it cuts or pans to, and how
/// long a pan takes.
#[derive(Debug, Clone, PartialEq)]
pub struct CameraAction {
    /// The id of the field the instruction was found under, for checking the
    /// shape rule on a real conversation.
    pub field: u64,
    pub kind: CameraActionKind,
    /// The mark, as named; a stored number becomes `CAM<n>` ([verify]
    /// whether the game counts its marks from 1).
    pub mark: Option<String>,
    /// The mark by reference, when that is what the instruction holds.
    pub mark_ref: Option<u64>,
    /// A pan's length in seconds.
    pub seconds: Option<f32>,
    /// The instruction's other floats, in order.
    pub numbers: Vec<f32>,
}

impl CameraAction {
    /// The mark's name, if the instruction gives one (a number was turned
    /// into `CAM<n>` when it was read).
    pub fn mark_name(&self) -> Option<&str> {
        self.mark.as_deref()
    }
}

/// The camera instructions in an object's fields: one for each embedded
/// object that has the shape of one ([`camera_action`]).
pub fn camera_actions(fields: &[Field]) -> Vec<CameraAction> {
    fields.iter().flat_map(actions_under).collect()
}

/// The camera instructions inside one of an object's fields.
fn actions_under(field: &Field) -> Vec<CameraAction> {
    let mut objects = vec![];
    objects_in(&field.value, &mut objects);
    objects
        .into_iter()
        .filter_map(|object| camera_action(object, field.id))
        .collect()
}

/// Every embedded object in a value, nested ones included.
fn objects_in<'a>(value: &'a Value, out: &mut Vec<&'a [Field]>) {
    match value {
        Value::Object(fields) => {
            out.push(fields);
            for field in fields {
                objects_in(&field.value, out);
            }
        }
        Value::List(items) => items.iter().for_each(|item| objects_in(item, out)),
        Value::Map(entries) => entries.iter().for_each(|(_, value)| objects_in(value, out)),
        _ => {}
    }
}

/// A camera instruction, from the shape of the object that holds it, or
/// `None` if it isn't one.
fn camera_action(fields: &[Field], via: u64) -> Option<CameraAction> {
    let mut name: Option<String> = None;
    let mut number: Option<i64> = None;
    let mut reference: Option<u64> = None;
    let mut seconds: Option<f32> = None;
    let mut numbers = vec![];
    for field in fields {
        camera_values(
            &field.value,
            &mut name,
            &mut number,
            &mut reference,
            &mut seconds,
            &mut numbers,
        );
    }
    // A name is evidence on its own. A number or a reference only counts
    // beside a duration, or every object with a small enum would be one.
    let named = name.is_some();
    let mark = name.or_else(|| number.map(|n| format!("CAM{n}")));
    if !named && seconds.is_none() {
        return None;
    }
    if mark.is_none() && reference.is_none() {
        return None;
    }
    Some(CameraAction {
        field: via,
        kind: if seconds.is_some() {
            CameraActionKind::Move
        } else {
            CameraActionKind::Set
        },
        mark,
        mark_ref: reference,
        seconds,
        numbers,
    })
}

fn looks_like_camera_mark_name(s: &str) -> bool {
    let s = s.trim();
    looks_like_mark_name(s) && (s.starts_with("CAM") || s.starts_with("AUTO"))
}

fn camera_values(
    value: &Value,
    name: &mut Option<String>,
    number: &mut Option<i64>,
    reference: &mut Option<u64>,
    seconds: &mut Option<f32>,
    numbers: &mut Vec<f32>,
) {
    match value {
        Value::Str(s) if looks_like_camera_mark_name(s) => {
            if name.is_none() {
                *name = Some(s.trim().to_string());
            }
        }
        Value::Int(x) | Value::Enum(x) if (MARK_NUMBER_MIN..=MARK_NUMBER_MAX).contains(x) => {
            if number.is_none() {
                *number = Some(*x);
            }
        }
        Value::Ref(x) | Value::Ref2(x) => {
            if reference.is_none() {
                *reference = Some(*x);
            }
        }
        Value::Float(x) if (SECONDS_MIN..=SECONDS_MAX).contains(x) => match seconds {
            None => *seconds = Some(*x),
            Some(_) => numbers.push(*x),
        },
        Value::Float(x) => numbers.push(*x),
        Value::List(items) => items
            .iter()
            .for_each(|item| camera_values(item, name, number, reference, seconds, numbers)),
        Value::Map(entries) => entries.iter().for_each(|(key, value)| {
            camera_values(key, name, number, reference, seconds, numbers);
            camera_values(value, name, number, reference, seconds, numbers);
        }),
        _ => {}
    }
}

/// The stage a conversation films, from the first string naming one.
fn stage_name(fields: &[Field]) -> Option<String> {
    fn find(value: &Value) -> Option<&str> {
        match value {
            Value::Str(s) if is_stage_name(s) => Some(s.trim()),
            Value::List(items) => items.iter().find_map(find),
            Value::Map(entries) => entries
                .iter()
                .find_map(|(key, value)| find(key).or_else(|| find(value))),
            Value::Object(inner) => inner.iter().find_map(|field| find(&field.value)),
            _ => None,
        }
    }
    fields
        .iter()
        .find_map(|field| find(&field.value))
        .map(stage_reference)
}

fn is_stage_name(s: &str) -> bool {
    let s = s.trim();
    s.starts_with("stg.") || s.contains(".stg.")
}

/// One cinematic action fired at a keyframe of a node's timeline.
#[derive(Debug, Clone, PartialEq)]
pub struct TimelineAction {
    /// Action type as the game names it (`Set Camera`, `Play Animation`,
    /// `Set Mark`, `Fade to Black`, `Fade from Black`, `Hide Actor`, ...).
    pub kind: String,
    /// Action argument (`stg....:CAM3`, `auto.OVER_THE_SHOULDER`,
    /// `_conversation._standing.hand.dl_2hand_10`, `1.00`, `true`, ...).
    pub arg: String,
    /// Actor slot id (`ACTOR_SPEAKER`, `ACTOR_LISTENER`, `ACTOR_PLAYER`, or a
    /// key in [`Conversation::cast`]).
    pub actor: i64,
    /// Optional semicolon-separated parameters such as `start=2.10;`.
    pub params: String,
    /// The action's `hydIgnore` field: set (always `true` when present, on
    /// about one action in ten) on an action the game leaves out, such as a
    /// camera cut another one at the same moment replaces, or the Smuggler
    /// intro's `Fade to Black` that no fade back follows.
    pub flag: Option<bool>,
}

impl TimelineAction {
    /// Whether the game leaves this action out (its `hydIgnore` is set).
    pub fn ignored(&self) -> bool {
        self.flag == Some(true)
    }

    /// Reads a string parameter such as `movetype=Linear;` from `params`.
    pub fn param_str(&self, key: &str) -> Option<&str> {
        for part in self.params.split(';') {
            let Some((k, v)) = part.split_once('=') else {
                continue;
            };
            if k.trim().eq_ignore_ascii_case(key) {
                let v = v.trim();
                if !v.is_empty() {
                    return Some(v);
                }
            }
        }
        None
    }

    /// Reads a float parameter such as `start` or `end` from `params`
    /// (`start=2.10;`).
    pub fn param_f32(&self, key: &str) -> Option<f32> {
        self.param_str(key).and_then(|v| v.parse().ok())
    }

    /// Reads a flag parameter such as `move=True` from `params`.
    pub fn param_bool(&self, key: &str) -> Option<bool> {
        match self.param_str(key)?.to_ascii_lowercase().as_str() {
            "true" => Some(true),
            "false" => Some(false),
            _ => None,
        }
    }
}

/// One timed keyframe on a node's cinematic timeline.
#[derive(Debug, Clone, PartialEq)]
pub struct Keyframe {
    /// Seconds from the start of the node.
    pub time: f32,
    pub actions: Vec<TimelineAction>,
}

/// A condition guarding one cinematic track (such as `Is Class` or `Is Gender`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrackCondition {
    pub kind: String,
    pub arg: String,
}

/// One cinematic timeline track on a conversation node. A node may carry
/// several tracks guarded by class or gender conditions; the first track
/// whose conditions hold plays for that run.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Timeline {
    pub logic: String,
    pub conditions: Vec<TrackCondition>,
    pub keyframes: Vec<Keyframe>,
}

/// Returns the faction name (`"republic"` or `"empire"`) for a known SWTOR
/// base class identifier, or `None` for an unrecognised class string.
pub fn class_faction(class: &str) -> Option<&'static str> {
    if class.eq_ignore_ascii_case("jedi_knight")
        || class.eq_ignore_ascii_case("jedi_wizard")
        || class.eq_ignore_ascii_case("trooper")
        || class.eq_ignore_ascii_case("smuggler")
    {
        Some("republic")
    } else if class.eq_ignore_ascii_case("sith_warrior")
        || class.eq_ignore_ascii_case("sith_sorcerer")
        || class.eq_ignore_ascii_case("bounty_hunter")
        || class.eq_ignore_ascii_case("spy")
    {
        Some("empire")
    } else {
        None
    }
}

/// Returns whether a known SWTOR base class primarily uses a melee weapon.
pub fn class_is_melee(class: &str) -> Option<bool> {
    if class.eq_ignore_ascii_case("jedi_knight")
        || class.eq_ignore_ascii_case("jedi_wizard")
        || class.eq_ignore_ascii_case("sith_warrior")
        || class.eq_ignore_ascii_case("sith_sorcerer")
    {
        Some(true)
    } else if class.eq_ignore_ascii_case("trooper")
        || class.eq_ignore_ascii_case("smuggler")
        || class.eq_ignore_ascii_case("bounty_hunter")
        || class.eq_ignore_ascii_case("spy")
    {
        Some(false)
    } else {
        None
    }
}

impl Timeline {
    /// Whether this track applies to a player of `class` and gender.
    pub fn matches(&self, class: &str, female: bool) -> bool {
        self.matches_with_weapon(class, female, None)
    }

    /// Whether this track applies to a player of `class`, gender, and
    /// optional explicit weapon type (`Some(true)` for melee, `Some(false)`
    /// for ranged; `None` infers from `class`).
    pub fn matches_with_weapon(&self, class: &str, female: bool, melee: Option<bool>) -> bool {
        if self.conditions.is_empty() {
            return true;
        }
        let check = |c: &TrackCondition| {
            if c.kind.eq_ignore_ascii_case("Is Class") {
                c.arg.eq_ignore_ascii_case(class)
            } else if c.kind.eq_ignore_ascii_case("Is Gender") {
                let want_female = c.arg.eq_ignore_ascii_case("female");
                want_female == female
            } else if c.kind.eq_ignore_ascii_case("Is Faction") {
                class_faction(class).is_none_or(|f| c.arg.eq_ignore_ascii_case(f))
            } else if c.kind.eq_ignore_ascii_case("Is Weapon Type") {
                match melee.or_else(|| class_is_melee(class)) {
                    Some(true) => c.arg.eq_ignore_ascii_case("melee"),
                    Some(false) => c.arg.eq_ignore_ascii_case("ranged"),
                    None => true,
                }
            } else {
                true
            }
        };
        if self.logic.eq_ignore_ascii_case("or") {
            self.conditions.iter().any(check)
        } else {
            self.conditions.iter().all(check)
        }
    }

    /// The track's length in seconds, from its final keyframe's timestamp.
    pub fn duration(&self) -> f32 {
        self.keyframes
            .iter()
            .map(|kf| kf.time)
            .fold(0.0f32, f32::max)
    }
}

/// A stage mark binding stored in a conversation's stage-group maps
/// (`4000000bb7fe66f7` for the player and `4000000bb7fe66f9` for NPCs).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StageMarkRef {
    pub stage: String,
    pub mark: String,
}

/// Default stage marks for the player and NPCs while a conversation is in a
/// given stage group (`Node::stage_group`).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct StageGroup {
    pub id: i64,
    pub player: Option<StageMarkRef>,
    /// `(npc_prototype_id, stage_mark)`.
    pub npcs: Vec<(u64, StageMarkRef)>,
    /// Each member's holocall role (`STAGE_HOLOCALL`) where the group gives
    /// one: `Non-Holocom` for someone there in person, `Cell (Personal
    /// Holocall)` for a caller seen as a hologram.
    pub holocalls: Vec<(u64, String)>,
    /// Each member's posture in the group (`STAGE_POSTURE`): `Normal`,
    /// `ConversationHolocom` for one holding a holocom, `po_sit`, ...
    pub postures: Vec<(u64, String)>,
}

impl StageGroup {
    /// Whether `npc` is seen as a hologram in this group: a holocall role
    /// other than `Non-Holocom` (a caller on a personal holocall, a
    /// holoterminal, ...).
    pub fn is_hologram(&self, npc: u64) -> bool {
        self.holocall_role(npc).is_some_and(is_hologram_role)
    }

    /// `npc`'s holocall role in this group, when the group gives one.
    pub fn holocall_role(&self, npc: u64) -> Option<&str> {
        self.holocalls
            .iter()
            .find(|(id, _)| *id == npc)
            .map(|(_, role)| role.as_str())
    }

    /// `npc`'s posture in this group, when the group gives one.
    pub fn posture(&self, npc: u64) -> Option<&str> {
        self.postures
            .iter()
            .find(|(id, _)| *id == npc)
            .map(|(_, posture)| posture.as_str())
    }
}

/// Whether a stage group's holocall role draws its member as a hologram:
/// every role but `Non-Holocom` (a caller on a personal holocall, a
/// holopad, a dashboard projector, a scaled or broadcast projection, a
/// Force ghost).
pub fn is_hologram_role(role: &str) -> bool {
    let role = role.trim().to_ascii_lowercase();
    !role.is_empty() && !role.starts_with("non")
}

/// Whether a holocall role is a Force ghost rather than a projection.
pub fn is_force_ghost_role(role: &str) -> bool {
    role.to_ascii_lowercase().contains("ghost")
}

/// The size a holocall role draws its member at, from the role's own name:
/// `Dashboard (0.3 Scale)` is 0.3, `2x` is 2, `Broadcast (10x Scale)` is
/// 10, and `1 to 1 (Standard Scale)`, a personal holocall, a holopad and a
/// Force ghost are life size.
pub fn hologram_role_scale(role: &str) -> f32 {
    let role = role.to_ascii_lowercase();
    if let Some(at) = role.find(" scale") {
        let head = role[..at].trim_end_matches('x');
        if let Some(n) = head
            .rsplit(['(', ' '])
            .next()
            .and_then(|n| n.trim_end_matches('x').parse::<f32>().ok())
        {
            return n;
        }
    }
    if let Some(n) = role
        .trim()
        .strip_suffix('x')
        .and_then(|n| n.parse::<f32>().ok())
    {
        return n;
    }
    1.0
}

/// Presentation style of a conversation (`CONVERSATION_TYPE` / `client.gom`
/// enum `0x4000004553812580`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ConversationType {
    /// Standard voiced cinematic conversation (`Enum(2)`).
    #[default]
    Standard,
    /// KOTOR / Classic letterboxed conversation (`Enum(3)`).
    Kotor,
    /// Comlink / terminal conversation (`Enum(4)`).
    Comlink,
}

/// Alignment reward granted by a player choice node (`FORCE_REWARD` /
/// `client.gom` enum `0x4000000e8e2f1a19`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ForceReward {
    #[default]
    None,
    LightSide,
    DarkSide,
}

/// Credits, items, or companion influence spent or granted by a choice node.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Transaction {
    pub credits: i64,
    /// `(item_prototype_id, quantity)`.
    pub items: Vec<(u64, i64)>,
    /// `(companion_prototype_id, influence_amount)`.
    pub influence: Vec<(u64, i64)>,
}

impl Transaction {
    pub fn is_empty(&self) -> bool {
        self.credits == 0 && self.items.is_empty() && self.influence.is_empty()
    }
}

/// A Hydra script hook attached to a conversation node.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct HydraHook {
    /// The Hydra script prototype id (`cnvNodeHydraHookHydra`).
    pub hydra: u64,
    /// The custom event suffix (`cnvNodeHydraHookHook`).
    pub hook: String,
    /// Whether the hook represents a quest action (`cnvNodeHydraHookIsQuestAction`).
    pub is_quest_action: bool,
    /// Whether the hook runs when the node is entered rather than when the conversation ends.
    pub fire_immediately: bool,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Node {
    pub id: i64,
    pub next: Vec<i64>,
    pub speaker: Option<u64>,
    /// Whether the node is the player's ([`PLAYER_NODE`]).
    pub player: bool,
    /// Whether the node is an empty one ([`EMPTY_NODE`]).
    pub empty: bool,
    /// The node's generic number ([`GENERIC_NODE`]), when it has one.
    pub generic: Option<i64>,
    /// Who the line is directed to (on player lines and reactions).
    pub listener: Option<u64>,
    pub voice_bank: Option<String>,
    pub sound: Option<i64>,
    /// The node's ambient tag ([`AMBIENT_TAG`]), when it has one.
    pub ambient_tag: Option<i64>,
    /// The effect the node's voice is played with ([`VOICE_EFFECT`]), when
    /// the node names one itself.
    pub voice_effect: Option<i64>,
    /// The string table (`str.cnv...`) and the string's id in it.
    pub line: Option<(String, u64)>,
    /// Light Side or Dark Side alignment reward for picking this choice.
    pub force_reward: ForceReward,
    /// The size of the side reward ([`FORCE_REWARD_SIZE`]), an id.
    pub force_reward_size: Option<u64>,
    /// Credits, items, or influence spent by picking this choice.
    pub transaction_cost: Option<Transaction>,
    /// Credits, items, or influence granted by picking this choice.
    pub transaction_reward: Option<Transaction>,
    /// The camera instructions this node's line carries (legacy shape scan).
    pub camera: Vec<CameraAction>,
    /// Cinematic timeline tracks decoded from `TIMELINES`.
    pub timelines: Vec<Timeline>,
    /// The stage-group id naming default actor marks for this node.
    pub stage_group: Option<i64>,
    /// Class names that this node's condition stream restricts it to. Empty
    /// when no known class predicate is present.
    pub classes: Vec<String>,
    /// The gender this node's condition stream restricts it to: `Some(true)`
    /// for female players, `Some(false)` for male players, and `None` when
    /// the stream names no gender or names both.
    pub female_only: Option<bool>,
    /// Whether the condition stream limits this node to a player in a group
    /// (`Some(true)`) or on their own (`Some(false)`); `None` when it names
    /// neither, or both.
    pub group_only: Option<bool>,
    /// The whole compiled condition ([`FULL_CONDITION_STREAM`]), token by
    /// token, for [`eval_condition`].
    pub condition: Vec<u64>,
    /// Quest conditions: (quest, its flag, the step ids it must be at).
    pub quests: Vec<QuestCondition>,
    /// Quests this node gives the player when it plays.
    pub grants: Vec<u64>,
    /// Quests this node completes when it plays.
    pub ends: Vec<u64>,
    /// The quest this node's action changes, and the action's compiled
    /// expression ([`ACTION_EXPRESSION`]).
    pub action: Option<(u64, Vec<u64>)>,
    /// The quest hook it fires ([`NODE_HOOK`]): (quest, hook id, count).
    pub hook: Option<(u64, i64, i64)>,
    /// The quest whose reward this node hands out.
    pub reward_quest: Option<u64>,
    pub plain_start: bool,
    /// How many non-timeline entries the extra-conditions list holds.
    pub other_conditions: usize,
    /// For a node from another node-shaped map than the main one (later
    /// expansions' special nodes), that map's field id; their own fields
    /// are not decoded.
    pub special: Option<u64>,
    /// Speaker posture override (`cnvPosture`), when specified by the node.
    pub posture: Option<String>,
    /// Holocom display mode (`cnvHolocomScale`), when specified by the node.
    pub holocom_scale: Option<String>,
    /// Hydra script hooks attached to this node (`cnvNodeHydraHooks`).
    pub hydra_hooks: Vec<HydraHook>,
    /// Optional slash command name and argument on this node.
    pub slash_command: Option<(String, String)>,
}

impl Node {
    /// The shared bank and the sound in it that voice this line, for a
    /// speaker of an alien language.
    pub fn shared_voice(&self) -> Option<(&str, i64)> {
        let bank = self.voice_bank.as_deref().filter(|b| !b.is_empty())?;
        Some((bank, self.sound.filter(|s| *s != 0)?))
    }

    /// The cinematic timeline track that applies to `class` and `female`,
    /// preferring a conditional match and falling back to an unconditional
    /// track or the first track present.
    pub fn timeline_for(&self, class: &str, female: bool) -> Option<&Timeline> {
        self.timelines
            .iter()
            .find(|t| !t.conditions.is_empty() && t.matches(class, female))
            .or_else(|| self.timelines.iter().find(|t| t.conditions.is_empty()))
            .or_else(|| self.timelines.first())
    }

    /// The node's cinematic duration in seconds, when its active timeline
    /// carries one.
    pub fn duration(&self, class: &str, female: bool) -> Option<f32> {
        let secs = self.timeline_for(class, female)?.duration();
        (secs > 0.0).then_some(secs)
    }

    /// Whether a player of `class` satisfies this node's decoded class
    /// predicates. Nodes with no decoded class predicates allow every class.
    pub fn allows_class(&self, class: &str) -> bool {
        self.classes.is_empty() || self.classes.iter().any(|c| c.eq_ignore_ascii_case(class))
    }

    /// Whether a player of `class`, female or not, satisfies this node's
    /// decoded class and gender predicates.
    ///
    /// The condition stream is a compiled expression in postfix order, and
    /// the install holds only 32 shapes of it across its 622,641 streamed
    /// nodes (`crates/swtor_world/examples/cnv_gender_probe.rs`). A stream
    /// is a chain of slots joined by 8 ("and"). A filled slot is a predicate
    /// id followed by 1 and 11 ("is true"), and an empty slot is a lone 1.
    /// The slots come in a fixed order: an unknown predicate, the gender,
    /// then the class. A class slot joins several classes with 9 ("or"). No
    /// shape negates anything, so a node needs all its slots, any one of its
    /// classes and its one gender, which is how this reads it. The unknown
    /// predicate is the group check ([`GROUP_REF`] in a group, [`SOLO_REF`]
    /// alone; a few other ids there are not read). The player always plays
    /// alone here, so a group-only node is never allowed.
    pub fn allows(&self, class: &str, female: bool) -> bool {
        self.allows_class(class)
            && self.female_only.is_none_or(|f| f == female)
            && self.group_only != Some(true)
    }

    /// Whether picking this choice involves spending or receiving credits,
    /// items, or companion influence.
    pub fn has_transaction(&self) -> bool {
        self.transaction_cost.is_some() || self.transaction_reward.is_some()
    }
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct QuestCondition {
    pub quest: u64,
    pub flag: Option<bool>,
    pub steps: Vec<i64>,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Conversation {
    /// Presentation style (`Standard`, `Kotor`, `Comlink`).
    pub cnv_type: ConversationType,
    /// In node number order.
    pub nodes: Vec<Node>,
    /// Link nodes: (number, the node it jumps to), in number order.
    pub links: Vec<(i64, i64)>,
    /// The start nodes in the root's order (empty if it has no root).
    pub root: Vec<i64>,
    /// The primary stage the conversation films, where it names one (`stg.…`).
    pub stage: Option<String>,
    /// Every stage name listed in `STAGES` (`40000002c61ae9a5`).
    pub stages: Vec<String>,
    /// Cast slot ids (`4000001ced10e6a0`) mapped to their `npc.*` or `stg.*` FQN.
    pub cast: Vec<(i64, String)>,
    /// Default actor stage marks keyed by stage-group id.
    pub stage_groups: Vec<StageGroup>,
    /// Camera instructions outside the nodes.
    pub camera: Vec<CameraAction>,
    /// The conversation's own speaker ([`DEFAULT_SPEAKER`]).
    pub default_speaker: Option<u64>,
}

impl Conversation {
    pub fn cast_fqn(&self, actor_id: i64) -> Option<&str> {
        self.cast
            .iter()
            .find(|(id, _)| *id == actor_id)
            .map(|(_, fqn)| fqn.as_str())
    }

    pub fn stage_group(&self, id: i64) -> Option<&StageGroup> {
        self.stage_groups.iter().find(|g| g.id == id)
    }
    pub fn node(&self, id: i64) -> Option<&Node> {
        self.nodes.iter().find(|n| n.id == id)
    }

    /// The node a number leads to, following link nodes (at most a few
    /// hops, so a loop of links can't hang).
    pub fn resolve(&self, mut id: i64) -> Option<&Node> {
        for _ in 0..8 {
            if let Some(n) = self.node(id) {
                return Some(n);
            }
            id = self.links.iter().find(|(from, _)| *from == id)?.1;
        }
        None
    }

    /// Every camera instruction with the node it belongs to (`None` for one
    /// outside the nodes), in node order.
    pub fn camera_actions(&self) -> Vec<(Option<i64>, &CameraAction)> {
        let mut out: Vec<(Option<i64>, &CameraAction)> = vec![];
        for node in &self.nodes {
            out.extend(node.camera.iter().map(|action| (Some(node.id), action)));
        }
        out.extend(self.camera.iter().map(|action| (None, action)));
        out
    }

    /// Nodes no other node leads to. The game's own list is [`Self::root`]
    /// (in order); this is a check against it.
    pub fn starts(&self) -> Vec<i64> {
        self.nodes
            .iter()
            .map(|n| n.id)
            .filter(|id| !self.nodes.iter().any(|n| n.next.contains(id)))
            .collect()
    }

    /// Where the conversation starts, given the state values each quest's
    /// current step carries ([`crate::qst::Quest::states_at`]; `None`: the
    /// player doesn't have the quest).
    ///
    /// The first start in the root's order whose quest conditions all hold
    /// wins. A condition with step ids holds when the quest is at one of
    /// them, and a quest not held counts as being in
    /// [`crate::qst::UNSTARTED_STATE`]; one with only a flag holds when
    /// having the quest matches the flag [verify]. Failing those, the first start with no conditions at
    /// all [verify: the game may choose among these by chance]. Starts
    /// with conditions not decoded yet (`other_conditions`) are passed
    /// over, as their conditions can't be checked.
    pub fn start(&self, quest_states: &dyn Fn(u64) -> Option<Vec<i64>>) -> Option<&Node> {
        self.start_with(quest_states, &|_| None)
    }

    /// Whether some node of this conversation sets quest variable
    /// `variable` (its action's expression names it first).
    pub fn sets_variable(&self, variable: u64) -> bool {
        self.nodes.iter().any(|n| {
            n.action
                .as_ref()
                .is_some_and(|(_, e)| e.first() == Some(&variable))
        })
    }

    /// [`Self::start`], also weighing each start's whole condition
    /// ([`eval_condition`]). `value` gives a term's value for this player:
    /// class, gender and group ([`player_term`]) and the quest variables
    /// the character has saved; a variable this conversation sets but the
    /// character hasn't is 0 (it would be saved had the choice been made),
    /// any other is unknown. A start whose condition is false is passed
    /// over. Among the starts whose quests hold, one made true by a saved
    /// variable wins over earlier ones that rest on unknowns: of Ranna's
    /// pair, the one whose choice the character made.
    pub fn start_with(
        &self,
        quest_states: &dyn Fn(u64) -> Option<Vec<i64>>,
        value: &dyn Fn(u64) -> Option<i64>,
    ) -> Option<&Node> {
        self.start_among(&self.root, quest_states, value)
    }

    /// [`Self::start_with`], with only the starts in `root` to choose from.
    pub fn start_among(
        &self,
        root: &[i64],
        quest_states: &dyn Fn(u64) -> Option<Vec<i64>>,
        value: &dyn Fn(u64) -> Option<i64>,
    ) -> Option<&Node> {
        let term = |r: u64| value(r).or_else(|| self.sets_variable(r).then_some(0));
        let truth = |n: &Node| eval_condition(&n.condition, &term);
        let by_choice = |n: &Node| decided_by_choice(n, &term);
        let holds = |q: &QuestCondition| match (quest_states(q.quest), q.steps.is_empty()) {
            (Some(states), false) => q.steps.iter().any(|s| states.contains(s)),
            // A quest the player hasn't taken is in its first step's
            // shared state, which the nodes that grant it test for.
            (None, false) => q.steps.contains(&crate::qst::UNSTARTED_STATE),
            (at, true) => q.flag.is_none_or(|f| f == at.is_some()),
        };
        let starts: Vec<&Node> = root
            .iter()
            .filter_map(|id| self.resolve(*id))
            .filter(|n| truth(n) != Truth::False)
            .collect();
        let questing: Vec<&&Node> = starts
            .iter()
            .filter(|n| !n.quests.is_empty() && n.quests.iter().all(holds))
            .collect();
        questing
            .iter()
            .find(|n| by_choice(n))
            .or_else(|| questing.first())
            .copied()
            .or_else(|| {
                // A plain start with nothing to say and nowhere to go (no
                // line, no follow-on) would end the conversation before it
                // begins; one that speaks or routes on is taken first.
                let plain = |n: &&&Node| n.quests.is_empty() && n.other_conditions == 0;
                starts
                    .iter()
                    .filter(plain)
                    .find(|n| n.line.is_some() || !n.next.is_empty())
                    .or_else(|| starts.iter().find(plain))
            })
            .copied()
    }

    /// The same weighing as [`Self::start_with`], for the branches a node
    /// leads to. A branch whose condition is false for this character is
    /// dropped; unless the branches are the player's own replies (`wheel`,
    /// which keep their order), one made true by a saved choice comes before
    /// those resting on unknowns, so the game takes it: after the peaceful
    /// ending, Ranna's "Maybe that's for the best" over the killed-pilgrims
    /// line. If every branch is false, all are kept, so a conversation never
    /// stalls.
    pub fn weigh_branches<'a>(
        &self,
        branches: Vec<&'a Node>,
        value: &dyn Fn(u64) -> Option<i64>,
        wheel: bool,
    ) -> Vec<&'a Node> {
        let term = |r: u64| value(r).or_else(|| self.sets_variable(r).then_some(0));
        let open: Vec<&Node> = branches
            .iter()
            .copied()
            .filter(|n| eval_condition(&n.condition, &term) != Truth::False)
            .collect();
        if open.is_empty() {
            return branches;
        }
        if wheel {
            return open;
        }
        let (chosen, rest): (Vec<&Node>, Vec<&Node>) =
            open.into_iter().partition(|n| decided_by_choice(n, &term));
        chosen.into_iter().chain(rest).collect()
    }

    /// Follow-on numbers that reach no node, even through link nodes.
    pub fn dangling(&self) -> Vec<(i64, i64)> {
        self.nodes
            .iter()
            .flat_map(|n| n.next.iter().map(move |to| (n.id, *to)))
            .filter(|(_, to)| self.resolve(*to).is_none())
            .collect()
    }
}

/// The voice bank of a conversation's own voiced lines:
/// `/resources/<language>/bnk2/<name, dots as underscores>.acb`. Checked on a
/// flashpoint conversation: all 15 of its bank's sounds are named for its
/// nodes with lines. Lines in an alien language come from a shared bank
/// instead ([`Node::shared_voice`], [`shared_bank_path`]).
pub fn voice_bank_path(language: &str, conversation: &str) -> String {
    format!(
        "/resources/{language}/bnk2/{}.acb",
        conversation.replace('.', "_")
    )
}

/// The bank of a language's shared lines, which nodes name in
/// [`Node::voice_bank`]: `cnv.alien_vo.bith.m_med` is
/// `/resources/bnk2/cnv_alien_vo_bith_m_med.acb`. It is the same in every
/// game language. Its sounds are named as a conversation's are
/// ([`voice_entries`]), with [`Node::sound`] for the node. Checked on every
/// conversation: 24,014 of 24,358 such lines have their sound, and the banks
/// of the other 344 are missing or lack it.
pub fn shared_bank_path(bank: &str) -> String {
    format!("/resources/bnk2/{}.acb", bank.replace('.', "_"))
}

/// The bank of the player's generic lines for one class and gender:
/// `/resources/<language>/bnk2/cnv_misc_generic_lines_<class>_<m|f>.acb`
/// (checked: the Smuggler's and the Jedi Knight's, 432 and 434 sounds each).
pub fn generic_bank_path(language: &str, class: &str, female: bool) -> String {
    format!(
        "/resources/{language}/bnk2/{}_{class}_{}.acb",
        GENERIC_LINES.replace('.', "_"),
        if female { "f" } else { "m" }
    )
}

/// A generic line's sound in [`generic_bank_path`]:
/// `cnv_misc_generic_lines_<node>_<class>_<m|f>.wem` (Skavak's node 6,
/// generic 57080 "What's going on?", is the Smuggler's 57084).
pub fn generic_voice_entry(node: i64, class: &str, female: bool) -> String {
    format!(
        "{}_{node}_{class}_{}.wem",
        GENERIC_LINES.replace('.', "_"),
        if female { "f" } else { "m" }
    )
}

/// The line of [`GENERIC_LINES`] a player of `class` and gender says for
/// generic number `generic`: the first child of that node the player may
/// say (each child is one class's wording).
pub fn generic_line<'a>(
    generic: &'a Conversation,
    number: i64,
    class: &str,
    female: bool,
) -> Option<&'a Node> {
    generic
        .node(number)?
        .next
        .iter()
        .filter_map(|id| generic.resolve(*id))
        .find(|n| n.allows(class, female))
}

/// A node's sound in its conversation's bank, best match first. The
/// player character's lines are voiced per class and gender:
/// `<bank name>_<node>_<class>_<m|f>.wem` (class as the game names it:
/// `jedi_knight`, `jedi_wizard`, `trooper`, `smuggler`, ...). Other
/// speakers' lines are `<bank name>_<node>_<m|f>.wem`, the letter for the
/// player's gender (often only `m`). Both are offered, class first.
/// Checked on two conversations: the Republic ship droid's (its 38 lines
/// plain; 12 of the player's 13 lines by class) and a Jedi Knight story
/// one (the player's 3 lines as `jedi_knight_m` and `_f`).
pub fn voice_entries(conversation: &str, node: i64, class: &str, female: bool) -> Vec<String> {
    let base = format!("{}_{node}", conversation.replace('.', "_"));
    let genders = if female { ["f", "m"] } else { ["m", "f"] };
    let mut out: Vec<String> = genders
        .iter()
        .map(|g| format!("{base}_{class}_{g}.wem"))
        .collect();
    out.extend(genders.iter().map(|g| format!("{base}_{g}.wem")));
    out
}

/// A conversation's FaceFX animations: one `.fxe` per conversation,
/// `cnv.a.b` -> `/resources/<language>/fxe/cnv/a/b.fxe`, and the alien-voice
/// lines in a second tree. Both are offered, the localized one first, so the
/// caller reads the first that exists and does not guess which. [verify] on a
/// real conversation's own `.fxe`.
pub fn face_anim_paths(language: &str, conversation: &str) -> Vec<String> {
    let stem = conversation
        .strip_prefix("cnv.")
        .unwrap_or(conversation)
        .replace('.', "/");
    // A shared alien bank's name already starts with `alien_vo`.
    if stem.starts_with("alien_vo/") {
        return vec![format!("/resources/alien/fxe/cnv/{stem}.fxe")];
    }
    vec![
        format!("/resources/{language}/fxe/cnv/{stem}.fxe"),
        format!("/resources/alien/fxe/cnv/alien_vo/{stem}.fxe"),
    ]
}

/// A localized string reference held in an object's fields (`...a787ee87`:
/// a map of one object holding the table and the string's id). The same
/// map gives a conversation node its line and an NPC its on-screen name
/// (table `str.npc`).
pub fn string_ref(fields: &[Field]) -> Option<(String, u64)> {
    match get(fields, LINE) {
        Some(Value::Map(entries)) => entries.iter().find_map(|(_, v)| {
            let Value::Object(f) = v else { return None };
            match (get(f, LINE_TABLE), get(f, LINE_STRING)) {
                (Some(Value::Str(t)), Some(Value::Int(s))) => Some((t.clone(), *s as u64)),
                _ => None,
            }
        }),
        _ => None,
    }
}

fn get(fields: &[Field], id: u64) -> Option<&Value> {
    fields.iter().find(|f| f.id == id).map(|f| &f.value)
}

fn ints(v: Option<&Value>) -> Vec<i64> {
    match v {
        Some(Value::List(items)) => items
            .iter()
            .filter_map(|x| match x {
                Value::Int(i) => Some(*i),
                _ => None,
            })
            .collect(),
        _ => vec![],
    }
}

fn quest_entry(quests: &mut Vec<QuestCondition>, quest: u64) -> usize {
    if let Some(i) = quests.iter().position(|q| q.quest == quest) {
        return i;
    }
    quests.push(QuestCondition {
        quest,
        ..Default::default()
    });
    quests.len() - 1
}

fn parse_action(fields: &[Field]) -> Option<TimelineAction> {
    let Some(Value::Str(kind)) = get(fields, ACTION_NAME) else {
        return None;
    };
    let arg = match get(fields, ACTION_ARG) {
        Some(Value::Str(s)) => s.clone(),
        _ => String::new(),
    };
    let actor = match get(fields, ACTION_ACTOR) {
        Some(Value::Int(i)) => *i,
        _ => 0,
    };
    let params = match get(fields, ACTION_PARAMS) {
        Some(Value::Str(s)) => s.clone(),
        _ => String::new(),
    };
    let flag = match get(fields, ACTION_FLAG) {
        Some(Value::Bool(b)) => Some(*b),
        _ => None,
    };
    Some(TimelineAction {
        kind: kind.clone(),
        arg,
        actor,
        params,
        flag,
    })
}

fn parse_timelines(value: Option<&Value>) -> (Vec<Timeline>, usize) {
    let Some(Value::List(items)) = value else {
        return (vec![], 0);
    };
    let mut timelines = Vec::new();
    let mut non_timeline = 0usize;
    for item in items {
        let Value::Object(track_fields) = item else {
            non_timeline += 1;
            continue;
        };
        let Some(Value::List(kf_list)) = get(track_fields, TRACK_KEYFRAMES) else {
            non_timeline += 1;
            continue;
        };
        let mut keyframes = Vec::with_capacity(kf_list.len());
        for kf in kf_list {
            let Value::Object(kf_fields) = kf else {
                continue;
            };
            let time = match get(kf_fields, KEYFRAME_TIME) {
                Some(Value::Float(t)) => t.max(0.0),
                _ => 0.0,
            };
            let mut actions = Vec::new();
            if let Some(Value::List(act_list)) = get(kf_fields, KEYFRAME_ACTIONS) {
                for act in act_list {
                    if let Value::Object(af) = act
                        && let Some(parsed) = parse_action(af)
                    {
                        actions.push(parsed);
                    }
                }
            }
            keyframes.push(Keyframe { time, actions });
        }
        keyframes.sort_by(|a, b| a.time.total_cmp(&b.time));
        let mut logic = "and".to_string();
        let mut conditions = Vec::new();
        if let Some(Value::Object(cond_fields)) = get(track_fields, TRACK_CONDITIONS) {
            if let Some(Value::Str(s)) = get(cond_fields, TRACK_COND_LOGIC) {
                logic = s.clone();
            }
            if let Some(Value::List(cond_list)) = get(cond_fields, TRACK_COND_LIST) {
                for cond in cond_list {
                    if let Value::Object(cf) = cond
                        && let Some(act) = parse_action(cf)
                    {
                        conditions.push(TrackCondition {
                            kind: act.kind,
                            arg: act.arg,
                        });
                    }
                }
            }
        }
        timelines.push(Timeline {
            logic,
            conditions,
            keyframes,
        });
    }
    (timelines, non_timeline)
}

fn parse_classes(value: Option<&Value>) -> Vec<String> {
    let Some(Value::List(items)) = value else {
        return vec![];
    };
    let mut out = Vec::new();
    for item in items {
        let (Value::Ref(id) | Value::Ref2(id)) = item else {
            continue;
        };
        let name = match *id {
            CLASS_REF_JEDI_KNIGHT => "jedi_knight",
            CLASS_REF_JEDI_WIZARD => "jedi_wizard",
            CLASS_REF_TROOPER => "trooper",
            CLASS_REF_SMUGGLER => "smuggler",
            CLASS_REF_SITH_WARRIOR => "sith_warrior",
            CLASS_REF_SITH_SORCERER => "sith_sorcerer",
            CLASS_REF_BOUNTY_HUNTER => "bounty_hunter",
            CLASS_REF_SPY => "spy",
            _ => continue,
        };
        if !out.iter().any(|c| c == name) {
            out.push(name.to_string());
        }
    }
    out
}

/// What a condition comes to: settled either way, or resting on a term
/// this side can't know (a variable only the server sets).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Truth {
    True,
    False,
    Unknown,
}

/// The value of a class, gender or group term for this player; `None` for
/// any other reference.
pub fn player_term(reference: u64, class: &str, female: bool) -> Option<i64> {
    let class_name = match reference {
        CLASS_REF_JEDI_KNIGHT => Some("jedi_knight"),
        CLASS_REF_JEDI_WIZARD => Some("jedi_wizard"),
        CLASS_REF_TROOPER => Some("trooper"),
        CLASS_REF_SMUGGLER => Some("smuggler"),
        CLASS_REF_SITH_WARRIOR => Some("sith_warrior"),
        CLASS_REF_SITH_SORCERER => Some("sith_sorcerer"),
        CLASS_REF_BOUNTY_HUNTER => Some("bounty_hunter"),
        CLASS_REF_SPY => Some("spy"),
        _ => None,
    };
    if let Some(name) = class_name {
        return Some(i64::from(name.eq_ignore_ascii_case(class)));
    }
    match reference {
        GENDER_REF_FEMALE => Some(i64::from(female)),
        GENDER_REF_MALE => Some(i64::from(!female)),
        // Always played alone.
        GROUP_REF => Some(0),
        SOLO_REF => Some(1),
        _ => None,
    }
}

/// Yields every reference token in a compiled condition stream, skipping
/// opcodes, small literals, and the numeric literal that follows opcode `16`.
pub fn condition_references(tokens: &[u64]) -> impl Iterator<Item = u64> + '_ {
    let mut iter = tokens.iter().copied();
    std::iter::from_fn(move || {
        while let Some(t) = iter.next() {
            if t == 16 {
                let _ = iter.next();
                continue;
            }
            if t > 0xfff {
                return Some(t);
            }
        }
        None
    })
}

/// Whether `n`'s condition holds because of something the character
/// decided: it is true, and it reads a quest variable whose value is known
/// (not a class, gender or group term).
fn decided_by_choice(n: &Node, term: &dyn Fn(u64) -> Option<i64>) -> bool {
    eval_condition(&n.condition, term) == Truth::True
        && condition_references(&n.condition)
            .any(|r| player_term(r, "", false).is_none() && term(r).is_some())
}

/// Evaluates a compiled condition ([`FULL_CONDITION_STREAM`]), postfix.
/// The small tokens are the literals 0 to 2, 16 (the next token is a
/// literal number, whatever it looks like), and the operators: 3 to 7
/// (`!=`, `>`, `>=`, `<`, `<=`), 8 ("and"), 9 ("or"), 10 ("not", which
/// takes one value), 11 ("equals") and 12 ("equals" another variable: 4,947
/// of its 5,077 uses compare a variable with one of the quest's constants,
/// as each Consular hologram talk's four branches compare
/// `most_recently_used_holo` with `const_northeast` to `const_southwest`).
/// A comparison's left side is the value pushed first.
///
/// World scripts, conversations, and quest prerequisites share these codes.
/// Across the live install's 10,586 conversations (628,371 non-empty streams),
/// the small tokens are 0, 1, 3 to 9, 11, and 12; across its 3,163 non-empty
/// quest condition streams, the small tokens are 8, 9, and 10. No other small
/// token appears in either set, and any other small token makes the condition
/// unknown.
///
/// Every other token is a reference: a class, gender or group term, or a
/// quest variable (the quest's id without its top 16 bits, shifted up 16,
/// plus the variable's number), whose value `value` gives (`None`:
/// unknown). A lone reference counts as true when nonzero. An empty stream
/// holds.
pub fn eval_condition(tokens: &[u64], value: &dyn Fn(u64) -> Option<i64>) -> Truth {
    if tokens.is_empty() {
        return Truth::True;
    }
    let truth = |v: Option<i64>| v.map(|n| n != 0);
    let mut stack: Vec<Option<i64>> = Vec::new();
    let mut tokens = tokens.iter();
    while let Some(&t) = tokens.next() {
        match t {
            0..=2 => stack.push(Some(t as i64)),
            16 => {
                let Some(&n) = tokens.next() else {
                    return Truth::Unknown;
                };
                stack.push(Some(n as i64));
            }
            10 => {
                let Some(a) = stack.pop() else {
                    return Truth::Unknown;
                };
                stack.push(a.map(|n| i64::from(n == 0)));
            }
            3..=9 | 11 | 12 => {
                let (Some(b), Some(a)) = (stack.pop(), stack.pop()) else {
                    return Truth::Unknown;
                };
                let compare =
                    |holds: fn(&i64, &i64) -> bool| a.zip(b).map(|(a, b)| i64::from(holds(&a, &b)));
                stack.push(match t {
                    3 => compare(i64::ne),
                    4 => compare(i64::gt),
                    5 => compare(i64::ge),
                    6 => compare(i64::lt),
                    7 => compare(i64::le),
                    8 => match (truth(a), truth(b)) {
                        (Some(false), _) | (_, Some(false)) => Some(0),
                        (Some(true), Some(true)) => Some(1),
                        _ => None,
                    },
                    9 => match (truth(a), truth(b)) {
                        (Some(true), _) | (_, Some(true)) => Some(1),
                        (Some(false), Some(false)) => Some(0),
                        _ => None,
                    },
                    _ => compare(i64::eq),
                });
            }
            13..=0xfff => return Truth::Unknown,
            r => stack.push(value(r)),
        }
    }
    match stack.as_slice() {
        [Some(0)] => Truth::False,
        [Some(_)] => Truth::True,
        _ => Truth::Unknown,
    }
}

/// The gender a node's condition stream names, when it names exactly one.
fn parse_gender(value: Option<&Value>) -> Option<bool> {
    let Some(Value::List(items)) = value else {
        return None;
    };
    let has = |wanted: u64| {
        items
            .iter()
            .any(|item| matches!(item, Value::Ref(id) | Value::Ref2(id) if *id == wanted))
    };
    match (has(GENDER_REF_FEMALE), has(GENDER_REF_MALE)) {
        (true, false) => Some(true),
        (false, true) => Some(false),
        _ => None,
    }
}

/// Whether a node's condition stream asks for a group ([`GROUP_REF`],
/// `Some(true)`) or a player alone ([`SOLO_REF`], `Some(false)`).
fn parse_group(value: Option<&Value>) -> Option<bool> {
    let Some(Value::List(items)) = value else {
        return None;
    };
    let has = |wanted: u64| {
        items
            .iter()
            .any(|item| matches!(item, Value::Ref(id) | Value::Ref2(id) if *id == wanted))
    };
    match (has(GROUP_REF), has(SOLO_REF)) {
        (true, false) => Some(true),
        (false, true) => Some(false),
        _ => None,
    }
}

/// A stage reference without a `:mark` suffix. Some records write the mark
/// into the stage field (`stg.alliance.old_wounds.scene_030_malgus:NPC62`),
/// and the stage it names is the part before the colon.
fn stage_reference(s: &str) -> String {
    s.split(':').next().unwrap_or(s).trim().to_string()
}

fn parse_stage_mark_ref(value: &Value) -> Option<StageMarkRef> {
    let Value::Object(outer) = value else {
        return None;
    };
    let Some(Value::Object(inner)) = get(outer, STAGE_MARK_INNER) else {
        return None;
    };
    let Some(Value::Str(stage)) = get(inner, STAGE_MARK_STAGE) else {
        return None;
    };
    let Some(Value::Str(mark)) = get(inner, STAGE_MARK_NAME) else {
        return None;
    };
    Some(StageMarkRef {
        stage: stage_reference(stage),
        mark: mark.trim().to_string(),
    })
}

fn stage_group_entry(groups: &mut Vec<StageGroup>, id: i64) -> usize {
    if let Some(i) = groups.iter().position(|g| g.id == id) {
        return i;
    }
    groups.push(StageGroup {
        id,
        ..Default::default()
    });
    groups.len() - 1
}

fn parse_stage_groups(fields: &[Field]) -> Vec<StageGroup> {
    let mut groups: Vec<StageGroup> = Vec::new();
    if let Some(Value::Map(by_group)) = get(fields, STAGE_PLAYER_MARKS) {
        for (gk, gv) in by_group {
            let Value::Int(gid) = gk else { continue };
            let Value::Map(slots) = gv else { continue };
            if let Some(mark_ref) = slots.iter().find_map(|(_, v)| parse_stage_mark_ref(v)) {
                let i = stage_group_entry(&mut groups, *gid);
                groups[i].player = Some(mark_ref);
            }
        }
    }
    if let Some(Value::Map(by_group)) = get(fields, STAGE_NPC_MARKS) {
        for (gk, gv) in by_group {
            let Value::Int(gid) = gk else { continue };
            let Value::Map(npcs) = gv else { continue };
            let i = stage_group_entry(&mut groups, *gid);
            for (nk, nv) in npcs {
                let (Value::Ref(npc_id) | Value::Ref2(npc_id)) = nk else {
                    continue;
                };
                if let Some(mark_ref) = parse_stage_mark_ref(nv) {
                    groups[i].npcs.push((*npc_id, mark_ref));
                }
                if let Value::Object(member) = nv {
                    if let Some(Value::Str(role)) = get(member, STAGE_HOLOCALL) {
                        groups[i].holocalls.push((*npc_id, role.trim().to_string()));
                    }
                    if let Some(Value::Str(posture)) = get(member, STAGE_POSTURE) {
                        groups[i]
                            .postures
                            .push((*npc_id, posture.trim().to_string()));
                    }
                }
            }
        }
    }
    groups
}

fn parse_ref_int_map(value: Option<&Value>) -> Vec<(u64, i64)> {
    let Some(Value::Map(entries)) = value else {
        return Vec::new();
    };
    entries
        .iter()
        .filter_map(|(k, v)| match (k, v) {
            (Value::Ref(id) | Value::Ref2(id), Value::Int(n)) => Some((*id, *n)),
            _ => None,
        })
        .collect()
}

fn parse_transaction(value: Option<&Value>) -> Option<Transaction> {
    let Some(Value::Object(fields)) = value else {
        return None;
    };
    let credits = match get(fields, TRANSACTION_CREDITS) {
        Some(Value::Int(c)) => *c,
        _ => 0,
    };
    let items = parse_ref_int_map(get(fields, TRANSACTION_ITEMS));
    let influence = parse_ref_int_map(get(fields, TRANSACTION_INFLUENCE));
    let tx = Transaction {
        credits,
        items,
        influence,
    };
    (!tx.is_empty()).then_some(tx)
}

fn parse_hydra_hooks(value: Option<&Value>) -> Vec<HydraHook> {
    let Some(Value::List(items)) = value else {
        return Vec::new();
    };
    items
        .iter()
        .filter_map(|item| {
            let Value::Object(fields) = item else {
                return None;
            };
            let hydra = match get(fields, NODE_HYDRA_HOOK_HYDRA) {
                Some(Value::Ref(id) | Value::Ref2(id)) if *id != 0 => *id,
                _ => return None,
            };
            let hook = match get(fields, NODE_HYDRA_HOOK_HOOK) {
                Some(Value::Str(s)) => s.trim().to_string(),
                _ => return None,
            };
            if hook.is_empty() {
                return None;
            }
            Some(HydraHook {
                hydra,
                hook,
                is_quest_action: matches!(
                    get(fields, NODE_HYDRA_HOOK_IS_QUEST_ACTION),
                    Some(Value::Bool(true))
                ),
                fire_immediately: matches!(
                    get(fields, NODE_HYDRA_HOOK_FIRE_IMMEDIATELY),
                    Some(Value::Bool(true))
                ),
            })
        })
        .collect()
}

fn node(fields: &[Field]) -> Option<Node> {
    let Some(Value::Int(id)) = get(fields, NODE_ID) else {
        return None;
    };
    let line = string_ref(fields);
    let force_reward = match get(fields, FORCE_REWARD) {
        Some(Value::Enum(2)) => ForceReward::LightSide,
        Some(Value::Enum(3)) => ForceReward::DarkSide,
        _ => ForceReward::None,
    };
    let transaction_cost = parse_transaction(get(fields, TRANSACTION_COST));
    let transaction_reward = parse_transaction(get(fields, TRANSACTION_REWARD));
    let mut quests: Vec<QuestCondition> = vec![];
    if let Some(Value::Map(m)) = get(fields, QUEST_FLAG) {
        for (k, v) in m {
            if let (Value::Ref(q) | Value::Ref2(q), Value::Bool(b)) = (k, v) {
                let i = quest_entry(&mut quests, *q);
                quests[i].flag = Some(*b);
            }
        }
    }
    if let Some(Value::Map(m)) = get(fields, QUEST_STEPS) {
        for (k, v) in m {
            if let Value::Ref(q) | Value::Ref2(q) = k {
                let i = quest_entry(&mut quests, *q);
                quests[i].steps = ints(Some(v));
            }
        }
    }
    let quest_set = |id| -> Vec<u64> {
        let Some(Value::Map(m)) = get(fields, id) else {
            return vec![];
        };
        m.iter()
            .filter_map(|(k, v)| match (k, v) {
                (Value::Ref(q) | Value::Ref2(q), Value::Bool(true)) => Some(*q),
                _ => None,
            })
            .collect()
    };
    let as_ref = |v: Option<&Value>| match v {
        Some(Value::Ref(r) | Value::Ref2(r)) if *r != 0 => Some(*r),
        _ => None,
    };
    let action = as_ref(get(fields, ACTION_QUEST)).map(|q| {
        let expr = match get(fields, ACTION_EXPRESSION) {
            Some(Value::List(items)) => items
                .iter()
                .filter_map(|v| match v {
                    Value::Ref(r) | Value::Ref2(r) => Some(*r),
                    Value::Int(i) => Some(*i as u64),
                    _ => None,
                })
                .collect(),
            _ => vec![],
        };
        (q, expr)
    });
    let hook = match (as_ref(get(fields, ACTION_QUEST)), get(fields, NODE_HOOK)) {
        (Some(q), Some(Value::Int(h))) if *h != 0 => Some((
            q,
            *h,
            match get(fields, NODE_HOOK_COUNT) {
                Some(Value::Int(n)) => *n,
                _ => 1,
            },
        )),
        _ => None,
    };
    let (timelines, other_conditions) = parse_timelines(get(fields, TIMELINES));
    Some(Node {
        grants: quest_set(QUEST_GRANTS),
        ends: quest_set(QUEST_ENDS),
        action,
        hook,
        reward_quest: as_ref(get(fields, REWARD_QUEST)),
        camera: camera_actions(fields),
        timelines,
        stage_group: match get(fields, STAGE_GROUP) {
            Some(Value::Int(g)) => Some(*g),
            _ => None,
        },
        classes: parse_classes(get(fields, CONDITION_STREAM)),
        female_only: parse_gender(get(fields, CONDITION_STREAM)),
        group_only: parse_group(get(fields, CONDITION_STREAM)),
        condition: match get(fields, FULL_CONDITION_STREAM) {
            Some(Value::List(items)) => items
                .iter()
                .filter_map(|v| match v {
                    Value::Ref(r) | Value::Ref2(r) => Some(*r),
                    Value::Int(i) => Some(*i as u64),
                    _ => None,
                })
                .collect(),
            _ => vec![],
        },
        quests,
        special: None,
        plain_start: matches!(get(fields, PLAIN_START), Some(Value::Bool(true))),
        other_conditions,
        id: *id,
        next: ints(get(fields, NEXT)),
        speaker: match get(fields, SPEAKER) {
            Some(Value::Ref(r) | Value::Ref2(r)) => Some(*r),
            _ => None,
        },
        player: matches!(get(fields, PLAYER_NODE), Some(Value::Bool(true))),
        empty: matches!(get(fields, EMPTY_NODE), Some(Value::Bool(true))),
        generic: match get(fields, GENERIC_NODE) {
            Some(Value::Int(n)) => Some(*n),
            _ => None,
        },
        listener: match get(fields, LISTENER) {
            Some(Value::Ref(r) | Value::Ref2(r)) => Some(*r),
            _ => None,
        },
        voice_bank: match get(fields, VOICE_BANK) {
            Some(Value::Str(s)) => Some(s.clone()),
            _ => None,
        },
        sound: match get(fields, SOUND) {
            Some(Value::Int(i)) => Some(*i),
            _ => None,
        },
        ambient_tag: match get(fields, AMBIENT_TAG) {
            Some(Value::Int(tag)) => Some(*tag),
            _ => None,
        },
        voice_effect: match get(fields, VOICE_EFFECT) {
            Some(Value::Int(style)) if *style != 0 => Some(*style),
            _ => None,
        },
        line,
        posture: match get(fields, POSTURE) {
            Some(Value::Str(s)) if !s.is_empty() => Some(s.clone()),
            _ => None,
        },
        holocom_scale: match get(fields, HOLOCOM_SCALE) {
            Some(Value::Str(s)) if !s.is_empty() => Some(s.clone()),
            _ => None,
        },
        force_reward,
        force_reward_size: match get(fields, FORCE_REWARD_SIZE) {
            Some(Value::Int(id)) => Some(*id as u64),
            _ => None,
        },
        transaction_cost,
        transaction_reward,
        hydra_hooks: parse_hydra_hooks(get(fields, NODE_HYDRA_HOOKS)),
        slash_command: match get(fields, SLASH_COMMAND_NAME) {
            Some(Value::Str(name)) if !name.trim().is_empty() => {
                let arg = match get(fields, SLASH_COMMAND_ARGUMENT) {
                    Some(Value::Str(a)) => a.trim().to_string(),
                    _ => String::new(),
                };
                Some((name.trim().to_string(), arg))
            }
            _ => None,
        },
    })
}

/// A conversation's nodes from its decoded fields; `None` if it has no
/// node map.
pub fn read(fields: &Fields) -> Option<Conversation> {
    let Some(Value::Map(entries)) = get(&fields.fields, NODES) else {
        return None;
    };
    let mut nodes: Vec<Node> = entries
        .iter()
        .filter_map(|(_, v)| match v {
            Value::Object(f) => node(f),
            _ => None,
        })
        .collect();
    // Other maps of node-shaped objects (a number and a follow-on list):
    // special nodes some conversations link to.
    let mut node_maps = vec![NODES];
    for top in &fields.fields {
        if top.id == NODES || top.id == LINKS {
            continue;
        }
        let Value::Map(entries) = &top.value else {
            continue;
        };
        let mut is_node_map = false;
        for (_, v) in entries {
            let Value::Object(f) = v else { continue };
            if get(f, NEXT).is_none() {
                continue;
            }
            if let Some(mut n) = node(f) {
                n.special = Some(top.id);
                nodes.push(n);
                is_node_map = true;
            }
        }
        if is_node_map {
            node_maps.push(top.id);
        }
    }
    nodes.sort_by_key(|n| n.id);
    let mut links: Vec<(i64, i64)> = match get(&fields.fields, LINKS) {
        Some(Value::Map(entries)) => entries
            .iter()
            .filter_map(|(_, v)| {
                let Value::Object(f) = v else { return None };
                match (get(f, NODE_ID), get(f, LINK_TO)) {
                    (Some(Value::Int(from)), Some(Value::Int(to))) => Some((*from, *to)),
                    _ => None,
                }
            })
            .collect(),
        _ => vec![],
    };
    links.sort_unstable();
    let root = match get(&fields.fields, ROOT) {
        Some(Value::Object(f)) => ints(get(f, NEXT)),
        _ => vec![],
    };
    let default_speaker = match get(&fields.fields, ROOT) {
        Some(Value::Object(f)) => match get(f, DEFAULT_SPEAKER) {
            Some(Value::Ref(r) | Value::Ref2(r)) => Some(*r),
            _ => None,
        },
        _ => None,
    };
    let stages: Vec<String> = match get(&fields.fields, STAGES) {
        Some(Value::List(items)) => items
            .iter()
            .filter_map(|v| match v {
                Value::Str(s) => Some(stage_reference(s)),
                _ => None,
            })
            .collect(),
        _ => vec![],
    };
    let cast: Vec<(i64, String)> = match get(&fields.fields, CAST) {
        Some(Value::Map(entries)) => entries
            .iter()
            .filter_map(|(k, v)| {
                let Value::Int(id) = k else { return None };
                let Value::Object(obj) = v else { return None };
                let Value::Str(fqn) = get(obj, CAST_FQN)? else {
                    return None;
                };
                Some((*id, fqn.trim().to_string()))
            })
            .collect(),
        _ => vec![],
    };
    let stage_groups = parse_stage_groups(&fields.fields);
    // Camera instructions outside the node maps (a per-node camera map, say).
    let mut camera = vec![];
    for top in &fields.fields {
        if node_maps.contains(&top.id)
            || top.id == LINKS
            || top.id == ROOT
            || top.id == STAGE_PLAYER_MARKS
            || top.id == STAGE_NPC_MARKS
        {
            continue;
        }
        camera.extend(actions_under(top));
    }
    let cnv_type = match get(&fields.fields, CONVERSATION_TYPE) {
        Some(Value::Enum(3)) => ConversationType::Kotor,
        Some(Value::Enum(4)) => ConversationType::Comlink,
        _ => ConversationType::Standard,
    };
    Some(Conversation {
        cnv_type,
        nodes,
        links,
        root,
        stage: stages
            .first()
            .cloned()
            .or_else(|| stage_name(&fields.fields)),
        stages,
        cast,
        stage_groups,
        camera,
        default_speaker,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn holocall_roles_say_who_is_a_hologram_and_how_big() {
        for role in [
            "Cell (Personal Holocall)",
            "Phone Booth (holopad)",
            "1 to 1 (Standard Scale)",
            "Dashboard (0.3 Scale)",
            "Broadcast (10x Scale)",
            "2x",
            "Force Ghost",
        ] {
            assert!(is_hologram_role(role), "{role}");
        }
        assert!(!is_hologram_role("Non-Holocom"));
        assert!(is_force_ghost_role("Force Ghost"));
        assert!(!is_force_ghost_role("Cell (Personal Holocall)"));
        assert_eq!(hologram_role_scale("Dashboard (0.3 Scale)"), 0.3);
        assert_eq!(hologram_role_scale("Broadcast (10x Scale)"), 10.0);
        assert_eq!(hologram_role_scale("1 to 1 (Standard Scale)"), 1.0);
        assert_eq!(hologram_role_scale("2x"), 2.0);
        assert_eq!(hologram_role_scale("5x"), 5.0);
        assert_eq!(hologram_role_scale("Cell (Personal Holocall)"), 1.0);
    }

    fn f(id: u64, value: Value) -> Field {
        Field { id, kind: 0, value }
    }

    fn node_value(id: i64, next: &[i64], string: i64) -> Value {
        Value::Object(vec![
            f(NODE_ID, Value::Int(id)),
            f(
                NEXT,
                Value::List(next.iter().map(|&n| Value::Int(n)).collect()),
            ),
            f(SPEAKER, Value::Ref(0xe000_0000_0000_0001)),
            f(VOICE_BANK, Value::Str("cnv.bank".into())),
            f(SOUND, Value::Int(42)),
            f(
                LINE,
                Value::Map(vec![(
                    Value::Int(id),
                    Value::Object(vec![
                        f(LINE_STRING, Value::Int(string)),
                        f(LINE_TABLE, Value::Str("str.cnv.test".into())),
                    ]),
                )]),
            ),
        ])
    }

    #[test]
    fn reads_nodes_links_and_lines() {
        let fields = Fields {
            header_ids: vec![],
            class: 25,
            fields: vec![
                f(
                    NODES,
                    Value::Map(vec![
                        (Value::Int(3), node_value(3, &[], 300)),
                        (Value::Int(1), node_value(1, &[2, 3], 100)),
                        (Value::Int(2), node_value(2, &[3, 9, 7], 200)),
                    ]),
                ),
                f(
                    ROOT,
                    Value::Object(vec![f(
                        NEXT,
                        Value::List(vec![Value::Int(2), Value::Int(1)]),
                    )]),
                ),
                f(
                    LINKS,
                    Value::Map(vec![(
                        Value::Int(7),
                        Value::Object(vec![f(NODE_ID, Value::Int(7)), f(LINK_TO, Value::Int(1))]),
                    )]),
                ),
            ],
        };
        let c = read(&fields).unwrap();
        assert_eq!(c.nodes.iter().map(|n| n.id).collect::<Vec<_>>(), [1, 2, 3]);
        assert_eq!(c.node(1).unwrap().next, [2, 3]);
        assert_eq!(c.node(2).unwrap().line, Some(("str.cnv.test".into(), 200)));
        assert_eq!(c.node(1).unwrap().voice_bank.as_deref(), Some("cnv.bank"));
        assert_eq!(c.starts(), [1]);
        assert_eq!(c.links, [(7, 1)]);
        assert_eq!(c.root, [2, 1]);
        assert_eq!(c.resolve(7).map(|n| n.id), Some(1));
        assert_eq!(c.dangling(), [(2, 9)]);
    }

    #[test]
    fn a_node_keeps_its_ambient_tag() {
        let Value::Object(mut fields) = node_value(1, &[], 100) else {
            unreachable!()
        };
        assert_eq!(node(&fields).unwrap().ambient_tag, None);
        fields.push(f(AMBIENT_TAG, Value::Int(-6729554921632447809)));
        assert_eq!(
            node(&fields).unwrap().ambient_tag,
            Some(-6729554921632447809)
        );
    }

    #[test]
    fn a_node_names_its_voice_effect_unless_it_is_zero() {
        let Value::Object(fields) = node_value(1, &[], 100) else {
            unreachable!()
        };
        assert_eq!(node(&fields).unwrap().voice_effect, None);
        let with = |value: i64| {
            let mut fields = fields.clone();
            fields.push(f(VOICE_EFFECT, Value::Int(value)));
            node(&fields).unwrap().voice_effect
        };
        assert_eq!(with(0), None);
        assert_eq!(with(5120481407138531906), Some(5120481407138531906));
    }

    #[test]
    fn objects_without_nodes_are_not_conversations() {
        let fields = Fields {
            header_ids: vec![],
            class: 0,
            fields: vec![],
        };
        assert!(read(&fields).is_none());
    }

    #[test]
    fn every_class_reference_has_a_name() {
        for (id, name) in [
            (CLASS_REF_JEDI_KNIGHT, "jedi_knight"),
            (CLASS_REF_JEDI_WIZARD, "jedi_wizard"),
            (CLASS_REF_TROOPER, "trooper"),
            (CLASS_REF_SMUGGLER, "smuggler"),
            (CLASS_REF_SITH_WARRIOR, "sith_warrior"),
            (CLASS_REF_SITH_SORCERER, "sith_sorcerer"),
            (CLASS_REF_BOUNTY_HUNTER, "bounty_hunter"),
            (CLASS_REF_SPY, "spy"),
        ] {
            let stream = Value::List(vec![Value::Ref(id)]);
            assert_eq!(parse_classes(Some(&stream)), [name.to_string()]);
        }
    }

    #[test]
    fn a_stage_reference_drops_a_mark_suffix() {
        assert_eq!(stage_reference(" stg.a.b:NPC62 "), "stg.a.b");
        assert_eq!(stage_reference("stg.a.b"), "stg.a.b");
    }

    #[test]
    fn reads_quest_conditions() {
        let quest = 0xe000_0000_0000_00aa;
        let mut node = match node_value(4, &[], 400) {
            Value::Object(f) => f,
            _ => unreachable!(),
        };
        node.push(f(
            QUEST_FLAG,
            Value::Map(vec![(Value::Ref(quest), Value::Bool(true))]),
        ));
        node.push(f(
            QUEST_STEPS,
            Value::Map(vec![(Value::Ref(quest), Value::List(vec![Value::Int(77)]))]),
        ));
        node.push(f(PLAIN_START, Value::Bool(true)));
        let fields = Fields {
            header_ids: vec![],
            class: 25,
            fields: vec![f(
                NODES,
                Value::Map(vec![(Value::Int(4), Value::Object(node))]),
            )],
        };
        let n = read(&fields).unwrap().nodes.remove(0);
        assert_eq!(
            n.quests,
            [QuestCondition {
                quest,
                flag: Some(true),
                steps: vec![77]
            }]
        );
        assert!(n.plain_start);
        assert_eq!(n.other_conditions, 0);
    }

    #[test]
    fn the_start_follows_quest_steps() {
        let quest = 0xe000_0000_0000_00aa;
        let conditioned = |id: i64, steps: Vec<i64>| {
            let Value::Object(mut f) = node_value(id, &[], 0) else {
                unreachable!()
            };
            f.push(super::tests::f(
                QUEST_STEPS,
                Value::Map(vec![(
                    Value::Ref(quest),
                    Value::List(steps.into_iter().map(Value::Int).collect()),
                )]),
            ));
            Value::Object(f)
        };
        let fields = Fields {
            header_ids: vec![],
            class: 25,
            fields: vec![
                f(
                    NODES,
                    Value::Map(vec![
                        (Value::Int(1), node_value(1, &[], 0)),
                        (Value::Int(2), node_value(2, &[], 0)),
                        (Value::Int(3), conditioned(3, vec![77, 78])),
                    ]),
                ),
                f(
                    ROOT,
                    Value::Object(vec![f(
                        NEXT,
                        Value::List(vec![Value::Int(2), Value::Int(3), Value::Int(1)]),
                    )]),
                ),
            ],
        };
        let c = read(&fields).unwrap();
        let at = |step: Option<i64>| {
            c.start(&move |q| (q == quest).then_some(step).flatten().map(|s| vec![s]))
                .map(|n| n.id)
        };
        // At a listed step, the conditioned start wins though it comes second.
        assert_eq!(at(Some(78)), Some(3));
        // Otherwise the first unconditioned start in the root's order.
        assert_eq!(at(Some(5)), Some(2));
        assert_eq!(at(None), Some(2));
    }

    #[test]
    fn an_empty_plain_start_gives_way_to_one_that_speaks() {
        // Laotah's shape: root order [40, 2, 1]; 40 has no line and leads
        // nowhere, 2 waits for a quest step, 1 is a plain start with a line.
        let node = |id: i64, line: bool, next: Vec<i64>, quests: Vec<QuestCondition>| Node {
            id,
            next,
            line: line.then(|| ("str.cnv.x".to_string(), id as u64)),
            quests,
            ..Node::default()
        };
        let quest = 9;
        let c = Conversation {
            nodes: vec![
                node(1, true, vec![], vec![]),
                node(
                    2,
                    true,
                    vec![3],
                    vec![QuestCondition {
                        quest,
                        flag: None,
                        steps: vec![77],
                    }],
                ),
                node(3, true, vec![], vec![]),
                node(40, false, vec![], vec![]),
            ],
            root: vec![40, 2, 1],
            ..Conversation::default()
        };
        let at = |step: Option<i64>| {
            c.start(&move |q| (q == quest).then_some(step).flatten().map(|s| vec![s]))
                .map(|n| n.id)
        };
        assert_eq!(at(Some(77)), Some(2), "the quest's step picks its start");
        assert_eq!(at(Some(5)), Some(1), "off the step, the start that speaks");
        assert_eq!(at(None), Some(1));
    }

    #[test]
    fn voice_files_follow_the_conversation_name() {
        assert_eq!(
            voice_bank_path("en-us", "cnv.qtr.1x3.event"),
            "/resources/en-us/bnk2/cnv_qtr_1x3_event.acb"
        );
        assert_eq!(
            voice_entries("cnv.a.b", 29, "trooper", true),
            [
                "cnv_a_b_29_trooper_f.wem",
                "cnv_a_b_29_trooper_m.wem",
                "cnv_a_b_29_f.wem",
                "cnv_a_b_29_m.wem"
            ]
        );
    }

    #[test]
    fn face_animations_follow_the_conversation_name() {
        assert_eq!(
            face_anim_paths("en-us", "cnv.location.a.b"),
            vec![
                "/resources/en-us/fxe/cnv/location/a/b.fxe".to_string(),
                "/resources/alien/fxe/cnv/alien_vo/location/a/b.fxe".to_string(),
            ]
        );
        assert_eq!(
            face_anim_paths("en-us", "cnv.alien_vo.bith.m_med"),
            ["/resources/alien/fxe/cnv/alien_vo/bith/m_med.fxe"]
        );
        assert_eq!(
            shared_bank_path("cnv.alien_vo.bith.m_med"),
            "/resources/bnk2/cnv_alien_vo_bith_m_med.acb"
        );
    }

    #[test]
    fn special_node_maps_are_followed() {
        let special = 0x4000_0042_9801_f2f4;
        let fields = Fields {
            header_ids: vec![],
            class: 25,
            fields: vec![
                f(
                    NODES,
                    Value::Map(vec![(Value::Int(1), node_value(1, &[5], 0))]),
                ),
                f(
                    special,
                    Value::Map(vec![(
                        Value::Int(5),
                        Value::Object(vec![
                            f(NODE_ID, Value::Int(5)),
                            f(NEXT, Value::List(vec![])),
                        ]),
                    )]),
                ),
            ],
        };
        let c = read(&fields).unwrap();
        assert_eq!(c.node(5).unwrap().special, Some(special));
        assert!(c.dangling().is_empty());
    }

    #[test]
    fn reads_camera_instructions_by_shape() {
        let instructions = Value::Map(vec![
            (
                Value::Int(1),
                Value::Object(vec![
                    f(0x40, Value::Str("CAM2".into())),
                    f(0x41, Value::Float(2.5)),
                ]),
            ),
            (
                Value::Int(2),
                Value::Object(vec![f(0x40, Value::Int(3)), f(0x41, Value::Float(1.0))]),
            ),
            (
                Value::Int(3),
                Value::Object(vec![f(0x40, Value::Str("CAM4".into()))]),
            ),
            // A small number on its own is not evidence: too many objects
            // hold one.
            (Value::Int(4), Value::Object(vec![f(0x40, Value::Int(7))])),
        ]);
        let Value::Object(mut node_fields) = node_value(1, &[], 100) else {
            unreachable!()
        };
        node_fields.push(f(0x42, instructions));
        let fields = Fields {
            header_ids: vec![],
            class: 25,
            fields: vec![
                f(
                    NODES,
                    Value::Map(vec![(Value::Int(1), Value::Object(node_fields))]),
                ),
                f(0x43, Value::Str("stg.test.intro".into())),
            ],
        };
        let c = read(&fields).unwrap();
        assert_eq!(c.stage.as_deref(), Some("stg.test.intro"));
        let actions = &c.nodes[0].camera;
        assert_eq!(actions.len(), 3);
        assert_eq!(actions[0].kind, CameraActionKind::Move);
        assert_eq!(actions[0].mark.as_deref(), Some("CAM2"));
        assert_eq!(actions[0].seconds, Some(2.5));
        // The field it was found under, so the rule can be checked.
        assert_eq!(actions[0].field, 0x42);
        // A number beside a duration is a mark's number.
        assert_eq!(actions[1].kind, CameraActionKind::Move);
        assert_eq!(actions[1].mark.as_deref(), Some("CAM3"));
        // A name with no duration is a cut.
        assert_eq!(actions[2].kind, CameraActionKind::Set);
        assert_eq!(actions[2].seconds, None);
        assert_eq!(c.camera_actions().len(), 3);
        assert_eq!(c.camera_actions()[0].0, Some(1));
    }

    #[test]
    fn camera_instructions_can_sit_outside_the_nodes() {
        let fields = Fields {
            header_ids: vec![],
            class: 25,
            fields: vec![
                f(
                    NODES,
                    Value::Map(vec![(Value::Int(1), node_value(1, &[], 0))]),
                ),
                f(
                    0x50,
                    Value::Map(vec![(
                        Value::Int(1),
                        Value::Object(vec![
                            f(0x51, Value::Ref(0xe000_0000_0000_00aa)),
                            f(0x52, Value::Float(0.75)),
                        ]),
                    )]),
                ),
            ],
        };
        let c = read(&fields).unwrap();
        assert_eq!(c.camera.len(), 1);
        assert_eq!(c.camera[0].kind, CameraActionKind::Move);
        assert_eq!(c.camera[0].mark_ref, Some(0xe000_0000_0000_00aa));
        assert_eq!(c.camera[0].mark, None);
        // The node maps are not read twice.
        assert!(c.nodes[0].camera.is_empty());
        assert_eq!(c.camera_actions().len(), 1);
        assert_eq!(c.camera_actions()[0].0, None);
        assert_eq!(c.stage, None);
    }

    #[test]
    fn reads_timelines_cast_stage_groups_and_class_predicates() {
        let act = |kind: &str, arg: &str, actor: i64, params: &str| {
            let mut fs = vec![
                f(ACTION_NAME, Value::Str(kind.into())),
                f(ACTION_ARG, Value::Str(arg.into())),
                f(ACTION_ACTOR, Value::Int(actor)),
            ];
            if !params.is_empty() {
                fs.push(f(ACTION_PARAMS, Value::Str(params.into())));
            }
            Value::Object(fs)
        };
        let track = |conds: Vec<Value>, kfs: Vec<Value>| {
            Value::Object(vec![
                f(TRACK_KEYFRAMES, Value::List(kfs)),
                f(
                    TRACK_CONDITIONS,
                    Value::Object(vec![
                        f(TRACK_COND_LIST, Value::List(conds)),
                        f(TRACK_COND_LOGIC, Value::Str("and".into())),
                    ]),
                ),
            ])
        };
        let Value::Object(mut n1) = node_value(142, &[143], 73014921152) else {
            unreachable!()
        };
        n1.push(f(STAGE_GROUP, Value::Int(99)));
        n1.push(f(
            CONDITION_STREAM,
            Value::List(vec![
                Value::Ref(CLASS_REF_JEDI_KNIGHT),
                Value::Ref(GENDER_REF_FEMALE),
            ]),
        ));
        n1.push(f(
            TIMELINES,
            Value::List(vec![
                track(
                    vec![act("Is Class", "trooper", ACTOR_SPEAKER, "")],
                    vec![Value::Object(vec![
                        f(KEYFRAME_TIME, Value::Float(2.0)),
                        f(KEYFRAME_ACTIONS, Value::List(vec![])),
                    ])],
                ),
                track(
                    vec![],
                    vec![
                        Value::Object(vec![f(
                            KEYFRAME_ACTIONS,
                            Value::List(vec![
                                act("Set Camera", "stg.ship.intro:CAM3", ACTOR_SPEAKER, ""),
                                act(
                                    "Play Animation",
                                    "_conversation._standing.hand.dl_2hand_10",
                                    ACTOR_SPEAKER,
                                    "start=0.50;",
                                ),
                            ]),
                        )]),
                        Value::Object(vec![
                            f(KEYFRAME_TIME, Value::Float(7.62)),
                            f(KEYFRAME_ACTIONS, Value::List(vec![])),
                        ]),
                    ],
                ),
            ]),
        ));
        let mark_obj = |stage: &str, mark: &str| {
            Value::Object(vec![f(
                STAGE_MARK_INNER,
                Value::Object(vec![
                    f(STAGE_MARK_STAGE, Value::Str(stage.into())),
                    f(STAGE_MARK_NAME, Value::Str(mark.into())),
                ]),
            )])
        };
        let fields = Fields {
            header_ids: vec![],
            class: 25,
            fields: vec![
                f(
                    STAGES,
                    Value::List(vec![Value::Str("stg.ship.intro".into())]),
                ),
                f(
                    CAST,
                    Value::Map(vec![(
                        Value::Int(42),
                        Value::Object(vec![f(CAST_FQN, Value::Str("npc.ship.c2n2".into()))]),
                    )]),
                ),
                f(
                    STAGE_PLAYER_MARKS,
                    Value::Map(vec![(
                        Value::Int(99),
                        Value::Map(vec![(Value::Int(1), mark_obj("stg.ship.intro", "PC2"))]),
                    )]),
                ),
                f(
                    STAGE_NPC_MARKS,
                    Value::Map(vec![(
                        Value::Int(99),
                        Value::Map(vec![(
                            Value::Ref(0xe000_0000_0000_0001),
                            mark_obj("stg.ship.intro", "NPC1"),
                        )]),
                    )]),
                ),
                f(
                    NODES,
                    Value::Map(vec![(Value::Int(142), Value::Object(n1))]),
                ),
            ],
        };
        let c = read(&fields).unwrap();
        assert_eq!(c.stages, ["stg.ship.intro"]);
        assert_eq!(c.cast_fqn(42), Some("npc.ship.c2n2"));
        let sg = c.stage_group(99).unwrap();
        assert_eq!(sg.player.as_ref().unwrap().mark, "PC2");
        assert_eq!(sg.npcs[0].1.mark, "NPC1");
        let node = c.node(142).unwrap();
        assert!(node.allows_class("jedi_knight"));
        assert!(!node.allows_class("trooper"));
        // The stream also limits the node to female players.
        assert_eq!(node.female_only, Some(true));
        assert!(node.allows("jedi_knight", true));
        assert!(!node.allows("jedi_knight", false));
        assert!(!node.allows("trooper", true));
        assert_eq!(
            parse_gender(Some(&Value::List(vec![Value::Ref(GENDER_REF_MALE)]))),
            Some(false)
        );
        assert_eq!(
            parse_gender(Some(&Value::List(vec![
                Value::Ref(GENDER_REF_MALE),
                Value::Ref(GENDER_REF_FEMALE)
            ]))),
            None
        );
        assert_eq!(node.other_conditions, 0);
        let tl = node.timeline_for("jedi_knight", false).unwrap();
        assert!((tl.duration() - 7.62).abs() < 1e-4);
        assert_eq!(tl.keyframes[0].actions[0].kind, "Set Camera");
        assert_eq!(tl.keyframes[0].actions[1].param_f32("start"), Some(0.5));
        assert_eq!(node.duration("trooper", false), Some(2.0));
    }

    #[test]
    fn a_group_only_node_is_never_played_alone() {
        let stream = |id| Some(Value::List(vec![Value::Ref(id), Value::Int(1)]));
        assert_eq!(parse_group(stream(GROUP_REF).as_ref()), Some(true));
        assert_eq!(parse_group(stream(SOLO_REF).as_ref()), Some(false));
        assert_eq!(parse_group(stream(GENDER_REF_MALE).as_ref()), None);
        let group = Node {
            group_only: Some(true),
            ..Node::default()
        };
        let solo = Node {
            group_only: Some(false),
            ..Node::default()
        };
        assert!(!group.allows("jedi_knight", false));
        assert!(solo.allows("jedi_knight", false));
        assert!(Node::default().allows("jedi_knight", true));
    }

    #[test]
    fn a_condition_reads_class_and_quest_variables() {
        const VAR_CD: u64 = 0xa9cb_998f_eba9_00cd;
        const VAR_CE: u64 = 0xa9cb_998f_eba9_00ce;
        // Ranna Taoven's start #67, as the install holds it.
        let ranna_67 = [1, 1, CLASS_REF_JEDI_KNIGHT, 1, 11, VAR_CE, 1, 11, 8, 8, 8];
        let knight = |ce: Option<i64>| {
            move |r: u64| {
                player_term(r, "jedi_knight", false).or(if r == VAR_CE { ce } else { None })
            }
        };
        assert_eq!(eval_condition(&ranna_67, &knight(Some(1))), Truth::True);
        assert_eq!(eval_condition(&ranna_67, &knight(Some(0))), Truth::False);
        assert_eq!(eval_condition(&ranna_67, &knight(None)), Truth::Unknown);
        let trooper = |r: u64| player_term(r, "trooper", false).or(Some(1));
        assert_eq!(eval_condition(&ranna_67, &trooper), Truth::False);
        // A class list joined by "or"; an always-true stream; no stream.
        let either = [
            1,
            1,
            CLASS_REF_TROOPER,
            1,
            11,
            CLASS_REF_JEDI_KNIGHT,
            9,
            8,
            8,
        ];
        assert_eq!(eval_condition(&either, &knight(None)), Truth::True);
        assert_eq!(eval_condition(&[1, 1, 8], &knight(None)), Truth::True);
        assert_eq!(eval_condition(&[], &knight(None)), Truth::True);
        // The variable's value against 0 with "!=", inside a class list.
        let not_zero = [1, 1, VAR_CD, 0, 3, 8, 8];
        assert_eq!(eval_condition(&not_zero, &|_| Some(5)), Truth::True);
        assert_eq!(eval_condition(&not_zero, &|_| Some(0)), Truth::False);
        assert_eq!(eval_condition(&not_zero, &|_| None), Truth::Unknown);
        // Garon Jard's branch 46 (the Consular's holograms):
        // `most_recently_used_holo` equals `const_northwest` (2).
        const USED: u64 = 0xaadd_c631_3899_027f;
        const NORTHWEST: u64 = 0xaadd_c631_3899_0281;
        let branch_46 = [
            1,
            1,
            CLASS_REF_JEDI_WIZARD,
            1,
            11,
            USED,
            NORTHWEST,
            12,
            8,
            8,
            8,
        ];
        let used = |holo: Option<i64>| {
            move |r: u64| match r {
                USED => holo,
                NORTHWEST => Some(2),
                _ => player_term(r, "jedi_wizard", false),
            }
        };
        assert_eq!(eval_condition(&branch_46, &used(Some(2))), Truth::True);
        assert_eq!(eval_condition(&branch_46, &used(Some(1))), Truth::False);
        assert_eq!(eval_condition(&branch_46, &used(None)), Truth::Unknown);
    }

    #[test]
    fn a_condition_reads_comparisons_not_and_numbers() {
        const A: u64 = 0xa9cb_998f_eba9_00cd;
        const B: u64 = 0xa9cb_998f_eba9_00ce;
        let run = |tokens: &[u64], a: Option<i64>, b: Option<i64>| {
            eval_condition(tokens, &|r| match r {
                A => a,
                B => b,
                _ => None,
            })
        };
        let truth = |holds| if holds { Truth::True } else { Truth::False };
        // Each code with the left side below, equal to and above the right.
        for (op, below, equal, above) in [
            (3, true, false, true),
            (4, false, false, true),
            (5, false, true, true),
            (6, true, false, false),
            (7, true, true, false),
            (11, false, true, false),
            (12, false, true, false),
        ] {
            for (left, holds) in [(2, below), (3, equal), (4, above)] {
                let got = run(&[A, B, op], Some(left), Some(3));
                assert_eq!(got, truth(holds), "{left} op {op} 3");
            }
            assert_eq!(run(&[A, B, op], Some(3), None), Truth::Unknown);
            assert_eq!(run(&[A, B, op], None, Some(3)), Truth::Unknown);
            assert_eq!(run(&[A, op], Some(3), None), Truth::Unknown);
        }
        // 10 takes one value and leaves an unknown one unknown.
        assert_eq!(run(&[A, 10], Some(0), None), Truth::True);
        assert_eq!(run(&[A, 10], Some(7), None), Truth::False);
        assert_eq!(run(&[A, 10], None, None), Truth::Unknown);
        assert_eq!(run(&[A, B, 10, 8], Some(1), Some(0)), Truth::True);
        assert_eq!(run(&[A, B, 9, 10], Some(0), Some(1)), Truth::False);
        assert_eq!(run(&[10], None, None), Truth::Unknown);
        // 16 marks a number, which may look like an operator or a literal.
        assert_eq!(run(&[A, 16, 8, 5], Some(8), None), Truth::True);
        assert_eq!(run(&[A, 16, 8, 5], Some(7), None), Truth::False);
        assert_eq!(run(&[A, 16], Some(8), None), Truth::Unknown);
        // A code nobody has read is unknown, never false.
        assert_eq!(run(&[A, 1, 13], Some(1), None), Truth::Unknown);
    }

    #[test]
    fn real_game_condition_streams_verify_comparisons_and_not() {
        // Opcode 3 (!=) vs 12 (==): cnv.alliance.yavin_4.dashade.puzzle_chest
        // nodes 253 and 254 check whether slot 1 holds a tablet.
        const SLOT_1: u64 = 8_025_452_500_467_187_992;
        let occupied = [1, 1, SLOT_1, 0, 3, 8, 8];
        let empty = [1, 1, SLOT_1, 0, 12, 8, 8];
        assert_eq!(eval_condition(&occupied, &|_| Some(2)), Truth::True);
        assert_eq!(eval_condition(&empty, &|_| Some(2)), Truth::False);
        assert_eq!(eval_condition(&occupied, &|_| Some(0)), Truth::False);
        assert_eq!(eval_condition(&empty, &|_| Some(0)), Truth::True);

        // Opcode 4 (>): cnv.exp.01.ziost.world.battle_of_xeno_district.captain_kurdest
        // node 142 (count_heating_rigs > 1) vs sibling 143 (count_heating_rigs == 1).
        const RIGS: u64 = 6_043_230_008_988_336_398;
        let more_than_one = [
            1,
            1,
            CLASS_REF_SITH_SORCERER,
            1,
            11,
            CLASS_REF_SITH_WARRIOR,
            9,
            CLASS_REF_BOUNTY_HUNTER,
            9,
            CLASS_REF_SPY,
            9,
            RIGS,
            1,
            4,
            8,
            8,
            8,
        ];
        let exactly_one = [
            1,
            1,
            CLASS_REF_SITH_SORCERER,
            1,
            11,
            CLASS_REF_SITH_WARRIOR,
            9,
            CLASS_REF_BOUNTY_HUNTER,
            9,
            CLASS_REF_SPY,
            9,
            RIGS,
            1,
            11,
            8,
            8,
            8,
        ];
        let imp_rigs = |count: i64| {
            move |r: u64| {
                if r == RIGS {
                    Some(count)
                } else {
                    player_term(r, "sith_warrior", false)
                }
            }
        };
        assert_eq!(eval_condition(&more_than_one, &imp_rigs(2)), Truth::True);
        assert_eq!(eval_condition(&more_than_one, &imp_rigs(1)), Truth::False);
        assert_eq!(eval_condition(&exactly_one, &imp_rigs(1)), Truth::True);

        // Opcode 5 (>=): cnv.alliance.camp.companions.m1_4x nodes 211..=213
        // check warzone count against descending tiers 15, 10, and 5.
        const WZ_COUNT: u64 = 8_778_265_714_277_613_839;
        const TIER_2: u64 = 8_778_265_714_277_613_840;
        const TIER_3: u64 = 8_778_265_714_277_613_841;
        const TIER_4: u64 = 8_778_265_714_277_613_842;
        let tier4 = [1, 1, WZ_COUNT, TIER_4, 5, 8, 8];
        let tier3 = [1, 1, WZ_COUNT, TIER_3, 5, 8, 8];
        let tier2 = [1, 1, WZ_COUNT, TIER_2, 5, 8, 8];
        let wz = |n: i64| {
            move |r: u64| match r {
                WZ_COUNT => Some(n),
                TIER_2 => Some(5),
                TIER_3 => Some(10),
                TIER_4 => Some(15),
                _ => None,
            }
        };
        assert_eq!(eval_condition(&tier4, &wz(15)), Truth::True);
        assert_eq!(eval_condition(&tier4, &wz(14)), Truth::False);
        assert_eq!(eval_condition(&tier3, &wz(10)), Truth::True);
        assert_eq!(eval_condition(&tier2, &wz(4)), Truth::False);

        // Opcode 6 (<) paired with 5 (>=):
        // cnv.alliance.desperate_defiance.scene_09_rikan_machine nodes 114 and 205.
        const ANTAGONIZED: u64 = 5_866_933_058_673_443_162;
        const THRESHOLD: u64 = 5_866_933_058_673_443_163;
        let at_least = [1, 1, ANTAGONIZED, THRESHOLD, 5, 8, 8];
        let below = [1, 1, ANTAGONIZED, THRESHOLD, 6, 8, 8];
        let sahar = |n: i64| {
            move |r: u64| match r {
                ANTAGONIZED => Some(n),
                THRESHOLD => Some(3),
                _ => None,
            }
        };
        assert_eq!(eval_condition(&at_least, &sahar(3)), Truth::True);
        assert_eq!(eval_condition(&below, &sahar(3)), Truth::False);
        assert_eq!(eval_condition(&at_least, &sahar(2)), Truth::False);
        assert_eq!(eval_condition(&below, &sahar(2)), Truth::True);

        // Opcode 7 (<=) paired with 5 (>=):
        // cnv.event.bounty_hunting.shared.mission_terminals.bounty_delivery_terminal
        // nodes 22..=25 check investigation alignment around neutral (100).
        const ALIGN: u64 = 2_885_743_641_919_750_402;
        const DARK_2: u64 = 2_885_743_641_919_750_403; // 95
        const DARK_1: u64 = 2_885_743_641_919_750_404; // 98
        const LIGHT_1: u64 = 2_885_743_641_919_750_405; // 102
        const LIGHT_2: u64 = 2_885_743_641_919_750_406; // 105
        let light2 = [1, 1, ALIGN, LIGHT_2, 5, 8, 8];
        let light1 = [1, 1, ALIGN, LIGHT_1, 5, 8, 8];
        let dark2 = [1, 1, ALIGN, DARK_2, 7, 8, 8];
        let dark1 = [1, 1, ALIGN, DARK_1, 7, 8, 8];
        let inv = |score: i64| {
            move |r: u64| match r {
                ALIGN => Some(score),
                DARK_2 => Some(95),
                DARK_1 => Some(98),
                LIGHT_1 => Some(102),
                LIGHT_2 => Some(105),
                _ => None,
            }
        };
        assert_eq!(eval_condition(&dark2, &inv(95)), Truth::True);
        assert_eq!(eval_condition(&dark2, &inv(96)), Truth::False);
        assert_eq!(eval_condition(&dark1, &inv(98)), Truth::True);
        assert_eq!(eval_condition(&dark1, &inv(100)), Truth::False);
        assert_eq!(eval_condition(&light1, &inv(100)), Truth::False);
        assert_eq!(eval_condition(&light1, &inv(102)), Truth::True);
        assert_eq!(eval_condition(&light2, &inv(105)), Truth::True);

        // Opcode 10 (not): qst.alliance.alerts.companions.khem_val.khem_val_return
        // prerequisite requires mission_4 completed and neither Zash flag set.
        const ZASH_TRACKER: u64 = 1_596_048_078_733_115_737;
        const MISSION_4_DONE: u64 = 10_036_949_684_168_097_794;
        const ZASH_GLOBAL: u64 = 7_710_980_438_575_874_213;
        let khem_prereq = [ZASH_TRACKER, 10, MISSION_4_DONE, 8, ZASH_GLOBAL, 10, 8];
        let khem = |z1: i64, m4: i64, z2: i64| {
            move |r: u64| match r {
                ZASH_TRACKER => Some(z1),
                MISSION_4_DONE => Some(m4),
                ZASH_GLOBAL => Some(z2),
                _ => None,
            }
        };
        assert_eq!(eval_condition(&khem_prereq, &khem(0, 1, 0)), Truth::True);
        assert_eq!(eval_condition(&khem_prereq, &khem(1, 1, 0)), Truth::False);
        assert_eq!(eval_condition(&khem_prereq, &khem(0, 1, 1)), Truth::False);
        assert_eq!(eval_condition(&khem_prereq, &khem(0, 0, 0)), Truth::False);
    }

    #[test]
    fn condition_references_skips_numeric_literal_after_opcode_16() {
        const VAR: u64 = 0xa9cb_998f_eba9_00cd;
        const LARGE_LITERAL: u64 = 50_000;
        let stream = [VAR, 16, LARGE_LITERAL, 5];
        let refs: Vec<u64> = condition_references(&stream).collect();
        assert_eq!(refs, vec![VAR]);

        // A condition comparing two literals via opcode 16 does not count as
        // decided by a quest variable even when the literal exceeds 0xfff.
        let literal_only = Node {
            condition: vec![16, LARGE_LITERAL, 16, LARGE_LITERAL, 11],
            ..Node::default()
        };
        assert!(!decided_by_choice(&literal_only, &|_| Some(1)));
    }

    #[test]
    fn a_saved_choice_picks_between_starts_that_share_their_quests() {
        const VAR_CD: u64 = 0xa9cb_998f_eba9_00cd;
        const VAR_CE: u64 = 0xa9cb_998f_eba9_00ce;
        let quest = 0xe000_a9cb_998f_eba9;
        let at = vec![QuestCondition {
            quest,
            flag: None,
            steps: vec![5],
        }];
        let start = |id: i64, var: u64| Node {
            id,
            next: vec![id * 10],
            quests: at.clone(),
            condition: vec![1, 1, CLASS_REF_JEDI_KNIGHT, 1, 11, var, 1, 11, 8, 8, 8],
            ..Node::default()
        };
        // Node 9 sets 0xce, as Ranna's node 340 does; 0xcd only the server sets.
        let setter = Node {
            id: 9,
            action: Some((quest, vec![VAR_CE, 1, 11])),
            ..Node::default()
        };
        let c = Conversation {
            nodes: vec![start(68, VAR_CD), start(67, VAR_CE), setter],
            root: vec![68, 67],
            ..Conversation::default()
        };
        let states = |q: u64| (q == quest).then(|| vec![5]);
        let pick = |saved: &[(u64, i64)]| {
            let saved = saved.to_vec();
            c.start_with(&states, &move |r| {
                player_term(r, "jedi_knight", false)
                    .or_else(|| saved.iter().find(|(v, _)| *v == r).map(|(_, n)| *n))
            })
            .map(|n| n.id)
        };
        // Nothing saved: 0xce, which this conversation sets, reads 0, so
        // #67 is out and #68 (resting on the server's 0xcd) plays.
        assert_eq!(pick(&[]), Some(68));
        assert_eq!(pick(&[(VAR_CD, 1)]), Some(68));
        // The choice that set 0xce was made: #67 wins though #68 comes first.
        assert_eq!(pick(&[(VAR_CE, 1)]), Some(67));
        // Without the player's terms everything rests on unknowns: root order.
        assert_eq!(c.start(&states).map(|n| n.id), Some(68));
    }

    #[test]
    fn a_saved_choice_picks_the_game_branch_and_leaves_the_wheel_in_order() {
        const VAR_CD: u64 = 0xa9cb_998f_eba9_00cd;
        const VAR_CE: u64 = 0xa9cb_998f_eba9_00ce;
        // T7's node 17 leads to 24 (pilgrims killed) or 18 (dealt peacefully).
        let branch = |id: i64, var: u64| Node {
            id,
            speaker: Some(7),
            line: Some((String::new(), id as u64)),
            condition: vec![1, 1, 1, var, 1, 11, 8, 8, 8],
            ..Node::default()
        };
        let (killed, peaceful) = (branch(24, VAR_CD), branch(18, VAR_CE));
        let c = Conversation::default();
        let ids = |v: Vec<&Node>| v.iter().map(|n| n.id).collect::<Vec<_>>();
        let saved = |r: u64| (r == VAR_CE).then_some(1);
        let nothing = |_: u64| None;
        // Nothing saved: both rest on unknowns and keep their order.
        assert_eq!(
            ids(c.weigh_branches(vec![&killed, &peaceful], &nothing, false)),
            [24, 18]
        );
        // The peaceful choice saved: its branch goes first.
        assert_eq!(
            ids(c.weigh_branches(vec![&killed, &peaceful], &saved, false)),
            [18, 24]
        );
        // A branch the saved state rules out is dropped.
        let none_killed = |r: u64| (r == VAR_CD).then_some(0);
        assert_eq!(
            ids(c.weigh_branches(vec![&killed, &peaceful], &none_killed, false)),
            [18]
        );
        // The player's replies keep their wheel order.
        assert_eq!(
            ids(c.weigh_branches(vec![&killed, &peaceful], &saved, true)),
            [24, 18]
        );
    }

    #[test]
    fn matches_faction_and_weapon_type_conditions() {
        let rep_tl = Timeline {
            logic: "and".into(),
            conditions: vec![TrackCondition {
                kind: "Is Faction".into(),
                arg: "republic".into(),
            }],
            keyframes: vec![],
        };
        assert!(rep_tl.matches("jedi_knight", false));
        assert!(!rep_tl.matches("sith_warrior", false));

        let melee_tl = Timeline {
            logic: "and".into(),
            conditions: vec![TrackCondition {
                kind: "Is Weapon Type".into(),
                arg: "melee".into(),
            }],
            keyframes: vec![],
        };
        assert!(melee_tl.matches("sith_warrior", false));
        assert!(!melee_tl.matches("trooper", false));
        assert!(melee_tl.matches_with_weapon("trooper", false, Some(true)));
    }

    #[test]
    fn camera_actions_ignore_non_camera_mark_names_and_clamp_negative_times() {
        assert!(!looks_like_camera_mark_name("po_180"));
        assert!(!looks_like_camera_mark_name("hyperspace_2"));
        assert!(!looks_like_camera_mark_name("po_sit_3"));
        assert!(!looks_like_camera_mark_name("shake_light_50"));
        assert!(looks_like_camera_mark_name("CAM9"));
        assert!(looks_like_camera_mark_name("AUTO3"));

        let kf = Value::Object(vec![f(KEYFRAME_TIME, Value::Float(-1.25))]);
        let track = Value::Object(vec![f(TRACK_KEYFRAMES, Value::List(vec![kf]))]);
        let (tls, _) = parse_timelines(Some(&Value::List(vec![track])));
        assert_eq!(tls[0].keyframes[0].time, 0.0);
    }

    #[test]
    fn decodes_conversation_type_force_reward_and_transactions() {
        let light_node = Value::Object(vec![
            f(NODE_ID, Value::Int(1)),
            f(NEXT, Value::List(vec![])),
            f(FORCE_REWARD, Value::Enum(2)),
        ]);
        let dark_tx_node = Value::Object(vec![
            f(NODE_ID, Value::Int(2)),
            f(NEXT, Value::List(vec![])),
            f(FORCE_REWARD, Value::Enum(3)),
            f(
                TRANSACTION_COST,
                Value::Object(vec![
                    f(TRANSACTION_CREDITS, Value::Int(6750)),
                    f(
                        TRANSACTION_ITEMS,
                        Value::Map(vec![(Value::Ref(0xe000_0000_0000_0010), Value::Int(50))]),
                    ),
                ]),
            ),
            f(
                TRANSACTION_REWARD,
                Value::Object(vec![f(
                    TRANSACTION_INFLUENCE,
                    Value::Map(vec![(Value::Ref(0xe000_0000_0000_0020), Value::Int(3500))]),
                )]),
            ),
        ]);
        let fields = Fields {
            class: 0,
            header_ids: vec![],
            fields: vec![
                f(CONVERSATION_TYPE, Value::Enum(3)),
                f(
                    NODES,
                    Value::Map(vec![
                        (Value::Int(1), light_node),
                        (Value::Int(2), dark_tx_node),
                    ]),
                ),
            ],
        };
        let cnv = read(&fields).expect("conversation");
        assert_eq!(cnv.cnv_type, ConversationType::Kotor);
        let n1 = cnv.node(1).unwrap();
        assert_eq!(n1.force_reward, ForceReward::LightSide);
        assert!(!n1.has_transaction());
        let n2 = cnv.node(2).unwrap();
        assert_eq!(n2.force_reward, ForceReward::DarkSide);
        assert!(n2.has_transaction());
        let cost = n2.transaction_cost.as_ref().unwrap();
        assert_eq!(cost.credits, 6750);
        assert_eq!(cost.items, vec![(0xe000_0000_0000_0010, 50)]);
        let reward = n2.transaction_reward.as_ref().unwrap();
        assert_eq!(reward.influence, vec![(0xe000_0000_0000_0020, 3500)]);
    }

    #[test]
    fn reads_node_hydra_hooks_and_slash_commands() {
        let mut node_fields = match node_value(10, &[], 100) {
            Value::Object(f) => f,
            _ => unreachable!(),
        };
        node_fields.push(f(
            NODE_HYDRA_HOOKS,
            Value::List(vec![
                Value::Object(vec![
                    f(NODE_HYDRA_HOOK_HYDRA, Value::Ref(0xe000_0000_0000_1111)),
                    f(NODE_HYDRA_HOOK_HOOK, Value::Str("go_defeat_vokk".into())),
                    f(NODE_HYDRA_HOOK_IS_QUEST_ACTION, Value::Bool(true)),
                    f(NODE_HYDRA_HOOK_FIRE_IMMEDIATELY, Value::Bool(true)),
                ]),
                Value::Object(vec![
                    f(NODE_HYDRA_HOOK_HYDRA, Value::Ref(0xe000_0000_0000_2222)),
                    f(NODE_HYDRA_HOOK_HOOK, Value::Str("chose_dest_Cor".into())),
                ]),
            ]),
        ));
        node_fields.push(f(SLASH_COMMAND_NAME, Value::Str("Travel_Instance".into())));
        node_fields.push(f(
            SLASH_COMMAND_ARGUMENT,
            Value::Str("4611686019047870293".into()),
        ));
        let fields = Fields {
            class: 25,
            header_ids: vec![],
            fields: vec![f(
                NODES,
                Value::Map(vec![(Value::Int(10), Value::Object(node_fields))]),
            )],
        };
        let cnv = read(&fields).expect("conversation");
        let n = cnv.node(10).unwrap();
        assert_eq!(
            n.hydra_hooks,
            vec![
                HydraHook {
                    hydra: 0xe000_0000_0000_1111,
                    hook: "go_defeat_vokk".into(),
                    is_quest_action: true,
                    fire_immediately: true,
                },
                HydraHook {
                    hydra: 0xe000_0000_0000_2222,
                    hook: "chose_dest_Cor".into(),
                    is_quest_action: false,
                    fire_immediately: false,
                },
            ]
        );
        assert_eq!(
            n.slash_command,
            Some(("Travel_Instance".into(), "4611686019047870293".into()))
        );
    }
}
