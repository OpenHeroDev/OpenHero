//! The models that placeable spawners put into an area.
//!
//! An area's room files place the fixed scenery. Lockers, terminals, tables,
//! doors and other usable objects are not in those files. A placeable
//! spawner (`.spn_p`) stands in the room instead, and the `plc.` record it
//! spawns names the model in its `plcModel` field. That field holds one of
//! two things. It is either the path of a `.gr2` model, or the name of a
//! `dyn.` record. A `dyn.` record lists several visuals, each with its own
//! offset, turn, scale and the states it shows in. The placeable starts in
//! the state its `plcdynStartState` field names, so only the visuals of that
//! state are drawn. A visual that is a character specification instead of a
//! model is posed first ([`rigs`]).

pub mod glow;
pub mod rigs;
pub mod rules;

use std::collections::HashMap;
use std::sync::Arc;

use fmt_swtor::gom::fields::{Fields, Value};
use fmt_swtor::gom::known::{PathTraversalStyle, PatrolPathRecord};
use fmt_swtor::gr2;
use fmt_swtor::math::{Quat, Transform, V3};

use swtor_world::areas::{Placed, read_model};
use swtor_world::catalog::{
    PrototypeSource, SPAWNER_ROWS, as_text, field, object_field, rows, spawned_records_from,
    spawner_fields_from,
};
use swtor_world::platforms::{PlatformPath, Round, Stop};
use swtor_world::spawners::{GR2_TO_METRES, Spawner, SpawnerKind, placement_turn};

/// Field ids of `plc.` and `dyn.` records, named as the field census names
/// them.
const PLC_MODEL: u64 = 0x4000_0000_28cf_6280;
/// What a placeable is to whoever finds a way past it: none, a door or a
/// platform (`plcPathfindingBehavior`).
const PLC_PATHFINDING_BEHAVIOR: u64 = 0x4000_0007_10d3_bd72;
const PATHFINDING_PLATFORM: i64 = 3;
const PLC_ALWAYS_VISIBLE: u64 = 0x4000_001c_cb27_1b90;
const PLC_DESPAWN_ON_USE: u64 = 0x4000_0000_dda7_d057;
const PLC_DESPAWN_TIME: u64 = 0x4000_0006_b0e1_a6e5;
const PLC_DISABLE_ON_USE: u64 = 0x4000_0003_9378_fe72;
const PLC_DISABLE_FOR_TIME: u64 = 0x4000_0003_de4e_6751;
const PLC_DISABLE_TIME: u64 = 0x4000_0006_b0e1_a6e4;
const PLC_START_STATE: u64 = 0x4000_0004_ac42_18f0;
const PLC_DISTURBED_STATE: u64 = 0x4000_000a_72fe_543f;
const PLC_END_STATE: u64 = 0x4000_0004_ac42_18f1;
const DYN_OBJECT_LIST: u64 = 0x4000_0004_950f_607a;
const DYN_VISUAL: u64 = 0x4000_0004_961d_7511;
const DYN_POSITION: u64 = 0x4000_0004_950f_6075;
const DYN_ROTATION: u64 = 0x4000_0004_950f_6076;
const DYN_SCALE: u64 = 0x4000_0004_950f_6077;
const DYN_OBJECT_STATES: u64 = 0x4000_0043_b5e2_c372;
const DYN_STATE_NAMES: u64 = 0x4000_0004_950f_607c;
const DYN_USABLE_STATES: u64 = 0x4000_0041_1e8c_7680;
const DYN_SCANNABLE_STATES: u64 = 0x4000_0041_1e8c_7681;
const DYN_STATE_TO_DOOR_ENUM: u64 = 0x4000_000d_15e1_ff74;
/// Whether one row of a `dyn.` record stops who walks into it
/// (`dynIsCollidable`).
const DYN_COLLIDABLE: u64 = 0x4000_0043_e13c_7b10;
const PLC_INTERACT_ABILITY: u64 = 0x4000_000a_1d6b_4924;
const PLC_LOOT_ABILITY: u64 = 0x4000_000a_2d7b_8777;
const PLC_LOOT_PACKAGE: u64 = 0x4000_0009_ae2f_555b;
const PLC_LOOT_LEVEL: u64 = 0x4000_0005_8368_38f1;
const PLC_CATEGORY: u64 = 0x4000_0011_81e3_0207;
const PLC_LOCALIZED_NAME: u64 = 0x4000_0013_a787_ee87;
const PLC_STR_ID: u64 = 0x4000_0011_5ce8_7488;
/// The placeable's kind as its designers name it (`DYN - Destroyable`).
const PLC_KIND_NAME: u64 = 0x4000_0000_28cf_666b;
/// An ability's casting time in seconds (`abl.` records).
const ABL_CASTING_TIME: u64 = 0x4000_0000_3d2e_4219;

/// The kind of thing one row of a `dyn.` record places (`dynObjectType`).
/// A row of kind 5 is a lamp.
const DYN_OBJECT_TYPE: u64 = 0x4000_004f_50a8_8a39;
const DYN_TYPE_LAMP: i64 = 5;
/// A `dyn.` row's own settings, one map each for text, whole numbers,
/// fractional numbers, vectors and switches, keyed by a 64-bit hash of the
/// setting's name.
const DYN_SETTING_MAPS: [u64; 5] = [
    0x4000_004f_5398_3018,
    0x4000_004f_5398_3019,
    0x4000_004f_5398_301a,
    0x4000_004f_5398_301b,
    0x4000_004f_5398_301c,
];
/// The names of the lamp settings a `dyn.` row can carry, by their 64-bit
/// key. These names come from a third-party viewer's table. The keys of
/// `Color`, `Intensity`, `LightType`, `RampMap`, `IlluminationMap`,
/// `Falloff`, `Range`, `ShadowAngle` and `CastsShadows` are confirmed by the
/// values real records store under them; the rest are not yet seen in a
/// record.
pub const DYN_LAMP_SETTINGS: [(u64, &str); 16] = [
    (0xf78b_67e7_f7b4_d3d8, "Color"),
    (0x581e_3786_d471_6085, "Falloff"),
    (0x41e5_f2a6_9692_d2e0, "IlluminationMap"),
    (0x2416_2e1b_e145_4a8a, "Intensity"),
    (0x5a80_d9cb_2ed7_2417, "LightType"),
    (0x3eb3_0e51_0b51_0b85, "RampMap"),
    (0x2646_a083_87fd_7b12, "Range"),
    (0xc339_5b7e_0beb_7dab, "SourceOffset"),
    (0x7d78_afaa_4087_c3df, "RestrictToRoom"),
    (0xe143_b4cc_8abc_86cf, "DoGranny"),
    (0x7ca7_97f4_44fd_98dc, "DoHeightmaps"),
    (0x4381_9e6d_90f1_d923, "DoSpeedTree"),
    (0x0f84_1da1_e861_59d8, "DoCharacters"),
    (0x8bb5_063d_0bfb_c703, "DoWater"),
    (0x064e_f95d_22b7_1294, "CastsShadows"),
    (0x303d_b731_a917_8d0c, "ShadowAngle"),
];

/// Interaction metadata decoded from a `plc.` prototype and its spawner.
#[derive(Debug, Clone, PartialEq)]
pub struct PlaceableInfo {
    pub record: String,
    /// The spawner that places it and that spawner's encounter
    /// ([`spawner_names`]). Missions show and hide a placeable by these names.
    pub spawned_by: Vec<String>,
    pub position: [f32; 3],
    pub is_dynamic: bool,
    pub is_door: bool,
    pub category: Option<i64>,
    pub has_interact_ability: bool,
    pub string_id: Option<i64>,
    /// How long using it takes: its interact ability's casting time
    /// (`abl.placeables.destroy.attack_set_1`: 1 s), the bar the player
    /// fills. `None` with no ability or an instant one.
    pub use_ms: Option<u64>,
    /// Using it destroys it (`DYN - Destroyable`, or an
    /// `abl.placeables.destroy.*` ability): a mission's "destroy" task
    /// counts it, and it goes to its destroyed state.
    pub destroys: bool,
    /// The interact ability's record name (`plcAbilitySpecOnUse`), such as
    /// `abl.placeables.ship.shipenter` on a spaceport's door to the
    /// player's ship. Its effect scripts are what the player's body plays
    /// while using it (`abl.placeables.rewire.rewire_disable_low`: a
    /// looping tool clip).
    pub use_ability: Option<String>,
    /// The interact ability's id, next to [`Self::use_ability`].
    pub use_ability_id: Option<u64>,
    /// The hydra script the placeable runs, read: the one its spawner gives it
    /// (`spnHydraScript`) when that answers the player, else its record's own
    /// (`plcHydraScript`). Placeables that share a script share one copy.
    pub script: Option<Arc<crate::hydra::Script>>,
    /// The elevator package the placeable belongs to (`wnkPackageID`): an
    /// elevator panel's floors ([`swtor_world::elevators`]).
    pub elevator_package: Option<i64>,
}

/// The category of flags, ground markers and invisible aiming points. That it
/// means "decoration" is read off the records that carry it, not off a table.
const DECORATION_CATEGORY: i64 = 1;

impl PlaceableInfo {
    /// Whether the record gives the player nothing to use: it is in the
    /// decorations' category and has no ability and no script.
    pub fn is_decoration(&self) -> bool {
        self.category == Some(DECORATION_CATEGORY)
            && !self.has_interact_ability
            && self.script.is_none()
            && self.elevator_package.is_none()
            && !self.is_door
            && !self.destroys
            && self.gathering_skill().is_none()
    }

    /// Returns the gathering crew skill when this placeable is a world
    /// gathering node (`plc.gathering.*`, Scavenging, Archaeology,
    /// Bioanalysis, or Slicing).
    pub fn gathering_skill(&self) -> Option<crate::crafting::CrewSkill> {
        gathering_skill_of(&self.record, self.use_ability.as_deref())
    }
}

/// Identifies the gathering [`crate::crafting::CrewSkill`] for a placeable
/// record and optional interact ability.
pub fn gathering_skill_of(
    record_name: &str,
    use_ability: Option<&str>,
) -> Option<crate::crafting::CrewSkill> {
    let lower = record_name.to_ascii_lowercase();
    if is_door_record(&lower)
        || lower.contains("vendor")
        || lower.contains("trainer")
        || lower.contains("merchant")
    {
        return None;
    }
    let ability_lower = use_ability.map(str::to_ascii_lowercase).unwrap_or_default();
    let is_gathering_prefix = lower.starts_with("plc.gathering.")
        || lower.contains(".gathering.")
        || ability_lower.contains(".gathering.");

    let matches_skill = |needle: &str| lower.contains(needle) || ability_lower.contains(needle);

    if matches_skill("scavenging") || (is_gathering_prefix && matches_skill("scavenge")) {
        Some(crate::crafting::CrewSkill::Scavenging)
    } else if matches_skill("archaeology")
        || matches_skill("archeology")
        || (is_gathering_prefix && matches_skill("crystal"))
    {
        Some(crate::crafting::CrewSkill::Archaeology)
    } else if matches_skill("bioanalysis") || (is_gathering_prefix && matches_skill("bio")) {
        Some(crate::crafting::CrewSkill::Bioanalysis)
    } else if matches_skill("slicing") || (is_gathering_prefix && matches_skill("slice")) {
        Some(crate::crafting::CrewSkill::Slicing)
    } else {
        None
    }
}

/// Selects `count` grade-matched crafting material items from `items` for
/// `skill` and `grade` (`1..=11`) using a deterministic `seed`.
pub fn harvest_materials_for_grade(
    items: &crate::item_catalog::ItemCatalog,
    skill: crate::crafting::CrewSkill,
    grade: u8,
    count: u32,
    seed: u64,
) -> Vec<&crate::item_catalog::ItemCatalogEntry> {
    let (min_lvl, max_lvl) = crate::crafting::item_level_range_for_grade(grade);
    let skill_tag = skill.as_str();
    let mut matched = Vec::new();
    let mut fallback = Vec::new();

    for entry in &items.entries {
        if entry.category != Some(crate::item_catalog::ItemCategory::CraftingMat) {
            continue;
        }
        if entry.level < min_lvl || entry.level > max_lvl {
            continue;
        }
        fallback.push(entry);
        if entry.fqn.to_ascii_lowercase().contains(skill_tag) {
            matched.push(entry);
        }
    }

    let pool = if !matched.is_empty() {
        matched
    } else {
        fallback
    };
    if pool.is_empty() || count == 0 {
        return Vec::new();
    }

    let mut state = if seed == 0 {
        0x9e37_79b9_7f4a_7c15
    } else {
        seed
    };
    let mut out = Vec::with_capacity(count as usize);
    for _ in 0..count {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        let idx = (state as usize) % pool.len();
        out.push(pool[idx]);
    }
    out
}

/// Default harvest channel duration in milliseconds for gathering nodes
/// whose `plc.` ability has no explicit casting time.
pub const DEFAULT_GATHER_CHANNEL_MS: u64 = 2_000;

/// Returns true when a placeable record name refers to a door, gate, or airlock.
pub fn is_door_record(record_name: &str) -> bool {
    let lower = record_name.to_ascii_lowercase();
    (lower.contains("door") || lower.contains("gate") || lower.contains("airlock"))
        && !is_switch_record(&lower)
}

/// Returns true when a placeable record is the control that works something
/// else: a panel, console, button or lever (`…cache_door_panel`). Its name
/// often holds the name of the door it opens, which comes first: a
/// `control_room_door` is a door.
pub fn is_switch_record(record_name: &str) -> bool {
    const SWITCHES: [&str; 11] = [
        "panel",
        "control",
        "controls",
        "controller",
        "ctrl",
        "console",
        "terminal",
        "button",
        "switch",
        "lever",
        "keypad",
    ];
    let lower = record_name.to_ascii_lowercase();
    let own = lower.rsplit('.').next().unwrap_or(&lower);
    let words: Vec<&str> = own.split('_').collect();
    let Some(at) = words.iter().rposition(|w| SWITCHES.contains(w)) else {
        return false;
    };
    let after = &words[at + 1..];
    after.first() != Some(&"room")
        && !after
            .iter()
            .any(|w| w.contains("door") || w.contains("gate") || w.contains("airlock"))
}

/// Returns true when a placeable record name refers to an energy barrier or forcefield.
pub fn is_barrier_record(record_name: &str) -> bool {
    let lower = record_name.to_ascii_lowercase();
    (lower.contains("barrier")
        || lower.contains("forcefield")
        || lower.contains("phase_wall")
        || lower.contains("story_gate")
        || lower.contains("lasergate"))
        && !is_switch_record(&lower)
}

/// Returns true when a `plc.` prototype carries loot container fields
/// (`plcAbilitySpecOnLoot`, `plcdynLootPackage`, or `plcdynLootLevel`).
pub fn has_loot_data(source: &dyn PrototypeSource, record_name: &str) -> bool {
    let Ok(fields) = source.fields_by_name(record_name) else {
        return false;
    };
    field(&fields, PLC_LOOT_ABILITY).is_some()
        || field(&fields, PLC_LOOT_PACKAGE).is_some()
        || field(&fields, PLC_LOOT_LEVEL).is_some()
}

/// The names a mission can show or hide what `spawner` places by: the spawner's
/// own record and the record of its encounter.
pub fn spawner_names(spawner: &Spawner) -> Vec<String> {
    let mut names = vec![spawner.fqn.clone()];
    if let Some(encounter) = &spawner.encounter
        && encounter.fqn != spawner.fqn
    {
        names.push(encounter.fqn.clone());
    }
    names
}

/// Whether a script has an event that the player starts at its object: using
/// it, looting it or picking an elevator floor.
fn answers_the_player(script: &crate::hydra::Script) -> bool {
    ["On Use", "On Party Gathered", "On Loot"]
        .iter()
        .any(|event| script.event_named(event).is_some())
        || script
            .events
            .iter()
            .any(|e| swtor_world::elevators::floor_of_event(&e.name).is_some())
}

/// Extracts interactive placeable metadata from area spawners and `plc.` GOM
/// prototypes (doors, barriers, terminals, consoles, loot chests, mission objects).
pub fn placeable_infos(source: &dyn PrototypeSource, spawners: &[Spawner]) -> Vec<PlaceableInfo> {
    let mut out = Vec::new();
    let mut scripts: HashMap<u64, Option<Arc<crate::hydra::Script>>> = HashMap::new();
    for spawner in spawners.iter().filter(|s| s.kind == SpawnerKind::Placeable) {
        let Ok(records) = spawned_records_from(source, spawner) else {
            continue;
        };
        let Some((rec_name, fields)) = records.first() else {
            continue;
        };
        let model = field(fields, PLC_MODEL).and_then(as_text).unwrap_or("");
        let is_dynamic = model.starts_with("dyn.");
        let is_door = is_door_record(rec_name);
        let is_barrier = is_barrier_record(rec_name);
        let category = field(fields, PLC_CATEGORY).and_then(|v| match v {
            Value::Int(n) | Value::Enum(n) => Some(*n),
            _ => None,
        });
        let has_interact_ability = field(fields, PLC_INTERACT_ABILITY).is_some();
        let has_loot_ability = field(fields, PLC_LOOT_ABILITY).is_some();
        let has_loot_package =
            field(fields, PLC_LOOT_PACKAGE).is_some() || field(fields, PLC_LOOT_LEVEL).is_some();
        let ability_id =
            match field(fields, PLC_INTERACT_ABILITY).or_else(|| field(fields, PLC_LOOT_ABILITY)) {
                Some(Value::Ref(id)) => Some(*id),
                _ => None,
            };
        let ability = ability_id.and_then(|id| source.fields_and_name_by_id(id).ok());
        let use_ms = ability
            .as_ref()
            .and_then(|(_, f)| match field(f, ABL_CASTING_TIME) {
                Some(Value::Float(s)) if *s > 0.0 => Some((*s * 1000.0).round() as u64),
                _ => None,
            });
        let destroys = ability
            .as_ref()
            .is_some_and(|(name, _)| name.starts_with("abl.placeables.destroy"))
            || field(fields, PLC_KIND_NAME)
                .and_then(as_text)
                .is_some_and(|k| k.to_ascii_lowercase().contains("destroy"));
        let use_ability = ability.as_ref().map(|(name, _)| name.clone());
        let mut read_script = |id: u64| {
            scripts
                .entry(id)
                .or_insert_with(|| {
                    let (name, fields) = source.fields_and_name_by_id(id).ok()?;
                    Some(Arc::new(crate::hydra::read(&name, &fields.fields)))
                })
                .clone()
        };
        // A spawner's script belongs to this one place and stands in for the
        // record's own, as a door record made for Voss gets the script of the
        // bunker on Belsavis where that planet places it.
        let given = swtor_world::catalog::spawner_script_from(source, spawner)
            .and_then(&mut read_script)
            .filter(|script| answers_the_player(script));
        let has_given_script = given.is_some();
        let script = match field(fields, swtor_world::catalog::PLACEABLE_PROGRAM) {
            _ if has_given_script => given,
            Some(Value::Ref(id)) => read_script(*id),
            _ => None,
        };
        let has_on_loot = script
            .as_ref()
            .is_some_and(|s| s.event_named("On Loot").is_some());
        let string_id = field(fields, PLC_LOCALIZED_NAME).and_then(|v| {
            let Value::Map(entries) = v else {
                return None;
            };
            entries.iter().find_map(|(_, entry)| {
                let Value::Object(sub) = entry else {
                    return None;
                };
                sub.iter().find_map(|f| {
                    if f.id == PLC_STR_ID {
                        match f.value {
                            Value::Int(id) => Some(id),
                            _ => None,
                        }
                    } else {
                        None
                    }
                })
            })
        });
        let gathering_skill = gathering_skill_of(rec_name, use_ability.as_deref());
        let use_ms = use_ms.or_else(|| gathering_skill.map(|_| DEFAULT_GATHER_CHANNEL_MS));
        let elevator_package = swtor_world::elevators::package_of(fields);
        if has_interact_ability
            || has_loot_ability
            || has_loot_package
            || has_on_loot
            || has_given_script
            || is_door
            || is_barrier
            || category.is_some()
            || elevator_package.is_some()
            || gathering_skill.is_some()
        {
            out.push(PlaceableInfo {
                record: rec_name.clone(),
                spawned_by: spawner_names(spawner),
                position: spawner.position,
                is_dynamic,
                is_door: is_door || is_barrier,
                category,
                has_interact_ability: has_interact_ability || has_loot_ability,
                string_id,
                use_ms,
                destroys,
                use_ability,
                use_ability_id: ability_id.filter(|_| ability.is_some()),
                script,
                elevator_package,
            });
        }
    }
    out
}

/// The room name that placeable models carry in [`Placed::room`]. They
/// belong to no room file.
pub const PLACEABLE_ROOM: &str = "placeables";

/// The room name of a placeable that moves around a looping path
/// ([`placeable_loops`]): it is drawn where the path has it, and walking
/// never collides with it.
pub const MOVING_PLACEABLE_ROOM: &str = "placeables_moving";

/// A spawn row's path names (`pth.` names of the area's `area.dat` paths).
const SPAWN_ROW_PATHS: u64 = 0x4000_0002_aa61_0b70;

/// A closed path a placeable travels: each point's place (metres, Bevy
/// space) and turn (degrees, (pitch, yaw, roll) as a placement stores it).
#[derive(Debug, Clone, PartialEq)]
pub struct PathLoop {
    pub points: Vec<([f32; 3], [f32; 3])>,
}

/// Placeable spawners whose spawn row names a closed (`circular`) path of
/// the area, with that path: where each spawner stands (metres), and the
/// loop. Tython's Jedi Temple holocrons are such placeables
/// (`plc.location.tython.elevator.elev_poi04_jedi_temple_*`): the big one
/// hovers over its pedestal and two small ones circle it, while their
/// spawners stand inside the pedestal. A lift's path is open
/// ([`placeable_platforms`]).
pub fn placeable_loops(
    source: &dyn PrototypeSource,
    spawners: &[Spawner],
    paths: &[fmt_swtor::area::Path],
) -> Vec<([f32; 3], PathLoop)> {
    let by_name = paths_by_name(paths, true);
    if by_name.is_empty() {
        return vec![];
    }
    let mut out = vec![];
    for spawner in spawners.iter().filter(|s| s.kind == SpawnerKind::Placeable) {
        let path = spawner_path(source, spawner, &by_name);
        if let Some(path) = path {
            out.push((
                spawner.position,
                PathLoop {
                    points: path
                        .points
                        .iter()
                        .map(|pt| {
                            (
                                pt.position.map(|x| x * GR2_TO_METRES),
                                pt.rotation.map(f32::to_degrees),
                            )
                        })
                        .collect(),
                },
            ));
        }
    }
    out
}

/// An area's closed or open paths by name. Several paths can share a name.
/// One without a name is left out: a spawner whose path name is blank stands
/// where it is placed.
fn paths_by_name(
    paths: &[fmt_swtor::area::Path],
    circular: bool,
) -> HashMap<String, Vec<&fmt_swtor::area::Path>> {
    let mut out: HashMap<String, Vec<&fmt_swtor::area::Path>> = HashMap::new();
    for path in paths {
        if path.circular == circular && path.points.len() >= 2 && !path.fqn.is_empty() {
            out.entry(path.fqn.to_ascii_lowercase())
                .or_default()
                .push(path);
        }
    }
    out
}

/// The path a spawner's rows name, of those in `by_name`: the one that comes
/// nearest to the spawner where several share the name.
fn spawner_path<'a>(
    source: &dyn PrototypeSource,
    spawner: &Spawner,
    by_name: &HashMap<String, Vec<&'a fmt_swtor::area::Path>>,
) -> Option<&'a fmt_swtor::area::Path> {
    let fields = spawner_fields_from(source, spawner).ok()?;
    let list = field(&fields, SPAWNER_ROWS)?;
    let named = rows(list).into_iter().find_map(|row| {
        let names = object_field(row, SPAWN_ROW_PATHS)?;
        rows(names)
            .into_iter()
            .filter_map(as_text)
            .find_map(|name| by_name.get(&name.to_ascii_lowercase()))
    })?;
    let from = V3::from_array(spawner.position);
    let away = |path: &fmt_swtor::area::Path| {
        path.points
            .iter()
            .map(|pt| (V3::from_array(pt.position) * GR2_TO_METRES - from).length())
            .fold(f32::INFINITY, f32::min)
    };
    named
        .iter()
        .copied()
        .min_by(|a, b| away(a).total_cmp(&away(b)))
}

/// The room name of a lift or moving platform's models
/// ([`placeable_platforms`]). The fixed collision leaves them out; the ones
/// that can be stood on are added to it as moving
/// (`swtor_world::collision::Collision::add_platform`).
pub const PLATFORM_PLACEABLE_ROOM: &str = "placeables_platform";

/// A placeable that travels an open path: a lift.
#[derive(Debug, Clone, PartialEq)]
pub struct Platform {
    /// Where its spawner stands, in metres, and its turn.
    pub spawner: Transform,
    /// Whether its record says it is one to stand on
    /// (`plcPathfindingBehavior` is Platform).
    pub to_stand_on: bool,
    pub path: Arc<PlatformPath>,
}

/// Placeable spawners whose spawn row names an open path of the area that is
/// travelled back and forth or as a circuit. Each point gives how long the
/// platform waits there (`holdtime`, seconds) and how fast it leaves
/// (`speed`, area units a second). A path whose record cannot be read, or
/// gives no style, goes back and forth. [verify] A path travelled one way or
/// at random leaves its placeable where it stands: what it does at the end
/// is not known.
pub fn placeable_platforms(
    source: &dyn PrototypeSource,
    spawners: &[Spawner],
    paths: &[fmt_swtor::area::Path],
) -> Vec<Platform> {
    let by_name = paths_by_name(paths, false);
    if by_name.is_empty() {
        return vec![];
    }
    let mut out = vec![];
    for spawner in spawners.iter().filter(|s| s.kind == SpawnerKind::Placeable) {
        let Some(path) = spawner_path(source, spawner, &by_name) else {
            continue;
        };
        let style = source
            .fields_by_name(&path.fqn.to_ascii_lowercase())
            .ok()
            .and_then(|f| PatrolPathRecord::from_fields(&f).traversal_style)
            .map_or(PathTraversalStyle::Patrol, PathTraversalStyle::from_enum);
        let round = match style {
            PathTraversalStyle::Patrol => Round::BackAndForth,
            PathTraversalStyle::Circuit => Round::Circuit,
            _ => continue,
        };
        let stops: Vec<Stop> = path
            .points
            .iter()
            .map(|pt| Stop {
                at: Transform::new(
                    V3::from_array(pt.position.map(|x| x * GR2_TO_METRES)),
                    placement_turn(pt.rotation.map(f32::to_degrees)),
                ),
                hold_secs: pt.hold_time_secs().unwrap_or(0.0),
                speed: pt
                    .speed()
                    .map_or(swtor_world::platforms::DEFAULT_SPEED, |s| s * GR2_TO_METRES),
            })
            .collect();
        let Some(path) = PlatformPath::new(&stops, round) else {
            continue;
        };
        let to_stand_on = spawned_records_from(source, spawner)
            .ok()
            .and_then(|records| records.into_iter().next())
            .is_some_and(|(_, record)| {
                matches!(
                    field(&record, PLC_PATHFINDING_BEHAVIOR),
                    Some(Value::Enum(PATHFINDING_PLATFORM) | Value::Int(PATHFINDING_PLATFORM))
                )
            });
        out.push(Platform {
            spawner: Transform::new(V3::from_array(spawner.position), spawner.rotation),
            to_stand_on,
            path: Arc::new(path),
        });
    }
    out
}

/// One model of a lift or moving platform.
#[derive(Debug, Clone)]
pub struct PlatformModel {
    /// Its index among the placeables' models.
    pub index: usize,
    pub path: Arc<PlatformPath>,
    /// Where the model sits on the platform.
    pub local: Transform,
    /// Whether it can be stood on and stops who walks into it.
    pub solid: bool,
}

/// Gives the models of every placeable that travels a path its room name,
/// so that the fixed collision leaves them out, and returns the platforms'.
/// Giving them again changes nothing.
///
/// A platform keeps the turn its spawner has at the first point, and turns
/// from there as the points do. [verify]
pub fn mark_moving_models(
    models: &mut [Placed],
    placements: &[PlaceablePlacement],
    loops: &[([f32; 3], PathLoop)],
    platforms: &[Platform],
) -> Vec<PlatformModel> {
    let near = |a: [f32; 3], b: V3| (V3::from_array(a) - b).length() < 0.01;
    let mut out = vec![];
    for (index, (model, placement)) in models.iter_mut().zip(placements).enumerate() {
        if loops
            .iter()
            .any(|(spawner, _)| near(model.position, V3::from_array(*spawner)))
        {
            model.room = MOVING_PLACEABLE_ROOM.to_string();
            continue;
        }
        let Some(platform) = platforms
            .iter()
            .find(|p| near(placement.spawner_position, p.spawner.translation))
        else {
            continue;
        };
        model.room = PLATFORM_PLACEABLE_ROOM.to_string();
        let first = platform.path.at(0.0);
        // The platform's own space at its first point, with the spawner's
        // turn: the model's place and turn are given in it.
        let base = platform.spawner.inverse().then(Transform::new(
            V3::from_array(model.position),
            placement_turn(model.rotation),
        ));
        let turn = Transform::new(
            V3::ZERO,
            first.rotation.inverse() * platform.spawner.rotation,
        );
        out.push(PlatformModel {
            index,
            path: platform.path.clone(),
            local: turn.then(base),
            solid: match placement.role {
                VisualRole::Permanent | VisualRole::ClosedOnly => true,
                VisualRole::DynamicProp => platform.to_stand_on && placement.shown,
                VisualRole::OpenOnly => false,
            },
        });
    }
    out
}

/// The room name of a placeable whose record shows one fixed model (its
/// `plcModel` is a model path, not a `dyn.` record with states). Such a
/// placeable has nothing to open: a terminal, a console, or the player
/// ship's exit door (`plc.location.ship.*.ship_door_interior`, a fixed
/// `spc_ps_*_int_door01` model that the player uses to leave, never walks
/// through).
pub const FIXED_PLACEABLE_ROOM: &str = "placeables_fixed";

/// The room name of a toggleable door or barrier leaf (`dyn.` visual that
/// shows while closed/blocking): included in walking collision and toggled via
/// `Collision::set_instance_active`.
pub const TOGGLEABLE_PLACEABLE_ROOM: &str = "placeables_toggleable";

/// The room name of a `dyn.` visual of anything but a door that its record
/// makes solid (`dynIsCollidable`).
pub const SOLID_PLACEABLE_ROOM: &str = "placeables_solid";

/// The room name of an alternate-state (`Open` / `Disturbed` / `FusionCut`)
/// dynamic placeable visual: drawn when open, never blocks walking while closed.
pub const ALT_PLACEABLE_ROOM: &str = "placeables_alt";

/// Whether walking collides with a placed model. Everything a room file
/// places collides, a placeable with one fixed model collides, and
/// toggleable door/barrier leaves collide (so `Collision::set_instance_active`
/// can enable/disable them as doors open and close). The other visuals of a
/// `dyn.` record collide when the record makes them solid. Lifts and moving
/// platforms are collided with where they are now, not here. Non-blocking dynamic
/// props, moving path placeables, and open-state alternate meshes do not.
pub fn blocks_walking(placed: &Placed) -> bool {
    !matches!(
        placed.room.as_str(),
        PLACEABLE_ROOM | MOVING_PLACEABLE_ROOM | PLATFORM_PLACEABLE_ROOM | ALT_PLACEABLE_ROOM
    )
}

/// Dynamic state metadata decoded from a `plc.` record and its `dyn.` model.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct DynamicPlaceableSpec {
    pub start_state: Option<String>,
    pub disturbed_state: Option<String>,
    pub states: Vec<String>,
}

impl DynamicPlaceableSpec {
    /// Initial state name for a newly placed dynamic placeable: `plcdynStartState`,
    /// falling back to `plcdynDisturbedState`, then the first state in `DYN_STATE_NAMES`.
    pub fn initial_state(&self) -> Option<&str> {
        self.start_state
            .as_deref()
            .or(self.disturbed_state.as_deref())
            .or_else(|| self.states.first().map(String::as_str))
    }
}

/// Maps a dynamic placeable state name to whether a door/barrier blocks walking.
/// Returns `Some(false)` for open/non-blocking states, `Some(true)` for closed/locked/active
/// states, and `None` when the state name does not specify door blocking.
pub fn state_is_closed_for(record_name: &str, state: &str) -> Option<bool> {
    let lower = state.trim().to_ascii_lowercase();
    match lower.as_str() {
        "open" | "opened" | "disturbed" | "destroyed" | "inactive" | "hidden" | "fusioncut" => {
            Some(false)
        }
        "closed" | "locked" | "active" => Some(true),
        "off" if is_barrier_record(record_name) || is_door_record(record_name) => Some(false),
        "on" if is_barrier_record(record_name) || is_door_record(record_name) => Some(true),
        _ => None,
    }
}

fn non_empty_text(value: Option<&Value>) -> Option<String> {
    value
        .and_then(as_text)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

fn dyn_state_names(dynamic: &Fields) -> Vec<String> {
    let Some(Value::Map(entries)) = field(dynamic, DYN_STATE_NAMES) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for (key, _) in entries {
        if let Some(name) = non_empty_text(Some(key))
            && !out
                .iter()
                .any(|existing: &String| existing.eq_ignore_ascii_case(&name))
        {
            out.push(name);
        }
    }
    out
}

/// Reads `plcdynStartState`, `plcdynDisturbedState`, and any state names from
/// the referenced `dyn.` record onto [`DynamicPlaceableSpec`].
pub fn dynamic_placeable_spec(
    source: &dyn PrototypeSource,
    record: &Fields,
) -> DynamicPlaceableSpec {
    let start_state = non_empty_text(field(record, PLC_START_STATE));
    let disturbed_state = non_empty_text(field(record, PLC_DISTURBED_STATE));
    let mut states = Vec::new();
    if let Some(model) = non_empty_text(field(record, PLC_MODEL))
        && model.starts_with("dyn.")
        && let Ok(dynamic) = source.fields_by_name(&model)
    {
        states = dyn_state_names(&dynamic);
    }
    for extra in [&start_state, &disturbed_state].into_iter().flatten() {
        if !states.iter().any(|s| s.eq_ignore_ascii_case(extra)) {
            states.push(extra.clone());
        }
    }
    DynamicPlaceableSpec {
        start_state,
        disturbed_state,
        states,
    }
}

/// Per-piece visibility map from one row of `dynObjectList` (`dynObjectStates`).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct DynPieceState {
    /// The model's path. A record can place one model several times, each
    /// time in other states; from the second such row on, the row's number
    /// follows the path.
    pub visual: Option<String>,
    /// Lowercased state name -> `true` when the `dynObjectStates` entry is
    /// non-empty, `false` when empty. A piece that stands for one pose of a
    /// rig follows the entry's own number and pose instead.
    pub states: HashMap<String, bool>,
}

impl DynPieceState {
    /// Whether this piece is shown in `state`. A piece with an empty `states`
    /// map shows in every state.
    pub fn shows_in_state(&self, state: &str) -> bool {
        if self.states.is_empty() {
            return true;
        }
        self.states
            .get(&state.trim().to_ascii_lowercase())
            .copied()
            .unwrap_or(false)
    }

    /// As [`Self::shows_in_state`], and shown when no state is known.
    fn shows(&self, state: Option<&str>) -> bool {
        state.is_none_or(|state| self.shows_in_state(state))
    }
}

/// Visibility, lifecycle timer, and dynamic state metadata decoded from a
/// `plc.` record and its optional `dyn.` model.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct PlaceableMeta {
    pub always_visible: bool,
    pub despawn_on_use: bool,
    pub despawn_time_ms: Option<u64>,
    pub disable_on_use: bool,
    pub disable_for_time: bool,
    pub disable_time_ms: Option<u64>,
    pub start_state: Option<String>,
    pub disturbed_state: Option<String>,
    pub end_state: Option<String>,
    pub piece_states: Vec<DynPieceState>,
    pub usable_states: HashMap<String, bool>,
    pub scannable_states: HashMap<String, bool>,
    pub door_states: HashMap<String, i64>,
    pub rules: rules::UseRules,
    pub transitions: rules::Transitions,
    /// Whether the object's own script changes its state when it is used.
    /// The script is read elsewhere, so [`placeable_meta`] leaves this unset.
    pub script_sets_state: bool,
    /// When it glows for the player ([`glow`]).
    pub glow: glow::GlowRules,
}

impl PlaceableMeta {
    /// Whether the piece called `piece` shows in `state`.
    pub fn shows_piece(&self, piece: &str, state: Option<&str>) -> bool {
        let Some(state) = state else {
            return true;
        };
        self.piece_states
            .iter()
            .find(|p| {
                p.visual
                    .as_deref()
                    .is_some_and(|v| v.eq_ignore_ascii_case(piece))
            })
            .is_none_or(|p| p.shows_in_state(state))
    }

    /// Whether one of its visuals is a rig ([`rigs`]).
    pub fn has_rig(&self) -> bool {
        self.piece_states
            .iter()
            .any(|p| p.visual.as_deref().is_some_and(rigs::is_rig))
    }
}

fn non_neg_u64(value: &Value) -> Option<u64> {
    match value {
        // Records store their times as a time value, in milliseconds.
        Value::Int(v) | Value::Enum(v) | Value::Time(v) => u64::try_from(*v).ok(),
        _ => None,
    }
}

fn decode_bool_state_map(dynamic: &Fields, field_id: u64) -> HashMap<String, bool> {
    let Some(Value::Map(entries)) = field(dynamic, field_id) else {
        return HashMap::new();
    };
    entries
        .iter()
        .filter_map(|(k, v)| {
            let name = non_empty_text(Some(k))?.to_ascii_lowercase();
            let flag = matches!(v, Value::Bool(true));
            Some((name, flag))
        })
        .collect()
}

fn decode_int_state_map(dynamic: &Fields, field_id: u64) -> HashMap<String, i64> {
    let Some(Value::Map(entries)) = field(dynamic, field_id) else {
        return HashMap::new();
    };
    entries
        .iter()
        .filter_map(|(k, v)| {
            let name = non_empty_text(Some(k))?.to_ascii_lowercase();
            let val = match v {
                Value::Enum(i) | Value::Int(i) => *i,
                _ => return None,
            };
            Some((name, val))
        })
        .collect()
}

/// The states each row of a `dyn.` record's list shows in, in the list's
/// order. After the rows come the poses of the rigs among them, each as a
/// piece of its own.
fn piece_states(dynamic: &Fields) -> Vec<DynPieceState> {
    let mut out: Vec<DynPieceState> = Vec::new();
    let Some(list) = field(dynamic, DYN_OBJECT_LIST) else {
        return out;
    };
    let mut seen: HashMap<String, (HashMap<String, bool>, Vec<DynPieceState>)> = HashMap::new();
    let mut posed: Vec<DynPieceState> = Vec::new();
    for (index, object) in rows(list).into_iter().enumerate() {
        let mut states = HashMap::new();
        if let Some(Value::Map(entries)) = object_field(object, DYN_OBJECT_STATES) {
            for (k, entry) in entries {
                if let Some(name) = non_empty_text(Some(k)) {
                    let visible = matches!(entry, Value::Object(fields) if !fields.is_empty());
                    states.insert(name.to_ascii_lowercase(), visible);
                }
            }
        }
        let visual = object_field(object, DYN_VISUAL)
            .and_then(as_text)
            .map(|path| {
                // Two rows of a rig can show in the same states and still
                // stand in other poses there.
                let poses = if rigs::is_rig(path) {
                    rigs::pose_pieces(object, path)
                } else {
                    Vec::new()
                };
                let first = seen
                    .entry(path.to_ascii_lowercase())
                    .or_insert_with(|| (states.clone(), poses.clone()));
                if first.0 == states && first.1 == poses {
                    path.to_string()
                } else {
                    format!("{path}#{index}")
                }
            });
        if let Some(row) = visual.as_deref().filter(|_| is_rig_row(object)) {
            posed.extend(rigs::pose_pieces(object, row));
        }
        out.push(DynPieceState { visual, states });
    }
    out.extend(posed);
    out
}

/// Whether a row's visual is a rig.
fn is_rig_row(object: &Value) -> bool {
    object_field(object, DYN_VISUAL)
        .and_then(as_text)
        .is_some_and(rigs::is_rig)
}

/// Decodes [`PlaceableMeta`] from a `plc.` record and, when `plcModel` names a
/// `dyn.` record, its dynamic state tables and per-piece `dynObjectStates`.
pub fn placeable_meta(source: &dyn PrototypeSource, record: &Fields) -> PlaceableMeta {
    let mut meta = PlaceableMeta {
        always_visible: matches!(field(record, PLC_ALWAYS_VISIBLE), Some(Value::Bool(true))),
        despawn_on_use: matches!(field(record, PLC_DESPAWN_ON_USE), Some(Value::Bool(true))),
        despawn_time_ms: field(record, PLC_DESPAWN_TIME).and_then(non_neg_u64),
        disable_on_use: matches!(field(record, PLC_DISABLE_ON_USE), Some(Value::Bool(true))),
        disable_for_time: matches!(field(record, PLC_DISABLE_FOR_TIME), Some(Value::Bool(true))),
        disable_time_ms: field(record, PLC_DISABLE_TIME).and_then(non_neg_u64),
        start_state: non_empty_text(field(record, PLC_START_STATE)),
        disturbed_state: non_empty_text(field(record, PLC_DISTURBED_STATE)),
        end_state: non_empty_text(field(record, PLC_END_STATE)),
        rules: rules::read_use_rules(record),
        glow: glow::GlowRules::read(record, None),
        ..Default::default()
    };

    if let Some(model) = non_empty_text(field(record, PLC_MODEL))
        && model.starts_with("dyn.")
        && let Ok(dynamic) = source.fields_by_name(&model)
    {
        // The state it stands in at first, also when the record names none.
        meta.start_state = meta
            .start_state
            .or_else(|| meta.disturbed_state.clone())
            .or_else(|| first_state(&dynamic));
        meta.piece_states = piece_states(&dynamic);
        meta.glow = glow::GlowRules::read(record, Some(&dynamic));
        meta.transitions = rules::read_transitions(&dynamic);
        meta.usable_states = decode_bool_state_map(&dynamic, DYN_USABLE_STATES);
        meta.scannable_states = decode_bool_state_map(&dynamic, DYN_SCANNABLE_STATES);
        meta.door_states = decode_int_state_map(&dynamic, DYN_STATE_TO_DOOR_ENUM);
    }

    meta
}

/// One model a placeable shows: its path, and its offset, turn and scale
/// relative to the spawner. The offset is in the game's 10 m units, as the
/// record stores it. The knight ship console shows the units: its terminal
/// sits 0.143 above its podium, which is 1.43 m. The turn is degrees
/// in the same (pitch, yaw, roll) order as an area instance's rotation.
#[derive(Debug, Clone, PartialEq)]
pub struct Visual {
    pub path: String,
    pub offset: [f32; 3],
    pub rotation: [f32; 3],
    pub scale: [f32; 3],
}

/// Role of one placed visual mesh belonging to a placeable spawner.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VisualRole {
    /// Fixed static model or permanent doorframe shown in both closed and open states.
    Permanent,
    /// Closed-state door leaf or barrier shown only while closed/blocking.
    ClosedOnly,
    /// Alternate-state mesh shown only while open/disturbed.
    OpenOnly,
    /// Non-toggleable `dyn.` visual (terminals, tables, props).
    DynamicProp,
}

/// Metadata linking one `Placed` entry produced by [`placeable_models_with_placements`]
/// back to its spawner, record, role, and initial closed state.
#[derive(Debug, Clone, PartialEq)]
pub struct PlaceablePlacement {
    pub record: String,
    /// The spawner that places it and that spawner's encounter
    /// ([`spawner_names`]).
    pub spawned_by: Vec<String>,
    pub spawner_position: [f32; 3],
    pub role: VisualRole,
    pub initial_closed: bool,
    pub initial_locked: bool,
    /// The piece's name in [`PlaceableMeta::piece_states`].
    pub piece: String,
    /// Whether it shows in the state the placeable starts in.
    pub shown: bool,
    /// Whether it can appear or go away while the area is open: it shows in
    /// some of the placeable's states only, or using the placeable removes it.
    pub changes: bool,
    /// Whether it is a rig in one of its poses ([`rigs`]).
    pub rig: bool,
}

/// One model of a placeable, before it is placed.
#[derive(Debug, Clone, PartialEq)]
struct PieceVisual {
    visual: Visual,
    role: VisualRole,
    piece: String,
    shown: bool,
    changes: bool,
    /// Whether it stops who walks into it.
    solid: bool,
    /// The pose a rig stands in ([`rigs::Rigs::model`]). `None` for a model.
    pose: Option<String>,
}

/// One thing a row of a `dyn.` record can draw: its model, or its rig in one
/// pose.
struct RowPiece {
    visual: Visual,
    states: DynPieceState,
    solid: bool,
    pose: Option<String>,
}

/// Everything the rows of a `dyn.` record can draw, in the rows' order.
fn row_pieces(list: &Value, dynamic: &Fields) -> Vec<RowPiece> {
    let mut out = Vec::new();
    for (object, states) in rows(list).into_iter().zip(piece_states(dynamic)) {
        let solid = matches!(
            object_field(object, DYN_COLLIDABLE),
            Some(Value::Bool(true))
        );
        if let Some(visual) = visual_from_object(object) {
            out.push(RowPiece {
                visual,
                states,
                solid,
                pose: None,
            });
        } else if is_rig_row(object)
            && let Some(visual) = any_visual(object)
        {
            let row = states.visual.as_deref().unwrap_or(&visual.path);
            for pose in rigs::poses(object) {
                out.push(RowPiece {
                    visual: visual.clone(),
                    states: DynPieceState {
                        visual: Some(rigs::piece_name(row, &pose.pose)),
                        states: pose.states,
                    },
                    solid: solid && pose.solid,
                    pose: Some(pose.pose),
                });
            }
        }
    }
    out
}

/// A row's `.gr2` model.
fn visual_from_object(object: &Value) -> Option<Visual> {
    any_visual(object).filter(|visual| visual.path.to_ascii_lowercase().ends_with(".gr2"))
}

/// A row's visual, whatever kind of file it names.
fn any_visual(object: &Value) -> Option<Visual> {
    let path = object_field(object, DYN_VISUAL).and_then(as_text)?;
    Some(Visual {
        path: path.to_string(),
        offset: vec3(object, DYN_POSITION).unwrap_or([0.0; 3]),
        rotation: vec3(object, DYN_ROTATION).unwrap_or([0.0; 3]),
        scale: vec3(object, DYN_SCALE).unwrap_or([1.0; 3]),
    })
}

/// The `.gr2` models a `plc.` record shows in `state_name` (or its initial state
/// when `state_name` is `None`: `plcdynStartState`, then `plcdynDisturbedState`,
/// then the `dyn.` record's first state).
pub fn placeable_visuals_for_state(
    source: &dyn PrototypeSource,
    record: &Fields,
    state_name: Option<&str>,
) -> Result<Vec<Visual>, String> {
    let model = field(record, PLC_MODEL)
        .and_then(as_text)
        .filter(|text| !text.is_empty())
        .ok_or("the record names no model")?;
    if !model.starts_with("dyn.") {
        return Ok(vec![Visual {
            path: model_path(model),
            offset: [0.0; 3],
            rotation: [0.0; 3],
            scale: [1.0; 3],
        }]);
    }
    let dynamic = source.fields_by_name(model)?;
    let target_state = state_name
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .or_else(|| non_empty_text(field(record, PLC_START_STATE)))
        .or_else(|| non_empty_text(field(record, PLC_DISTURBED_STATE)))
        .or_else(|| first_state(&dynamic));
    let list =
        field(&dynamic, DYN_OBJECT_LIST).ok_or_else(|| format!("{model} lists no visuals"))?;
    Ok(rows(list)
        .into_iter()
        .filter(|object| shows_in(object, target_state.as_deref()))
        .filter_map(visual_from_object)
        .collect())
}

/// The models a `plc.` record shows when it first appears. A record whose
/// `plcModel` is a model path gives that one model. A record whose
/// `plcModel` names a `dyn.` record gives the `.gr2` visuals of that record
/// which show in the start state. Lights, effects and sounds in a `dyn.`
/// record are left out, because only models are drawn here.
pub fn placeable_visuals(
    source: &dyn PrototypeSource,
    record: &Fields,
) -> Result<Vec<Visual>, String> {
    placeable_visuals_for_state(source, record, None)
}

fn pick_state_matching(
    record_name: &str,
    spec: &DynamicPlaceableSpec,
    want_closed: bool,
) -> Option<String> {
    let candidates = [spec.start_state.as_deref(), spec.disturbed_state.as_deref()]
        .into_iter()
        .flatten()
        .chain(spec.states.iter().map(String::as_str));
    let preferred: &[&str] = if want_closed {
        &["closed", "locked", "active", "on"]
    } else {
        &[
            "open",
            "opened",
            "disturbed",
            "fusioncut",
            "destroyed",
            "inactive",
            "hidden",
            "off",
        ]
    };
    for pref in preferred {
        for cand in candidates.clone() {
            if cand.trim().eq_ignore_ascii_case(pref)
                && state_is_closed_for(record_name, cand) == Some(want_closed)
            {
                return Some(cand.to_string());
            }
        }
    }
    candidates
        .into_iter()
        .find(|cand| state_is_closed_for(record_name, cand) == Some(want_closed))
        .map(str::to_string)
}

/// The states a placeable can come to: the ones its record names and the ones
/// its model's transitions lead between.
fn reachable_states(record: &Fields, dynamic: &Fields, initial: Option<&str>) -> Vec<String> {
    let mut out: Vec<String> = initial.map(str::to_string).into_iter().collect();
    out.extend(
        [PLC_DISTURBED_STATE, PLC_END_STATE]
            .into_iter()
            .filter_map(|id| non_empty_text(field(record, id))),
    );
    out.extend(rules::read_use_rules(record).loot_state);
    for row in rules::read_transitions(dynamic).rows {
        out.extend([row.from, row.to]);
    }
    out
}

fn role_visuals_for_placeable(
    source: &dyn PrototypeSource,
    record_name: &str,
    record: &Fields,
) -> Result<(Vec<PieceVisual>, bool, bool), String> {
    let model = field(record, PLC_MODEL)
        .and_then(as_text)
        .filter(|text| !text.is_empty())
        .ok_or("the record names no model")?;
    let spec = dynamic_placeable_spec(source, record);
    let initial_state = spec.initial_state().map(str::to_string);
    let initial_locked = initial_state
        .as_deref()
        .is_some_and(|s| s.trim().eq_ignore_ascii_case("locked"));
    // A chest has the states Closed and Open too, but only a door or a
    // barrier is opened by walking up to it.
    let is_toggleable = is_door_record(record_name) || is_barrier_record(record_name);
    let initial_closed = initial_state
        .as_deref()
        .and_then(|s| state_is_closed_for(record_name, s))
        .unwrap_or(is_toggleable);
    let goes_away = matches!(field(record, PLC_DESPAWN_ON_USE), Some(Value::Bool(true)));

    if !model.starts_with("dyn.") {
        let path = model_path(model);
        return Ok((
            vec![PieceVisual {
                piece: path.clone(),
                visual: Visual {
                    path,
                    offset: [0.0; 3],
                    rotation: [0.0; 3],
                    scale: [1.0; 3],
                },
                role: if is_toggleable {
                    VisualRole::ClosedOnly
                } else {
                    VisualRole::Permanent
                },
                shown: true,
                changes: goes_away,
                solid: true,
                pose: None,
            }],
            initial_closed,
            initial_locked,
        ));
    }

    let dynamic = source.fields_by_name(model)?;
    let list =
        field(&dynamic, DYN_OBJECT_LIST).ok_or_else(|| format!("{model} lists no visuals"))?;
    let pieces = row_pieces(list, &dynamic);
    let made = |piece: RowPiece, role: VisualRole| PieceVisual {
        shown: piece.states.shows(initial_state.as_deref()),
        piece: piece
            .states
            .visual
            .unwrap_or_else(|| piece.visual.path.clone()),
        visual: piece.visual,
        role,
        changes: goes_away,
        solid: piece.solid,
        pose: piece.pose,
    };
    if !is_toggleable {
        let states = reachable_states(record, &dynamic, initial_state.as_deref());
        let visuals = pieces
            .into_iter()
            .filter_map(|piece| {
                let elsewhere = |shown: bool| {
                    states
                        .iter()
                        .any(|state| piece.states.shows_in_state(state) == shown)
                };
                let (seen, unseen) = (elsewhere(true), elsewhere(false));
                let mut made = made(piece, VisualRole::DynamicProp);
                // A piece none of its states shows is never seen. The states
                // a script or a mission gives a rig are not all in the
                // record, so a rig is kept.
                (made.shown || seen || made.pose.is_some()).then_some(())?;
                made.changes |= !made.shown || unseen;
                Some(made)
            })
            .collect();
        return Ok((visuals, false, false));
    }

    let closed_state = pick_state_matching(record_name, &spec, true)
        .or_else(|| initial_closed.then(|| initial_state.clone()).flatten());
    let open_state = pick_state_matching(record_name, &spec, false)
        .or_else(|| (!initial_closed).then(|| initial_state.clone()).flatten());

    let mut classified = Vec::with_capacity(pieces.len());
    let mut has_closed_only = false;
    let mut has_open_only = false;
    for piece in pieces {
        let in_closed = closed_state
            .as_deref()
            .is_some_and(|s| piece.states.shows_in_state(s));
        let in_open = open_state
            .as_deref()
            .is_some_and(|s| piece.states.shows_in_state(s));
        let role = match (in_closed, in_open) {
            (true, true) => VisualRole::Permanent,
            (true, false) => {
                has_closed_only = true;
                VisualRole::ClosedOnly
            }
            (false, true) => {
                has_open_only = true;
                VisualRole::OpenOnly
            }
            (false, false) => continue,
        };
        classified.push(made(piece, role));
    }

    // If a door/barrier has no per-state visibility split (for instance an
    // animated door whose leaf stays flagged visible in both states, or a
    // `dyn.` lacking state maps), treat its visuals as ClosedOnly so opening
    // disables both collision and mesh visibility cleanly.
    if !has_closed_only && !has_open_only {
        for piece in &mut classified {
            piece.role = VisualRole::ClosedOnly;
        }
    }

    if classified.is_empty() {
        let role = if initial_closed {
            VisualRole::ClosedOnly
        } else {
            VisualRole::OpenOnly
        };
        classified = row_pieces(list, &dynamic)
            .into_iter()
            .filter(|piece| piece.states.shows(initial_state.as_deref()))
            .map(|piece| made(piece, role))
            .collect();
    }

    Ok((classified, initial_closed, initial_locked))
}

/// Every model the area's placeable spawners show, placed in the area, paired
/// 1:1 with [`PlaceablePlacement`] metadata for toggleable doors, barriers, and
/// alternate-state visuals.
pub fn placeable_models_with_placements(
    install: &tor_vfs::Install,
    source: &dyn PrototypeSource,
    spawners: &[Spawner],
) -> (Vec<Placed>, Vec<PlaceablePlacement>, Vec<String>) {
    let events = swtor_world::spawners::active_events_from_env();
    let event_refs: Vec<&str> = events.iter().map(String::as_str).collect();
    let mut cache: HashMap<String, Result<Arc<gr2::Model>, String>> = HashMap::new();
    let mut rigs = rigs::Rigs::default();
    let (mut placed, mut placements, mut problems) = (vec![], vec![], vec![]);
    for spawner in spawners.iter().filter(|s| s.kind == SpawnerKind::Placeable) {
        let records = match spawned_records_from(source, spawner) {
            Ok(records) => records,
            Err(problem) => {
                problems.push(format!("{}: {problem}", spawner.name));
                continue;
            }
        };
        // A spawner with several rows spawns one of them. The first row
        // stands for all of them. [verify] how the game picks a row.
        let Some((record_name, record)) = records.first() else {
            continue;
        };
        if !swtor_world::spawners::event_content_active(record_name, &event_refs) {
            continue;
        }
        let (visuals, initial_closed, initial_locked) =
            match role_visuals_for_placeable(source, record_name, record) {
                Ok(res) => res,
                Err(problem) => {
                    problems.push(format!("{} ({record_name}): {problem}", spawner.name));
                    continue;
                }
            };
        let at = V3::from_array(spawner.position);
        for made in visuals {
            let PieceVisual { visual, role, .. } = made;
            let room = match (role, made.solid) {
                (VisualRole::Permanent, true) => FIXED_PLACEABLE_ROOM,
                (VisualRole::ClosedOnly, true) => TOGGLEABLE_PLACEABLE_ROOM,
                (VisualRole::DynamicProp, true) => SOLID_PLACEABLE_ROOM,
                (VisualRole::OpenOnly, _) | (VisualRole::ClosedOnly, false) => ALT_PLACEABLE_ROOM,
                (VisualRole::Permanent | VisualRole::DynamicProp, false) => PLACEABLE_ROOM,
            };
            let read = match made.pose.as_deref() {
                Some(pose) => rigs.model(install, &visual.path, pose),
                None => cache
                    .entry(visual.path.to_ascii_lowercase())
                    .or_insert_with(|| read_model(install, &visual.path))
                    .clone()
                    .map(|model| Some((visual.path.clone(), model))),
            };
            let (path, model) = match read {
                Ok(Some(read)) => read,
                // The pose takes the rig out of sight.
                Ok(None) => continue,
                Err(problem) => {
                    problems.push(format!("{} ({record_name}): {problem}", spawner.name));
                    continue;
                }
            };
            let offset = spawner
                .rotation
                .rotate(V3::from_array(visual.offset.map(|x| x * GR2_TO_METRES)));
            let turn = spawner.rotation * placement_turn(visual.rotation);
            placed.push(Placed {
                room: room.to_string(),
                path,
                position: (at + offset).to_array(),
                scale: visual.scale,
                rotation: placement_angles(turn),
                model,
                tint: None,
                env_blend: None,
                casts_sun_shadow: true,
                casts_lamp_shadow: true,
            });
            placements.push(PlaceablePlacement {
                record: record_name.clone(),
                spawned_by: spawner_names(spawner),
                spawner_position: spawner.position,
                role,
                initial_closed,
                initial_locked,
                piece: made.piece,
                shown: made.shown,
                changes: made.changes,
                rig: made.pose.is_some(),
            });
        }
    }
    problems.sort();
    problems.dedup();
    (placed, placements, problems)
}

/// The place of a spawner in whole centimetres, which [`placeable_rooms`] goes
/// by.
pub fn room_key(spawner_position: [f32; 3]) -> [i32; 3] {
    spawner_position.map(|x| (x * 100.0).round() as i32)
}

/// The lower-case name of the room whose file places each placeable, by
/// [`room_key`]. A placeable is out of sight together with that room. A spot
/// that two rooms put a placeable on is left out.
pub fn placeable_rooms(parsed: &swtor_world::areas::ParsedArea) -> HashMap<[i32; 3], String> {
    let assets = parsed.area.asset_map();
    let placed = parsed.rooms.iter().flat_map(|(room, instances)| {
        let spawners = match instances {
            Some(Ok(instances)) => {
                swtor_world::spawners::spawners_in_room_with_assets(&assets, instances)
            }
            _ => Vec::new(),
        };
        let room = room.to_ascii_lowercase();
        spawners
            .into_iter()
            .filter(|s| s.kind == SpawnerKind::Placeable)
            .map(move |s| (room_key(s.position), room.clone()))
    });
    one_room_each(placed)
}

/// The room of each spot, without the spots that several rooms use.
fn one_room_each(placed: impl Iterator<Item = ([i32; 3], String)>) -> HashMap<[i32; 3], String> {
    let mut rooms: HashMap<[i32; 3], Option<String>> = HashMap::new();
    for (spot, room) in placed {
        rooms
            .entry(spot)
            .and_modify(|known| {
                if known.as_ref() != Some(&room) {
                    *known = None;
                }
            })
            .or_insert(Some(room));
    }
    rooms
        .into_iter()
        .filter_map(|(spot, room)| Some((spot, room?)))
        .collect()
}

/// Every lamp the area's placeable records place, put in the area and in
/// the room whose spawner places it. A lamp row shows in the same states its
/// record lists for it; only the lamps of the placeable's starting state are
/// returned, the way [`placeable_visuals`] picks its models. A lamp row whose
/// strength is 0 is left out. A spawner whose record cannot be read is named
/// in the second list.
pub fn placeable_lamps_from(
    parsed: &swtor_world::areas::ParsedArea,
    source: &(dyn PrototypeSource + Sync),
) -> (Vec<swtor_world::lighting::Lamp>, Vec<String>) {
    let assets = parsed.area.asset_map();
    // Every placeable spawner, with its room.
    let mut spawners = vec![];
    for (room, instances) in &parsed.rooms {
        let Some(Ok(instances)) = instances else {
            continue;
        };
        spawners.extend(
            swtor_world::spawners::spawners_in_room_with_assets(&assets, instances)
                .into_iter()
                .filter(|s| s.kind == SpawnerKind::Placeable)
                .map(|s| (room.as_str(), s)),
        );
    }
    // Many spawners name the same record (every floodlight of a camp), so
    // each one is read once. Reading a record costs about 1.7 ms, and Makeb
    // names about 700, so they are read on several threads.
    type Key = (String, Option<(String, String)>);
    let key_of = |s: &Spawner| -> Key {
        (
            s.fqn.clone(),
            s.encounter
                .as_ref()
                .map(|e| (e.fqn.clone(), e.slot.clone())),
        )
    };
    let mut unique: Vec<&Spawner> = vec![];
    let mut seen = std::collections::HashSet::new();
    for (_, spawner) in &spawners {
        if seen.insert(key_of(spawner)) {
            unique.push(spawner);
        }
    }
    // The first row of the spawner's records stands for all of them, as for
    // the models, and its `dyn.` record holds the lamps.
    type Read = Result<Option<(Arc<Fields>, Arc<Fields>)>, String>;
    let events = swtor_world::spawners::active_events_from_env();
    let event_refs: Vec<&str> = events.iter().map(String::as_str).collect();
    let read = |spawner: &Spawner| -> Read {
        let records = spawned_records_from(source, spawner)?;
        let Some((record_name, record)) = records.into_iter().next() else {
            return Ok(None);
        };
        if !swtor_world::spawners::event_content_active(&record_name, &event_refs) {
            return Ok(None);
        }
        let Some(model) = field(&record, PLC_MODEL)
            .and_then(as_text)
            .filter(|m| m.starts_with("dyn."))
            .map(str::to_string)
        else {
            return Ok(None);
        };
        Ok(source
            .fields_by_name(&model)
            .ok()
            .map(|dynamic| (Arc::new(record), Arc::new(dynamic))))
    };
    let threads = std::thread::available_parallelism()
        .map_or(4, |n| n.get())
        .clamp(1, 6);
    let chunk = unique.len().div_ceil(threads).max(1);
    let reads: HashMap<Key, Read> = std::thread::scope(|scope| {
        let handles: Vec<_> = unique
            .chunks(chunk)
            .map(|part| {
                scope.spawn(move || {
                    part.iter()
                        .map(|s| (key_of(s), read(s)))
                        .collect::<Vec<_>>()
                })
            })
            .collect();
        handles
            .into_iter()
            .flat_map(|h| h.join().unwrap_or_default())
            .collect()
    });
    let (mut lamps, mut problems) = (vec![], vec![]);
    for (room, spawner) in &spawners {
        let (record, dynamic) = match reads.get(&key_of(spawner)) {
            Some(Ok(Some(pair))) => pair,
            Some(Err(problem)) => {
                problems.push(format!("{}: {problem}", spawner.name));
                continue;
            }
            _ => continue,
        };
        let state = non_empty_text(field(record, PLC_START_STATE))
            .or_else(|| non_empty_text(field(record, PLC_DISTURBED_STATE)))
            .or_else(|| first_state(dynamic));
        let Some(list) = field(dynamic, DYN_OBJECT_LIST) else {
            continue;
        };
        let at = V3::from_array(spawner.position);
        for object in rows(list)
            .into_iter()
            .filter(|object| is_lamp_row(object) && shows_in(object, state.as_deref()))
        {
            let offset = vec3(object, DYN_POSITION).unwrap_or([0.0; 3]);
            let turn = vec3(object, DYN_ROTATION).unwrap_or([0.0; 3]);
            let position = at
                + spawner
                    .rotation
                    .rotate(V3::from_array(offset.map(|x| x * GR2_TO_METRES)));
            let rotation = placement_angles(spawner.rotation * placement_turn(turn));
            let named = |name: &str| lamp_setting(object, name);
            let lamp = swtor_world::lighting::Lamp::of_named(
                room,
                position.to_array(),
                rotation,
                vec3(object, DYN_SCALE),
                &named,
            );
            // Some records keep a blank lamp row (strength "0", no ramp, no
            // range), which gives no light.
            if lamp.intensity > 0.0 {
                lamps.push(lamp);
            }
        }
    }
    problems.sort();
    problems.dedup();
    (lamps, problems)
}

/// The effects the placeables standing in `room` show in their starting
/// state, placed in the area. A sky can be one placeable whose record holds
/// nothing but an effect: the dome, the sun and the clouds of Ossus are made
/// this way. A spawner whose record cannot be read gives no effect.
pub fn placeable_effects_from(
    parsed: &swtor_world::areas::ParsedArea,
    source: &dyn PrototypeSource,
    room: &str,
) -> Vec<swtor_world::lighting::PlacedEffect> {
    let Some(Ok(instances)) = parsed
        .rooms
        .iter()
        .find(|(name, _)| name.eq_ignore_ascii_case(room))
        .and_then(|(_, instances)| instances.as_ref())
    else {
        return vec![];
    };
    let assets = parsed.area.asset_map();
    swtor_world::spawners::spawners_in_room_with_assets(&assets, instances)
        .iter()
        .filter(|spawner| spawner.kind == SpawnerKind::Placeable)
        .flat_map(|spawner| spawner_effects(source, spawner))
        .collect()
}

/// An effect that is one piece of a placeable, for one spawner that places
/// the record.
#[derive(Debug, Clone, PartialEq)]
pub struct PieceEffect {
    /// The spawner's room, in lower case.
    pub room: String,
    /// The placeable's `plc.` record.
    pub record: String,
    pub spawner_position: [f32; 3],
    /// The names missions know the spawner by ([`spawner_names`]).
    pub spawned_by: Vec<String>,
    /// The piece's number, from 1, in the order the record's model lists them.
    /// Cutscenes name a piece by it.
    pub number: usize,
    /// The piece's name in [`PlaceableMeta::piece_states`].
    pub piece: String,
    pub effect: swtor_world::lighting::PlacedEffect,
    pub rules: swtor_world::lighting::EffectRules,
}

/// Every effect among the pieces of the area's placeables, whatever state it
/// shows in, and what the records say of the states. A record of a game event
/// that is off gives nothing, and neither does one that cannot be read.
///
/// This reads the record of every placeable spawner of the area, so it does
/// not belong on the main thread.
pub fn piece_effects_from(
    parsed: &swtor_world::areas::ParsedArea,
    source: &dyn PrototypeSource,
) -> (Vec<PieceEffect>, HashMap<String, PlaceableMeta>) {
    // Many spawners place the same record, so what one gives is kept.
    type Pieces = Option<(String, Arc<Vec<(usize, String, Value)>>)>;
    let mut read: HashMap<(String, Option<(String, String)>), Pieces> = HashMap::new();
    let mut metas: HashMap<String, PlaceableMeta> = HashMap::new();
    let mut read_pieces = |spawner: &Spawner| -> Pieces {
        // The first row stands for all of them, as for the models.
        let (record, fields) = spawned_records_from(source, spawner)
            .ok()?
            .into_iter()
            .next()?;
        if !event_content_on(&record) {
            return None;
        }
        let dynamic = dynamic_of(source, &fields)?;
        let pieces: Vec<_> = rows(field(&dynamic, DYN_OBJECT_LIST)?)
            .into_iter()
            .zip(piece_states(&dynamic))
            .enumerate()
            .filter(|(_, (object, _))| effect_of(object).is_some())
            .filter_map(|(index, (object, state))| Some((index + 1, state.visual?, object.clone())))
            .collect();
        if pieces.is_empty() {
            return None;
        }
        metas
            .entry(record.clone())
            .or_insert_with(|| placeable_meta(source, &fields));
        Some((record, Arc::new(pieces)))
    };
    let assets = parsed.area.asset_map();
    let mut out = vec![];
    for (room, instances) in &parsed.rooms {
        let Some(Ok(instances)) = instances else {
            continue;
        };
        for spawner in swtor_world::spawners::spawners_in_room_with_assets(&assets, instances) {
            if spawner.kind != SpawnerKind::Placeable {
                continue;
            }
            let encounter = spawner.encounter.as_ref();
            let key = (
                spawner.fqn.clone(),
                encounter.map(|e| (e.fqn.clone(), e.slot.clone())),
            );
            let Some((record, pieces)) = read
                .entry(key)
                .or_insert_with(|| read_pieces(&spawner))
                .clone()
            else {
                continue;
            };
            for (number, piece, object) in pieces.iter() {
                let Some(effect) = placed_effect(&spawner, object) else {
                    continue;
                };
                out.push(PieceEffect {
                    room: room.to_ascii_lowercase(),
                    record: record.clone(),
                    spawner_position: spawner.position,
                    spawned_by: spawner_names(&spawner),
                    number: *number,
                    piece: piece.clone(),
                    effect,
                    rules: effect_rules(object),
                });
            }
        }
    }
    (out, metas)
}

/// The keys of an effect row's settings, each a hash of the setting's name.
const DYN_FX_AGAIN: u64 = 0x3b7c_e6ae_68fb_620c;
const DYN_FX_AGAIN_RANDOM: u64 = 0x6da7_fcda_839c_83c3;
const DYN_FX_SPREAD: u64 = 0x0526_708d_c124_11a8;
const DYN_FX_LIFETIME: u64 = 0xbe53_81c9_87ad_1ecd;
const DYN_FX_MIN_DISTANCE: u64 = 0xc4c4_127e_4600_deb3;
const DYN_FX_MAX_DISTANCE: u64 = 0xfc0e_aded_06f2_2c85;
const DYN_FX_OFFSCREEN: u64 = 0xb60f_20ac_a119_abe3;
const DYN_FX_MUTE: u64 = 0xebf6_0f81_8ef0_8641;

/// One setting of a `dyn.` row by its key, from any of its setting maps.
fn row_setting(object: &Value, key: u64) -> Option<&Value> {
    DYN_SETTING_MAPS.iter().find_map(|&map| {
        let Some(Value::Map(entries)) = object_field(object, map) else {
            return None;
        };
        entries.iter().find_map(|(k, value)| match k {
            Value::Int(k) if *k as u64 == key => Some(value),
            _ => None,
        })
    })
}

/// When the effect of one row starts. The game reads a row's distances only
/// when the row also says how the effect ends.
fn effect_rules(object: &Value) -> swtor_world::lighting::EffectRules {
    let base = swtor_world::lighting::EffectRules::default();
    let number = |key| match row_setting(object, key) {
        Some(Value::Float(v)) if v.is_finite() => Some(v.max(0.0)),
        _ => None,
    };
    let on = |key| matches!(row_setting(object, key), Some(Value::Bool(true)));
    let ends = row_setting(object, DYN_FX_LIFETIME)
        .and_then(as_text)
        .is_some_and(|text| !text.is_empty());
    swtor_world::lighting::EffectRules {
        again_s: number(DYN_FX_AGAIN).unwrap_or(base.again_s),
        again_random_s: number(DYN_FX_AGAIN_RANDOM).unwrap_or(0.0),
        spread: match row_setting(object, DYN_FX_SPREAD) {
            Some(Value::Vec3(v)) if v.iter().all(|x| x.is_finite()) => v.map(|x| x * GR2_TO_METRES),
            _ => base.spread,
        },
        min_m: number(DYN_FX_MIN_DISTANCE)
            .filter(|_| ends)
            .map_or(0.0, |v| v * GR2_TO_METRES),
        max_m: number(DYN_FX_MAX_DISTANCE)
            .filter(|_| ends)
            .map(|v| v * GR2_TO_METRES),
        mute: on(DYN_FX_MUTE),
        offscreen: ends && on(DYN_FX_OFFSCREEN),
    }
}

/// Whether the game event a record belongs to is on. A record of no event is
/// always on.
fn event_content_on(record: &str) -> bool {
    let events = swtor_world::spawners::active_events_from_env();
    let events: Vec<&str> = events.iter().map(String::as_str).collect();
    swtor_world::spawners::event_content_active(record, &events)
}

/// The `dyn.` record that lists the pieces of a placeable.
fn dynamic_of(source: &dyn PrototypeSource, record: &Fields) -> Option<Fields> {
    field(record, PLC_MODEL)
        .and_then(as_text)
        .filter(|model| model.starts_with("dyn."))
        .and_then(|model| source.fields_by_name(model).ok())
}

/// The effect file one row of a `dyn.` record names, when it is an effect.
fn effect_of(object: &Value) -> Option<&str> {
    let spec = object_field(object, DYN_VISUAL).and_then(as_text)?.trim();
    spec.to_ascii_lowercase()
        .ends_with(".fxspec")
        .then_some(spec)
}

/// The effect of one row of a `dyn.` record, where `spawner` places it.
fn placed_effect(spawner: &Spawner, object: &Value) -> Option<swtor_world::lighting::PlacedEffect> {
    let spec = effect_of(object)?;
    let offset = vec3(object, DYN_POSITION).unwrap_or([0.0; 3]);
    let turn = vec3(object, DYN_ROTATION).unwrap_or([0.0; 3]);
    let offset = spawner
        .rotation
        .rotate(V3::from_array(offset.map(|x| x * GR2_TO_METRES)));
    Some(swtor_world::lighting::PlacedEffect {
        spec: spec.to_string(),
        position: (V3::from_array(spawner.position) + offset).to_array(),
        rotation: placement_angles(spawner.rotation * placement_turn(turn)),
        scale: vec3(object, DYN_SCALE).unwrap_or([1.0; 3]),
    })
}

/// The effects one placeable spawner shows in its starting state.
fn spawner_effects(
    source: &dyn PrototypeSource,
    spawner: &Spawner,
) -> Vec<swtor_world::lighting::PlacedEffect> {
    let Ok(records) = spawned_records_from(source, spawner) else {
        return vec![];
    };
    // The first row stands for all of them, as for the models.
    let Some((name, record)) = records.first() else {
        return vec![];
    };
    if !event_content_on(name) {
        return vec![];
    }
    let Some(dynamic) = dynamic_of(source, record) else {
        return vec![];
    };
    let state = non_empty_text(field(record, PLC_START_STATE))
        .or_else(|| non_empty_text(field(record, PLC_DISTURBED_STATE)))
        .or_else(|| first_state(&dynamic));
    let Some(list) = field(&dynamic, DYN_OBJECT_LIST) else {
        return vec![];
    };
    rows(list)
        .into_iter()
        .filter(|object| shows_in(object, state.as_deref()))
        .filter_map(|object| placed_effect(spawner, object))
        .collect()
}

/// Whether one row of a `dyn.` record is a lamp: its kind is 5, or the
/// visual it names is the engine's light asset.
fn is_lamp_row(object: &Value) -> bool {
    matches!(
        object_field(object, DYN_OBJECT_TYPE),
        Some(Value::Enum(DYN_TYPE_LAMP))
    ) || object_field(object, DYN_VISUAL)
        .and_then(as_text)
        .is_some_and(|path| path.to_ascii_lowercase().ends_with(".lit"))
}

/// One lamp setting of a `dyn.` row, looked up by name in each of its
/// setting maps.
fn lamp_setting<'a>(object: &'a Value, name: &str) -> Option<swtor_world::lighting::LampValue<'a>> {
    use swtor_world::lighting::LampValue;
    let key = DYN_LAMP_SETTINGS.iter().find(|(_, n)| *n == name)?.0;
    DYN_SETTING_MAPS.iter().find_map(|&map_id| {
        let Some(Value::Map(entries)) = object_field(object, map_id) else {
            return None;
        };
        entries.iter().find_map(|(k, v)| {
            let Value::Int(k) = k else { return None };
            if *k as u64 != key {
                return None;
            }
            match v {
                Value::Str(t) => Some(LampValue::Text(t)),
                Value::Float(f) => Some(LampValue::Float(*f)),
                Value::Int(i) | Value::Enum(i) => Some(LampValue::Int(*i)),
                Value::Bool(b) => Some(LampValue::Bool(*b)),
                _ => None,
            }
        })
    })
}

/// Every model the area's placeable spawners show, placed in the area. A
/// spawner whose record or model cannot be had is named in the second list.
pub fn placeable_models(
    install: &tor_vfs::Install,
    source: &dyn PrototypeSource,
    spawners: &[Spawner],
) -> (Vec<Placed>, Vec<String>) {
    let (placed, _, problems) = placeable_models_with_placements(install, source, spawners);
    (placed, problems)
}

/// An area's room models and its placeables' models together, as the viewer
/// places them. The `tor` commands that test what the viewer draws or walks
/// on read the area through this, so they see the same models. A placeable
/// whose model cannot be had is named among the problems.
pub fn area_models_with_placeables(
    install: &tor_vfs::Install,
    area_id: &str,
) -> Result<(fmt_swtor::area::Area, Vec<Placed>, Vec<String>), String> {
    let (area, mut placed, mut problems) = swtor_world::areas::area_models(install, area_id)?;
    let spawners = swtor_world::spawners::area_spawners(install, area_id)?;
    let catalog = swtor_world::catalog::PrototypeCatalog::new(install);
    let source = swtor_world::catalog::InstallSource {
        catalog: &catalog,
        install,
    };
    let (models, missing) = placeable_models(install, &source, &spawners);
    placed.extend(models);
    problems.extend(
        missing
            .into_iter()
            .map(|problem| format!("placeable {problem}")),
    );
    Ok((area, placed, problems))
}

/// Whether a placeable's rig (the visual that is a character spec, as a
/// ship's is) is drawn in each state its `dyn.` record names, by lower-case
/// state name. A cutscene's state change (`Set State Idle_Hidden`) shows or
/// hides the placeable by it. Empty when the record has no such visual.
pub fn rig_state_shows(
    source: &dyn PrototypeSource,
    record: &str,
) -> std::collections::HashMap<String, bool> {
    let mut out = std::collections::HashMap::new();
    let Ok(plc) = source.fields_by_name(record) else {
        return out;
    };
    let Some(model) = field(&plc, PLC_MODEL)
        .and_then(as_text)
        .filter(|m| m.starts_with("dyn."))
    else {
        return out;
    };
    let Ok(dynamic) = source.fields_by_name(model) else {
        return out;
    };
    let Some(list) = field(&dynamic, DYN_OBJECT_LIST) else {
        return out;
    };
    let rig = rows(list).into_iter().find(|object| {
        object_field(object, DYN_VISUAL)
            .and_then(as_text)
            .is_some_and(|path| path.to_ascii_lowercase().ends_with(".mag"))
    });
    if let Some(Value::Map(states)) = rig.and_then(|o| object_field(o, DYN_OBJECT_STATES)) {
        for (key, entry) in states {
            if let Some(name) = as_text(key) {
                out.insert(
                    name.to_ascii_lowercase(),
                    matches!(entry, Value::Object(fields) if !fields.is_empty()),
                );
            }
        }
    }
    out
}

/// Whether a visual shows in a state. A visual with no state list shows in
/// every state. Otherwise it shows in a state whose entry holds a visual
/// state number; an empty entry hides it.
fn shows_in(object: &Value, state: Option<&str>) -> bool {
    let Some(Value::Map(states)) = object_field(object, DYN_OBJECT_STATES) else {
        return true;
    };
    if states.is_empty() {
        return true;
    }
    let Some(state) = state else {
        return true;
    };
    states.iter().any(|(key, entry)| {
        as_text(key).is_some_and(|name| name.eq_ignore_ascii_case(state))
            && matches!(entry, Value::Object(fields) if !fields.is_empty())
    })
}

/// The first state a `dyn.` record names, for a placeable record that names
/// no start state.
fn first_state(dynamic: &Fields) -> Option<String> {
    match field(dynamic, DYN_STATE_NAMES)? {
        Value::Map(entries) => entries
            .first()
            .and_then(|(key, _)| as_text(key))
            .map(str::to_string),
        _ => None,
    }
}

fn vec3(object: &Value, id: u64) -> Option<[f32; 3]> {
    match object_field(object, id)? {
        Value::Vec3(v) if v.iter().all(|x| x.is_finite()) => Some(*v),
        _ => None,
    }
}

/// A `plcModel` path as a file path. The field sometimes leaves out the
/// `.gr2` ending.
fn model_path(model: &str) -> String {
    if model.to_ascii_lowercase().ends_with(".gr2") {
        model.to_string()
    } else {
        format!("{model}.gr2")
    }
}

/// A turn as the (pitch, yaw, roll) degrees that [`placement_turn`] reads,
/// so it can be stored like an area instance's rotation. `placement_turn`
/// applies yaw about y, then pitch about x, then roll about z.
pub fn placement_angles(q: Quat) -> [f32; 3] {
    let [x, y, z, w] = q.normalized().to_xyzw();
    // The rotation matrix entries this needs, for column vectors.
    let m02 = 2.0 * (x * z + w * y);
    let m12 = 2.0 * (y * z - w * x);
    let m22 = 1.0 - 2.0 * (x * x + y * y);
    let m10 = 2.0 * (x * y + w * z);
    let m11 = 1.0 - 2.0 * (x * x + z * z);
    let m00 = 1.0 - 2.0 * (y * y + z * z);
    let m20 = 2.0 * (x * z - w * y);
    let pitch = (-m12).clamp(-1.0, 1.0).asin();
    let (yaw, roll) = if m12.abs() < 0.9999 {
        (m02.atan2(m22), m10.atan2(m11))
    } else {
        // Pointing straight up or down, yaw and roll turn about the same
        // axis. All of the turn goes into yaw, and the first column of the
        // matrix is then the yaw alone.
        ((-m20).atan2(m00), 0.0)
    };
    [pitch.to_degrees(), yaw.to_degrees(), roll.to_degrees()]
}

#[cfg(test)]
mod tests {
    use super::*;
    use fmt_swtor::gom::fields::Field;

    fn object(fields: Vec<(u64, Value)>) -> Value {
        Value::Object(
            fields
                .into_iter()
                .map(|(id, value)| Field { id, kind: 0, value })
                .collect(),
        )
    }

    struct Records(HashMap<String, Fields>);

    impl PrototypeSource for Records {
        fn fields_by_name(&self, name: &str) -> Result<Fields, String> {
            self.0.get(name).cloned().ok_or_else(|| name.to_string())
        }
        fn fields_and_name_by_id(&self, id: u64) -> Result<(String, Fields), String> {
            Err(format!("{id:#x}"))
        }
    }

    fn record(fields: Vec<(u64, Value)>) -> Fields {
        let Value::Object(fields) = object(fields) else {
            unreachable!()
        };
        Fields {
            class: 0,
            header_ids: vec![],
            fields,
        }
    }

    /// A lift's records: its path's style, and whether it is to stand on.
    fn lift_records(style: Option<i64>, platform: bool) -> Records {
        use swtor_world::catalog::SPAWNED_FQN;
        let row = object(vec![
            (
                SPAWN_ROW_PATHS,
                Value::List(vec![Value::Str("pth.lift".into())]),
            ),
            (SPAWNED_FQN, Value::Str("plc.lift".into())),
        ]);
        let style = style.map(|s| (fmt_swtor::gom::known::PTH_TRAVERSAL_STYLE, Value::Enum(s)));
        let behavior = (PLC_PATHFINDING_BEHAVIOR, Value::Enum(3));
        Records(HashMap::from([
            (
                "spn.lift".to_string(),
                record(vec![(SPAWNER_ROWS, Value::List(vec![row]))]),
            ),
            ("pth.lift".to_string(), record(style.into_iter().collect())),
            (
                "plc.lift".to_string(),
                record(platform.then_some(behavior).into_iter().collect()),
            ),
        ]))
    }

    fn lift_path(x: f32, circular: bool) -> fmt_swtor::area::Path {
        let point = |id: u32, y: f32, properties: &str| fmt_swtor::area::PathPoint {
            id: id.into(),
            position: [x, y, 0.0],
            rotation: [0.0; 3],
            properties: properties.into(),
        };
        fmt_swtor::area::Path {
            id: 1,
            name: "lift".into(),
            fqn: "pth.Lift".into(),
            color: [1.0; 4],
            circular,
            smooth: false,
            points: vec![
                point(1, 0.0, "holdtime=3;speed=0.1;"),
                point(2, 2.0, "holdtime=3;speed=0.1;"),
            ],
        }
    }

    fn lift_spawner(at: [f32; 3], yaw: f32) -> Spawner {
        Spawner {
            name: "lift".into(),
            path: String::new(),
            fqn: "spn.lift".into(),
            kind: SpawnerKind::Placeable,
            encounter: None,
            encounter_instance: None,
            idle: None,
            position: at,
            rotation: placement_turn([0.0, yaw, 0.0]),
        }
    }

    #[test]
    fn a_spot_in_two_rooms_has_no_room_of_its_own() {
        let door = room_key([11.0, 109.0, -796.0]);
        let chest = room_key([1.004, 0.0, 0.0]);
        assert_eq!(chest, [100, 0, 0]);
        let rooms = one_room_each(
            [
                (door, "imp_tech_lower_room"),
                (door, "imp_tech_lower_room"),
                (chest, "hall_a"),
                (chest, "hall_b"),
                (chest, "hall_a"),
            ]
            .into_iter()
            .map(|(spot, room)| (spot, room.to_string())),
        );
        assert_eq!(rooms.get(&door).unwrap(), "imp_tech_lower_room");
        assert!(!rooms.contains_key(&chest));
    }

    /// The bridge of the Esseles sees the room of the cruiser and not that of
    /// the Imperial doors.
    #[test]
    fn live_esseles_placeables_have_the_rooms_that_hide_them() {
        let Some(root) = tor_vfs::Install::find() else {
            return;
        };
        let install = tor_vfs::Install::open(&root).unwrap();
        let parsed = swtor_world::areas::ParsedArea::read(&install, "4611686033507370314").unwrap();
        let rooms = placeable_rooms(&parsed);
        let at = |room: &str| rooms.values().filter(|r| *r == room).count();
        assert_eq!(at("space_rep_bridge"), 1);
        assert!(at("imp_tech_lower_room") > 0);
        let folder = swtor_world::areas::area_folder("4611686033507370314");
        let bridge = install
            .read(&format!("{folder}/rep_command_bridge.dat"))
            .unwrap()
            .unwrap();
        let seen = fmt_swtor::area::read_room_meta(&bridge)
            .unwrap()
            .visible_rooms;
        let lists = |room: &str| seen.iter().any(|name| name.eq_ignore_ascii_case(room));
        assert!(lists("space_rep_bridge"));
        assert!(!lists("imp_tech_lower_room"));
    }

    /// On the Esseles only the spawners name the scripts of the objects that the
    /// mission uses. Three of its steps teleport the player or open a talk that
    /// no record of the objects mentions.
    #[test]
    fn live_esseles_objects_run_the_scripts_of_their_spawners() {
        let Some(root) = tor_vfs::Install::find() else {
            return;
        };
        let install = tor_vfs::Install::open(&root).unwrap();
        let catalog = swtor_world::catalog::PrototypeCatalog::new(&install);
        let source = swtor_world::catalog::InstallSource {
            catalog: &catalog,
            install: &install,
        };
        let area = swtor_world::areas::ParsedArea::read(&install, "4611686033507370314").unwrap();
        let spawners: Vec<Spawner> = swtor_world::spawners::area_spawners_from(&area)
            .1
            .into_iter()
            .filter(|s| s.kind == SpawnerKind::Placeable)
            .collect();
        let infos = placeable_infos(&source, &spawners);
        // Whether the object at `at` does `action` when it is used.
        let does = |at: [f32; 3], action: &str| {
            let far = |info: &PlaceableInfo| -> f32 {
                (0..3).map(|i| (info.position[i] - at[i]).powi(2)).sum()
            };
            infos
                .iter()
                .filter(|info| far(info) < 1.0)
                .filter_map(|info| info.script.as_deref())
                .flat_map(|script| {
                    // Alone, the player runs both.
                    let events = ["On Use", "On Party Gathered"];
                    events.map(|name| script.event_named(name))
                })
                .flatten()
                .flat_map(|event| &event.groups)
                .flat_map(|group| &group.actions)
                .any(|a| a.name == action)
        };
        // The engineers' console, the bridge's override, the power station and
        // the door to the hangar open talks.
        for at in [
            [-8.5, -59.4, 399.4],
            [0.0, 0.0, 10.0],
            [21.4, 114.1, -755.4],
            [298.9, 166.2, -741.0],
        ] {
            assert!(does(at, "Play Conversation"), "{at:?}");
        }
        // The tractor beam's console ends a step by itself.
        assert!(does([299.8, 125.4, -1041.9], "Set Quest State"));
        // The shuttles take the player to the other ship.
        let trips = infos
            .iter()
            .filter(|i| i.record.ends_with(".object.starfighter"))
            .filter(|i| does(i.position, "Teleport To"))
            .count();
        assert_eq!(trips, 2);
    }

    /// Missions name the encounter of the force fields on the Esseles, and not
    /// the spawner in its slot.
    #[test]
    fn a_placeable_is_also_known_by_its_encounter() {
        let mut spawner = lift_spawner([0.0; 3], 0.0);
        assert_eq!(spawner_names(&spawner), ["spn.lift"]);
        spawner.encounter = Some(swtor_world::spawners::EncounterSlot {
            fqn: "enc.lifts".into(),
            slot: "A".into(),
        });
        assert_eq!(spawner_names(&spawner), ["spn.lift", "enc.lifts"]);
    }

    #[test]
    fn a_lift_takes_the_nearest_path_of_its_name_with_its_waits_and_speed() {
        let source = lift_records(Some(3), true);
        let paths = [lift_path(50.0, false), lift_path(1.0, false)];
        let lifts = placeable_platforms(&source, &[lift_spawner([10.0, 0.0, 0.0], 0.0)], &paths);
        assert_eq!(lifts.len(), 1);
        assert!(lifts[0].to_stand_on);
        // 20 m at 1 m/s each way, and two waits of 3 s.
        assert!((lifts[0].path.round_secs() - 46.0).abs() < 1e-3);
        let at = lifts[0].path.at(13.0).translation;
        assert!((at - V3::new(10.0, 10.0, 0.0)).length() < 1e-3);
        assert!(
            placeable_loops(&source, &[lift_spawner([10.0, 0.0, 0.0], 0.0)], &paths).is_empty()
        );
    }

    #[test]
    fn a_skys_placeable_gives_the_effect_of_its_starting_state() {
        use swtor_world::catalog::SPAWNED_FQN;
        let shown_in = |visual: &str, state: &str| {
            let entry = |on: bool| {
                object(if on {
                    vec![(0x4000_0004_950f_6072, Value::Int(1))]
                } else {
                    vec![]
                })
            };
            object(vec![
                (DYN_VISUAL, Value::Str(visual.into())),
                (
                    DYN_OBJECT_STATES,
                    Value::Map(
                        ["Start", "Storm"]
                            .map(|s| (Value::Str(s.into()), entry(s == state)))
                            .to_vec(),
                    ),
                ),
            ])
        };
        let row = object(vec![(SPAWNED_FQN, Value::Str("plc.sky".into()))]);
        let source = Records(HashMap::from([
            (
                "spn.lift".to_string(),
                record(vec![(SPAWNER_ROWS, Value::List(vec![row]))]),
            ),
            (
                "plc.sky".to_string(),
                record(vec![
                    (PLC_MODEL, Value::Str("dyn.sky".into())),
                    (PLC_START_STATE, Value::Str("Start".into())),
                ]),
            ),
            (
                "dyn.sky".to_string(),
                record(vec![(
                    DYN_OBJECT_LIST,
                    Value::List(vec![
                        shown_in("environments/sky_calm.fxspec", "Start"),
                        shown_in("environments/sky_storm.fxspec", "Storm"),
                        shown_in("/art/sky/ring.gr2", "Start"),
                    ]),
                )]),
            ),
        ]));
        let effects = spawner_effects(&source, &lift_spawner([0.0, -1700.0, 0.0], 0.0));
        assert_eq!(effects.len(), 1);
        assert_eq!(effects[0].spec, "environments/sky_calm.fxspec");
        assert_eq!(effects[0].position, [0.0, -1700.0, 0.0]);
        assert_eq!(effects[0].scale, [1.0; 3]);
    }

    /// An area with the placeable `plc.smoke` in two rooms, and another
    /// placeable. The effect is the second piece of the record.
    fn smoke_area() -> (swtor_world::areas::ParsedArea, Records) {
        use fmt_swtor::area::{Area, Instance, POSITION, Prop};
        let at = |id, asset, position| Instance {
            id,
            asset,
            props: vec![(POSITION, Prop::Vec3(position))],
        };
        let area = swtor_world::areas::ParsedArea {
            area_id: String::new(),
            area_bytes: vec![],
            area: Area {
                rooms: vec!["hall".into(), "bridge".into()],
                assets: vec![
                    (1, "\\spn\\smoke.spn_p".into()),
                    (2, "\\spn\\door.spn_p".into()),
                ],
                paths: vec![],
                name: String::new(),
                id: 0,
            },
            rooms: vec![
                (
                    "hall".into(),
                    Some(Ok(vec![
                        at(1, 1, [1.0, 0.0, 0.0]),
                        at(2, 2, [2.0, 0.0, 0.0]),
                    ])),
                ),
                ("bridge".into(), Some(Ok(vec![at(3, 1, [0.0, 0.0, 5.0])]))),
            ],
            room_schemes: vec![None, None],
        };
        let spawns = |what: &str| {
            use swtor_world::catalog::SPAWNED_FQN;
            let row = object(vec![(SPAWNED_FQN, Value::Str(what.into()))]);
            record(vec![(SPAWNER_ROWS, Value::List(vec![row]))])
        };
        let piece = |visual: &str, up: f32| {
            object(vec![
                (DYN_VISUAL, Value::Str(visual.into())),
                (DYN_POSITION, Value::Vec3([0.0, up, 0.0])),
            ])
        };
        let model = |name: &str| record(vec![(PLC_MODEL, Value::Str(name.into()))]);
        let pieces = |list| record(vec![(DYN_OBJECT_LIST, Value::List(list))]);
        let source = Records(HashMap::from([
            ("spn.smoke".to_string(), spawns("plc.smoke")),
            ("spn.door".to_string(), spawns("plc.door")),
            ("plc.smoke".to_string(), model("dyn.smoke")),
            ("plc.door".to_string(), model("dyn.door")),
            (
                "dyn.smoke".to_string(),
                pieces(vec![
                    piece("/art/pipe.gr2", 0.0),
                    piece("environments/smoke.fxspec", 0.3),
                ]),
            ),
            (
                "dyn.door".to_string(),
                pieces(vec![piece("/art/door.gr2", 0.0)]),
            ),
        ]));
        (area, source)
    }

    #[test]
    fn a_piece_that_is_an_effect_is_found_at_every_spawner_of_its_record() {
        let (area, source) = smoke_area();
        let (mut found, metas) = piece_effects_from(&area, &source);
        found.sort_by(|a, b| a.effect.position[0].total_cmp(&b.effect.position[0]));
        assert_eq!(found.len(), 2);
        for (piece, (room, want)) in found
            .iter()
            .zip([("bridge", [0.0, 3.0, 50.0]), ("hall", [10.0, 3.0, 0.0])])
        {
            assert_eq!((piece.room.as_str(), piece.number), (room, 2));
            assert_eq!(piece.record, "plc.smoke");
            assert_eq!(piece.piece, "environments/smoke.fxspec");
            assert_eq!(piece.effect.spec, "environments/smoke.fxspec");
            for (a, b) in piece.effect.position.iter().zip(want) {
                assert!((a - b).abs() < 1e-3, "{piece:?}");
            }
        }
        // Only records with an effect are described.
        assert_eq!(metas.keys().collect::<Vec<_>>(), ["plc.smoke"]);
    }

    #[test]
    fn a_row_states_its_distances_only_with_the_way_its_effect_ends() {
        let row = |lifetime: &str| {
            let map = |id: usize, key: u64, value| {
                (
                    DYN_SETTING_MAPS[id],
                    Value::Map(vec![(Value::Int(key as i64), value)]),
                )
            };
            object(vec![
                map(0, DYN_FX_LIFETIME, Value::Str(lifetime.into())),
                (
                    DYN_SETTING_MAPS[2],
                    Value::Map(vec![
                        (Value::Int(DYN_FX_AGAIN as i64), Value::Float(0.0)),
                        (Value::Int(DYN_FX_MAX_DISTANCE as i64), Value::Float(2.0)),
                    ]),
                ),
                map(3, DYN_FX_SPREAD, Value::Vec3([0.1, 0.0, 0.0])),
                map(4, DYN_FX_MUTE, Value::Bool(true)),
            ])
        };
        let rules = effect_rules(&row("1"));
        assert_eq!(
            (rules.again_s, rules.max_m, rules.mute),
            (0.0, Some(20.0), true)
        );
        assert!((rules.spread[0] - 1.0).abs() < 1e-6);
        assert_eq!(effect_rules(&row("")).max_m, None);
        // A row with no settings has the game's.
        assert_eq!(effect_rules(&object(vec![])).again_s, 5.0);
    }

    /// The effects the first Esseles scene turns on, read from the game's own
    /// data and compared with where the records place them.
    #[test]
    fn live_esseles_effect_pieces_stand_where_the_records_place_them() {
        let Some(install) =
            tor_vfs::Install::find().and_then(|root| tor_vfs::Install::open(&root).ok())
        else {
            eprintln!("skipped: no game install");
            return;
        };
        let catalog = swtor_world::catalog::PrototypeCatalog::new(&install);
        let source = swtor_world::catalog::InstallSource {
            catalog: &catalog,
            install: &install,
        };
        let area = swtor_world::areas::ParsedArea::read(&install, "4611686033507370314")
            .expect("the Esseles");
        let (all, metas) = piece_effects_from(&area, &source);
        // Whether the piece shows at first, and the places it stands at.
        let check = |record: &str,
                     number: usize,
                     spec: &str,
                     shows: bool,
                     want: &[[f32; 3]],
                     scale: f32| {
            let mut found: Vec<_> = all
                .iter()
                .filter(|p| p.record == record && p.number == number)
                .collect();
            found.sort_by(|a, b| b.effect.position[0].total_cmp(&a.effect.position[0]));
            assert_eq!(found.len(), want.len(), "{record} {number}: {found:?}");
            for (piece, want) in found.iter().zip(want) {
                assert!(piece.effect.spec.contains(spec), "{piece:?}");
                assert!((piece.effect.scale[0] - scale).abs() < 0.01, "{piece:?}");
                for (a, b) in piece.effect.position.iter().zip(want) {
                    assert!((a - b).abs() < 0.05, "{record} {number}: {piece:?}");
                }
                let meta = &metas[record];
                assert_eq!(
                    meta.shows_piece(&piece.piece, meta.start_state.as_deref()),
                    shows,
                    "{record} {number}"
                );
            }
        };
        let hallway = "plc.location.flashpoint.republic.act_one.capital.event.rep_lounge.\
                       vfx_damaged_hallway";
        let steam = "env_all_pipe_steam";
        let fire = "env_ald_damage_fire_02";
        check(hallway, 1, steam, false, &[[-61.78, -49.55, 109.44]], 1.142);
        check(hallway, 5, fire, false, &[[-38.77, -49.93, 115.34]], 2.306);
        check(hallway, 6, fire, false, &[[-60.73, -49.60, 130.51]], 2.306);
        check(
            "plc.location.flashpoint.generic.sfx.republic.ship_background_battle_off",
            1,
            "republic_ambient_battle",
            false,
            &[[-3.60, -15.57, 211.63]],
            0.767,
        );
        check(
            "plc.location.flashpoint.generic.env.ambient.rep_speaker_on",
            2,
            "cantina_music_test",
            true,
            &[[-70.99, -48.11, 124.06], [-130.52, -48.05, 92.82]],
            0.767,
        );
    }

    #[test]
    fn a_blank_path_name_moves_nothing() {
        let mut source = lift_records(Some(3), true);
        let row = object(vec![(
            SPAWN_ROW_PATHS,
            Value::List(vec![Value::Str(String::new())]),
        )]);
        source.0.insert(
            "spn.lift".into(),
            record(vec![(SPAWNER_ROWS, Value::List(vec![row]))]),
        );
        let spawners = [lift_spawner([10.0, 0.0, 0.0], 0.0)];
        for circular in [false, true] {
            let mut path = lift_path(1.0, circular);
            path.fqn.clear();
            let paths = [path];
            assert!(placeable_platforms(&source, &spawners, &paths).is_empty());
            assert!(placeable_loops(&source, &spawners, &paths).is_empty());
        }
    }

    #[test]
    fn only_open_paths_that_come_back_make_a_platform() {
        let spawners = [lift_spawner([10.0, 0.0, 0.0], 0.0)];
        let count = |style, circular| {
            let source = lift_records(style, false);
            placeable_platforms(&source, &spawners, &[lift_path(1.0, circular)]).len()
        };
        assert_eq!(count(None, false), 1);
        assert_eq!(count(Some(3), false), 1);
        assert_eq!(count(Some(4), false), 1);
        assert_eq!(count(Some(1), false), 0);
        assert_eq!(count(Some(5), false), 0);
        assert_eq!(count(Some(3), true), 0);
    }

    #[test]
    fn a_platforms_models_keep_their_place_on_it() {
        let source = lift_records(Some(3), true);
        let spawner = lift_spawner([10.0, 0.0, 0.0], 90.0);
        let lifts = placeable_platforms(&source, &[spawner], &[lift_path(1.0, false)]);
        let model = Arc::new(gr2::Model {
            kind: gr2::Kind::Model,
            bounds: Default::default(),
            meshes: vec![],
            materials: vec![],
            skeleton: vec![],
            attachments: vec![],
        });
        let placed = |x: f32| Placed {
            room: PLACEABLE_ROOM.into(),
            path: "/art/lift.gr2".into(),
            position: [x, 1.0, 0.0],
            scale: [1.0; 3],
            rotation: [0.0, 90.0, 0.0],
            model: model.clone(),
            tint: None,
            env_blend: None,
            casts_sun_shadow: true,
            casts_lamp_shadow: true,
        };
        let placement = |x: f32, role| PlaceablePlacement {
            record: "plc.lift".into(),
            spawned_by: Vec::new(),
            spawner_position: [x, 0.0, 0.0],
            role,
            initial_closed: false,
            initial_locked: false,
            piece: "/art/lift.gr2".into(),
            shown: true,
            changes: false,
            rig: false,
        };
        // A deck 2 m beside its spawner, its open-state twin, and a crate
        // of another spawner.
        let mut models = [placed(12.0), placed(12.0), placed(12.0)];
        let placements = [
            placement(10.0, VisualRole::DynamicProp),
            placement(10.0, VisualRole::OpenOnly),
            placement(11.0, VisualRole::Permanent),
        ];
        for _ in 0..2 {
            let made = mark_moving_models(&mut models, &placements, &[], &lifts);
            assert_eq!(made.len(), 2);
            assert!(made[0].solid && !made[1].solid);
            let up = made[0].path.at(23.0).then(made[0].local);
            assert!((up.translation - V3::new(12.0, 21.0, 0.0)).length() < 1e-3);
            assert!(
                up.rotation
                    .same_turn(placement_turn([0.0, 90.0, 0.0]), 1e-4)
            );
        }
        assert!(!blocks_walking(&models[0]) && !blocks_walking(&models[1]));
        assert_eq!(models[2].room, PLACEABLE_ROOM);
    }

    #[test]
    fn angles_give_back_the_same_turn() {
        for angles in [
            [0.0, 0.0, 0.0],
            [0.0, -90.0, 0.0],
            [0.0, 159.0, 0.0],
            [20.0, 45.0, -30.0],
            [-60.0, 170.0, 100.0],
            [10.0, -104.5, 180.0],
            [90.0, 30.0, 0.0],
            [-90.0, -120.0, 0.0],
        ] {
            let turn = placement_turn(angles);
            let back = placement_turn(placement_angles(turn));
            assert!(
                turn.same_turn(back, 1e-5),
                "{angles:?} -> {:?}",
                placement_angles(turn)
            );
        }
    }

    #[test]
    fn a_visual_shows_only_in_states_that_give_it_a_number() {
        let states = |normal: bool| {
            object(vec![(
                DYN_OBJECT_STATES,
                Value::Map(vec![
                    (
                        Value::Str("normal".into()),
                        object(if normal {
                            vec![(0x4000_0004_950f_6072, Value::Int(71))]
                        } else {
                            vec![]
                        }),
                    ),
                    (
                        Value::Str("upgrade".into()),
                        object(if normal {
                            vec![]
                        } else {
                            vec![(0x4000_0004_950f_6072, Value::Int(71))]
                        }),
                    ),
                ]),
            )])
        };
        assert!(shows_in(&states(true), Some("normal")));
        assert!(!shows_in(&states(true), Some("upgrade")));
        assert!(shows_in(&states(false), Some("Upgrade")));
        assert!(shows_in(&object(vec![]), Some("normal")));
    }

    struct MapSource(HashMap<String, Fields>);

    impl PrototypeSource for MapSource {
        fn fields_by_name(&self, name: &str) -> Result<Fields, String> {
            self.0
                .get(&name.to_ascii_lowercase())
                .cloned()
                .ok_or_else(|| format!("missing {name}"))
        }

        fn fields_and_name_by_id(&self, id: u64) -> Result<(String, Fields), String> {
            Err(format!("missing id {id:#x}"))
        }
    }

    fn fields_from(pairs: Vec<(u64, Value)>) -> Fields {
        Fields {
            header_ids: Vec::new(),
            class: 0,
            fields: pairs
                .into_iter()
                .map(|(id, value)| Field { id, kind: 0, value })
                .collect(),
        }
    }

    #[test]
    fn disturbed_state_and_per_state_visuals_resolve_door_frame_leaf_and_open_mesh() {
        let dyn_obj = |path: &str, closed: bool, open: bool| {
            let entry = |active: bool| {
                object(if active {
                    vec![(0x4000_0004_950f_6072, Value::Int(1))]
                } else {
                    vec![]
                })
            };
            object(vec![
                (DYN_VISUAL, Value::Str(path.into())),
                (
                    DYN_OBJECT_STATES,
                    Value::Map(vec![
                        (Value::Str("Closed".into()), entry(closed)),
                        (Value::Str("Open".into()), entry(open)),
                    ]),
                ),
            ])
        };

        let dyn_fields = fields_from(vec![
            (
                DYN_STATE_NAMES,
                Value::Map(vec![
                    (Value::Str("Closed".into()), Value::Int(1)),
                    (Value::Str("Open".into()), Value::Int(2)),
                ]),
            ),
            (
                DYN_OBJECT_LIST,
                Value::List(vec![
                    dyn_obj("/art/doors/frame.gr2", true, true),
                    dyn_obj("/art/doors/leaf_closed.gr2", true, false),
                    dyn_obj("/art/doors/leaf_open.gr2", false, true),
                ]),
            ),
        ]);

        let plc_fields = fields_from(vec![
            (PLC_MODEL, Value::Str("dyn.test.airlock".into())),
            (PLC_START_STATE, Value::Str("Closed".into())),
            (PLC_DISTURBED_STATE, Value::Str("Open".into())),
        ]);

        let mut map = HashMap::new();
        map.insert("dyn.test.airlock".into(), dyn_fields);
        let source = MapSource(map);

        let spec = dynamic_placeable_spec(&source, &plc_fields);
        assert_eq!(spec.start_state.as_deref(), Some("Closed"));
        assert_eq!(spec.disturbed_state.as_deref(), Some("Open"));
        assert_eq!(spec.initial_state(), Some("Closed"));

        let closed_vis = placeable_visuals_for_state(&source, &plc_fields, None).unwrap();
        assert_eq!(
            closed_vis
                .iter()
                .map(|v| v.path.as_str())
                .collect::<Vec<_>>(),
            vec!["/art/doors/frame.gr2", "/art/doors/leaf_closed.gr2"]
        );

        let open_vis = placeable_visuals_for_state(&source, &plc_fields, Some("Open")).unwrap();
        assert_eq!(
            open_vis.iter().map(|v| v.path.as_str()).collect::<Vec<_>>(),
            vec!["/art/doors/frame.gr2", "/art/doors/leaf_open.gr2"]
        );

        let (roles, initial_closed, initial_locked) =
            role_visuals_for_placeable(&source, "plc.generic.door.airlock", &plc_fields).unwrap();
        assert!(initial_closed);
        assert!(!initial_locked);
        assert_eq!(
            roles
                .iter()
                .map(|p| (p.visual.path.as_str(), p.role))
                .collect::<Vec<_>>(),
            vec![
                ("/art/doors/frame.gr2", VisualRole::Permanent),
                ("/art/doors/leaf_closed.gr2", VisualRole::ClosedOnly),
                ("/art/doors/leaf_open.gr2", VisualRole::OpenOnly),
            ]
        );
    }

    #[test]
    fn a_doors_control_panel_is_a_switch_and_not_a_door() {
        for switch in [
            "plc.tython.high_tech_savages.cache_door_panel",
            "plc.x.security_door_control_panel_2",
            "plc.x.holding_pens_gate_console_3_inner",
            "plc.x.warehouse_door_interior_terminal",
            "plc.x.lasergate_controls_room1",
        ] {
            assert!(is_switch_record(switch), "{switch}");
            assert!(!is_door_record(switch), "{switch}");
            assert!(!is_barrier_record(switch), "{switch}");
        }
        for door in [
            "plc.tython.high_tech_savages.cache_door",
            "plc.x.control_room_door",
            "plc.x.station_door_control_room",
            "plc.x.terminal_door",
            "plc.x.kephess_control_panel_gate",
        ] {
            assert!(!is_switch_record(door), "{door}");
            assert!(is_door_record(door), "{door}");
        }
    }

    #[test]
    fn blocks_walking_and_state_is_closed_cover_toggleable_doors_and_barriers() {
        let model = Arc::new(gr2::Model {
            kind: gr2::Kind::Model,
            bounds: gr2::Bounds::default(),
            meshes: Vec::new(),
            materials: Vec::new(),
            skeleton: Vec::new(),
            attachments: Vec::new(),
        });
        let placed_in = |room: &str| Placed {
            room: room.into(),
            path: "/art/doors/leaf.gr2".into(),
            position: [0.0; 3],
            scale: [1.0; 3],
            rotation: [0.0; 3],
            model: model.clone(),
            tint: None,
            env_blend: None,
            casts_sun_shadow: true,
            casts_lamp_shadow: true,
        };
        assert!(blocks_walking(&placed_in(FIXED_PLACEABLE_ROOM)));
        assert!(blocks_walking(&placed_in(TOGGLEABLE_PLACEABLE_ROOM)));
        assert!(!blocks_walking(&placed_in(PLACEABLE_ROOM)));
        assert!(!blocks_walking(&placed_in(MOVING_PLACEABLE_ROOM)));
        assert!(!blocks_walking(&placed_in(ALT_PLACEABLE_ROOM)));
        assert!(blocks_walking(&placed_in(SOLID_PLACEABLE_ROOM)));

        assert_eq!(state_is_closed_for("plc.door.x", "Open"), Some(false));
        assert_eq!(state_is_closed_for("plc.door.x", "Disturbed"), Some(false));
        assert_eq!(state_is_closed_for("plc.door.x", "Destroyed"), Some(false));
        assert_eq!(state_is_closed_for("plc.door.x", "Inactive"), Some(false));
        assert_eq!(state_is_closed_for("plc.door.x", "Hidden"), Some(false));
        assert_eq!(state_is_closed_for("plc.door.x", "FusionCut"), Some(false));
        assert_eq!(state_is_closed_for("plc.door.x", "Closed"), Some(true));
        assert_eq!(state_is_closed_for("plc.door.x", "Locked"), Some(true));
        assert_eq!(state_is_closed_for("plc.door.x", "Active"), Some(true));
        assert_eq!(state_is_closed_for("plc.barrier.x", "On"), Some(true));
        assert_eq!(state_is_closed_for("plc.barrier.x", "Off"), Some(false));
        assert_eq!(
            state_is_closed_for(
                "plc.location.flashpoint.republic.act_one.capital.object.repship_smalldoor_lounge",
                "On"
            ),
            Some(true)
        );
        assert_eq!(
            state_is_closed_for(
                "plc.location.flashpoint.republic.act_one.capital.object.repship_smalldoor_lounge",
                "Off"
            ),
            Some(false)
        );
        assert_eq!(
            state_is_closed_for(
                "plc.location.flashpoint.republic.act_one.capital.object.repship_largedoor_lasergate",
                "Off"
            ),
            Some(false)
        );
    }

    #[test]
    fn gathering_nodes_tag_all_four_skills_and_roll_grade_materials() {
        use crate::crafting::CrewSkill;
        use crate::item_catalog::{ItemCatalog, ItemCatalogEntry, ItemCategory, level_band};

        assert_eq!(
            gathering_skill_of("plc.gathering.scavenging.grade_1_desh", None),
            Some(CrewSkill::Scavenging)
        );
        assert_eq!(
            gathering_skill_of("plc.gathering.archaeology.crystal_node", None),
            Some(CrewSkill::Archaeology)
        );
        assert_eq!(
            gathering_skill_of("plc.gathering.bioanalysis.plant_01", None),
            Some(CrewSkill::Bioanalysis)
        );
        assert_eq!(
            gathering_skill_of("plc.gathering.slicing.security_safe", None),
            Some(CrewSkill::Slicing)
        );
        assert_eq!(
            gathering_skill_of("plc.vendor.scavenging_supplies", None),
            None
        );
        assert_eq!(gathering_skill_of("plc.door.slicing_vault", None), None);

        let mut catalog = ItemCatalog::default();
        catalog.insert_entry(ItemCatalogEntry {
            id: 5001,
            fqn: "itm.craft.scavenging.desh".into(),
            level: 6,
            quality: 2,
            binding_rule: 0,
            value: 10,
            slot_types: Vec::new(),
            armor_spec: None,
            weapon_spec: None,
            appearance_spec: None,
            icon: String::new(),
            category: Some(ItemCategory::CraftingMat),
            level_band: level_band(6),
            world_drop_eligible: true,
        });
        catalog.insert_entry(ItemCatalogEntry {
            id: 5002,
            fqn: "itm.craft.scavenging.durasteel".into(),
            level: 36,
            quality: 2,
            binding_rule: 0,
            value: 50,
            slot_types: Vec::new(),
            armor_spec: None,
            weapon_spec: None,
            appearance_spec: None,
            icon: String::new(),
            category: Some(ItemCategory::CraftingMat),
            level_band: level_band(36),
            world_drop_eligible: true,
        });

        let rolled = harvest_materials_for_grade(&catalog, CrewSkill::Scavenging, 1, 4, 12345);
        assert_eq!(rolled.len(), 4);
        assert!(rolled.iter().all(|e| e.id == 5001));

        let rolled_g5 = harvest_materials_for_grade(&catalog, CrewSkill::Scavenging, 5, 3, 99);
        assert_eq!(rolled_g5.len(), 3);
        assert!(rolled_g5.iter().all(|e| e.id == 5002));
    }

    #[test]
    fn placeable_meta_decodes_lifecycle_and_dyn_state_maps() {
        let dyn_fields = fields_from(vec![
            (
                DYN_OBJECT_LIST,
                Value::List(vec![
                    object(vec![
                        (DYN_VISUAL, Value::Str("/art/door/closed.gr2".into())),
                        (
                            DYN_OBJECT_STATES,
                            Value::Map(vec![
                                (
                                    Value::Str("Closed".into()),
                                    object(vec![(0x4000_0004_950f_6072, Value::Int(1))]),
                                ),
                                (Value::Str("Open".into()), object(vec![])),
                            ]),
                        ),
                    ]),
                    object(vec![(DYN_VISUAL, Value::Str("/art/door/frame.gr2".into()))]),
                ]),
            ),
            (
                DYN_USABLE_STATES,
                Value::Map(vec![
                    (Value::Str("Closed".into()), Value::Bool(true)),
                    (Value::Str("Open".into()), Value::Bool(false)),
                ]),
            ),
            (
                DYN_SCANNABLE_STATES,
                Value::Map(vec![
                    (Value::Str("Closed".into()), Value::Bool(false)),
                    (Value::Str("Open".into()), Value::Bool(true)),
                ]),
            ),
            (
                DYN_STATE_TO_DOOR_ENUM,
                Value::Map(vec![
                    (Value::Str("Closed".into()), Value::Enum(2)),
                    (Value::Str("Open".into()), Value::Enum(1)),
                ]),
            ),
        ]);

        let plc_fields = fields_from(vec![
            (PLC_MODEL, Value::Str("dyn.test.meta_door".into())),
            (PLC_ALWAYS_VISIBLE, Value::Bool(true)),
            (PLC_DESPAWN_ON_USE, Value::Bool(true)),
            (PLC_DESPAWN_TIME, Value::Time(5000)),
            (PLC_DISABLE_ON_USE, Value::Bool(true)),
            (PLC_DISABLE_FOR_TIME, Value::Bool(true)),
            (PLC_DISABLE_TIME, Value::Time(12000)),
            (PLC_START_STATE, Value::Str("Closed".into())),
            (PLC_DISTURBED_STATE, Value::Str("Opening".into())),
            (PLC_END_STATE, Value::Str("Open".into())),
        ]);

        let mut map = HashMap::new();
        map.insert("dyn.test.meta_door".into(), dyn_fields);
        let source = MapSource(map);

        let meta = placeable_meta(&source, &plc_fields);
        assert!(meta.always_visible);
        assert!(meta.despawn_on_use);
        assert_eq!(meta.despawn_time_ms, Some(5000));
        assert!(meta.disable_on_use);
        assert!(meta.disable_for_time);
        assert_eq!(meta.disable_time_ms, Some(12000));
        assert_eq!(meta.start_state.as_deref(), Some("Closed"));
        assert_eq!(meta.disturbed_state.as_deref(), Some("Opening"));
        assert_eq!(meta.end_state.as_deref(), Some("Open"));

        assert_eq!(meta.piece_states.len(), 2);
        assert!(meta.piece_states[0].shows_in_state("Closed"));
        assert!(!meta.piece_states[0].shows_in_state("Open"));
        assert!(meta.piece_states[1].shows_in_state("Open"));

        assert_eq!(meta.usable_states.get("closed"), Some(&true));
        assert_eq!(meta.usable_states.get("open"), Some(&false));
        assert_eq!(meta.scannable_states.get("closed"), Some(&false));
        assert_eq!(meta.scannable_states.get("open"), Some(&true));
        assert_eq!(meta.door_states.get("closed"), Some(&2));
        assert_eq!(meta.door_states.get("open"), Some(&1));
    }
}
