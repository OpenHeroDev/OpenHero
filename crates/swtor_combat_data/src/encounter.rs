//! One encounter's arena, built from the install: who stands where, and the
//! sim's abilities built from each combatant's own records.
//!
//! `combat::definition` turns a record into a `sim::AbilityDef`; this module
//! assembles those definitions and the units that use them into the
//! `sim::World` one encounter runs in. The arena is data: a combatant's
//! placement, the caster its numbers are read for (table key, level and bonus
//! damage), its unit (hit points, stats, resource pool and brain) and the
//! records it fights with. An area's own spawners post the enemies: their
//! positions come from the spawner anchors and their `npc.` records from the
//! spawner rows, and the player stands at the area's arrival point, so both
//! sides of a real encounter sit where the install puts them (`from_area`).
//! What no
//! field names yet — an NPC's hit points, stats and ability list — is the
//! encounter's plan (`[verify]`), and any record source builds the world, so
//! tests run it on their own records.
//!
//! Nothing about a cast is invented either: the caller gives each choice its
//! [`Shape`] (GCD, activation, interruptibility), because no field names
//! those yet.

use crate::abilities::Ability;
use crate::combat::{self, Caster, Keys, Shape, Tables};
use fmt_swtor::area::Area;
use fmt_swtor::gom::known;
use play::{AbilityId, EntityId};
use std::collections::{BTreeSet, HashMap};
use swtor_world::catalog::{
    PrototypeSource, SPAWNED_FQN, SPAWNER_ROWS, as_text, field, object_field, rows,
    spawner_fields_from,
};
use swtor_world::spawners::{GR2_TO_METRES, Spawner, SpawnerKind};

/// The first id an enemy posted from a spawner takes; they run on from there
/// in the order the spawners are given. The player's id is the caller's (the
/// viewer's is 1, as the practice arena's).
pub const FIRST_ENEMY: u32 = 10;

/// One ability a combatant fights with: the install's `abl.…` name, and the
/// shape the caller chose for it.
#[derive(Debug, Clone, PartialEq)]
pub struct Choice {
    pub ability: String,
    pub shape: Shape,
}

impl Choice {
    /// A choice with the builder's default shape: instant, on the GCD, not
    /// interruptible.
    pub fn new(ability: impl Into<String>) -> Choice {
        Choice {
            ability: ability.into(),
            shape: Shape::default(),
        }
    }
}

/// One combatant in the arena: its unit, the caster its numbers are read for,
/// and the abilities it fights with.
#[derive(Debug, Clone, PartialEq)]
pub struct Combatant {
    /// The record it stands for (`npc.…`), when a spawner posted it.
    pub record: Option<String>,
    pub unit: sim::Unit,
    pub caster: Caster,
    pub abilities: Vec<Choice>,
}

/// One encounter's arena: its combatants, exactly one of them the player
/// (the unit that is not hostile).
#[derive(Debug, Clone, PartialEq)]
pub struct Arena {
    pub combatants: Vec<Combatant>,
}

impl Arena {
    /// The player's combatant, when the arena names exactly one.
    pub fn player(&self) -> Option<&Combatant> {
        let mut players = self.combatants.iter().filter(|c| !c.unit.hostile);
        let first = players.next()?;
        players.next().is_none().then_some(first)
    }
}

/// Runtime wave, max-alive cap, and band state for an encounter instance.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EncounterWaveState {
    pub encounter_fqn: String,
    pub max_alive: Option<usize>,
    pub active_wave: i64,
    pub band: Option<u32>,
}

impl EncounterWaveState {
    pub fn new(
        encounter_fqn: impl Into<String>,
        max_alive: Option<usize>,
        band: Option<u32>,
    ) -> Self {
        Self {
            encounter_fqn: encounter_fqn.into(),
            max_alive,
            active_wave: 0,
            band,
        }
    }

    pub fn can_spawn_more(&self, living_count: usize) -> bool {
        self.max_alive.is_none_or(|cap| living_count < cap)
    }

    pub fn advance_wave(&mut self) -> i64 {
        self.active_wave += 1;
        self.active_wave
    }

    pub fn reset(&mut self) {
        self.active_wave = 0;
    }
}

/// Filters encounter `postings` by optional encounter `band` (`0x7f39e1ff`)
/// and `max_alive` cap.
pub fn filter_postings_by_cap_and_band(
    postings: Vec<Posting>,
    max_alive: Option<usize>,
    band: Option<u32>,
    posting_band: impl Fn(&Posting) -> Option<u32>,
) -> Vec<Posting> {
    let mut out: Vec<Posting> = postings
        .into_iter()
        .filter(|p| band.is_none_or(|b| posting_band(p) == Some(b)))
        .collect();
    if let Some(cap) = max_alive {
        out.truncate(cap);
    }
    out
}

/// The built encounter: the world it runs in, the player and every enemy.
#[derive(Debug, Clone)]
pub struct Encounter {
    pub world: sim::World,
    pub player: EntityId,
    pub enemies: Vec<EntityId>,
}

/// A spawner's anchor in the sim's own space: the area files keep metres
/// with y up (the models' unit), and the sim keeps centimetres with z up and
/// +y forward. The viewer converts through its Bevy vectors the same way;
/// this does it without a window.
fn sim_position(metres: [f32; 3]) -> [i32; 3] {
    let [x, y, z] = metres;
    [
        (x * 100.0).round() as i32,
        (-z * 100.0).round() as i32,
        (y * 100.0).round() as i32,
    ]
}

/// The area's arrival point in the sim's own space: the first point of the
/// path the game enters the area by, in the files' 10 m units with y up,
/// turned into centimetres with z up and +y forward (as a spawner's anchor
/// is). The point's rotation is not used, because the sim's units have no
/// facing yet.
pub fn arrival_position(area: &Area) -> Option<[i32; 3]> {
    let point = area.arrival()?.points.first()?;
    Some(sim_position(
        point.position.map(|axis| axis * GR2_TO_METRES),
    ))
}

/// The `npc.` record a creature spawner's own rows name, or why none is.
/// An encounter path is followed through its slot first, by
/// [`spawner_fields_from`], so this never matches a name by hand.
pub fn posted_record(source: &dyn PrototypeSource, spawner: &Spawner) -> Result<String, String> {
    let fields = spawner_fields_from(source, spawner)?;
    let list =
        field(&fields, SPAWNER_ROWS).ok_or_else(|| "its spawner record has no rows".to_string())?;
    for row in rows(list) {
        if let Some(record) = object_field(row, SPAWNED_FQN)
            .and_then(as_text)
            .filter(|record| record.starts_with("npc."))
        {
            return Ok(record.to_string());
        }
    }
    Err("its spawner rows name no npc record".to_string())
}

/// One enemy an area's spawners post, before a profile names its numbers:
/// the spawner that placed it, the `npc.` record its rows name, and its
/// anchor in the sim's centimetres.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Posting {
    pub spawner: String,
    pub record: String,
    pub position: [i32; 3],
}

/// The enemies an area's spawners post, and what could not be read: every
/// creature spawner's own rows are followed to the `npc.` record they name
/// (an encounter path through its slot first), and its anchor is turned into
/// the sim's space. A placeable is not an enemy; a creature whose rows cannot
/// be read or name no npc is reported rather than guessed. This is the walk
/// [`from_spawners`] takes, and `tor arena` prints it, so it can be checked
/// on a real install without a viewer.
pub fn postings(source: &dyn PrototypeSource, spawners: &[Spawner]) -> (Vec<Posting>, Vec<String>) {
    let mut posted = Vec::new();
    let mut problems = Vec::new();
    for spawner in spawners {
        if spawner.kind != SpawnerKind::Creature {
            continue;
        }
        match posted_record(source, spawner) {
            Ok(record) => posted.push(Posting {
                spawner: spawner.name.clone(),
                record,
                position: sim_position(spawner.position),
            }),
            Err(error) => problems.push(format!("{}: {error}", spawner.name)),
        }
    }
    (posted, problems)
}

/// Builds the enemies an area's spawners post, around the player given:
/// every creature spawner becomes the combatant whose `record` its own
/// spawner rows name, at the spawner's anchor (metres to the sim's own
/// centimetres), with an id of its own and its brain's home there. A
/// placeable is not a combatant; a creature whose rows cannot be read, or
/// whose record no profile names, is named in the notes rather than guessed.
///
/// A profile is a [`Combatant`] used as a template: its `record` is the
/// `npc.…` name, and its unit's hit points, stats, pool, pace, brain and
/// abilities are kept; the unit's id, position and brain home come from the
/// spawner, and enemies are numbered from [`FIRST_ENEMY`] in spawner order.
/// No field names an NPC's hit points or ability list yet (`[verify]`), so
/// those numbers are the encounter's plan, not the install's.
pub fn from_spawners(
    source: &dyn PrototypeSource,
    spawners: &[Spawner],
    player: Combatant,
    profiles: &[Combatant],
) -> (Arena, Vec<String>) {
    let (posted, mut notes) = postings(source, spawners);
    let mut combatants = vec![player];
    let mut missing: BTreeSet<String> = BTreeSet::new();
    for enemy in posted {
        let Some(profile) = profiles.iter().find(|profile| {
            profile
                .record
                .as_deref()
                .is_some_and(|named| named.eq_ignore_ascii_case(&enemy.record))
        }) else {
            missing.insert(enemy.record);
            continue;
        };
        let id = EntityId(FIRST_ENEMY + (combatants.len() as u32 - 1));
        let mut unit = profile.unit.clone();
        unit.id = id;
        unit.position = enemy.position;
        unit.target = None;
        // The activation state remembers which unit it belongs to.
        unit.caster = swtor_prep::combat::Caster::new(id.0);
        if let Some(brain) = &mut unit.brain {
            brain.home = enemy.position;
        }
        combatants.push(Combatant {
            record: Some(enemy.record),
            unit,
            caster: profile.caster,
            abilities: profile.abilities.clone(),
        });
    }
    for record in missing {
        notes.push(format!(
            "{record}: no profile names it; its spawners are left out"
        ));
    }
    if profiles.iter().any(|profile| profile.record.is_none()) {
        notes.push("a profile has no record; profiles are matched by it".to_string());
    }
    (Arena { combatants }, notes)
}

/// One encounter's arena from an area: the player stands at the area's own
/// arrival point ([`arrival_position`]), and the enemies are the ones its
/// spawners post ([`from_spawners`]). An area with no arrival point keeps
/// the player where it was and says so in the notes.
pub fn from_area(
    source: &dyn PrototypeSource,
    area: &Area,
    spawners: &[Spawner],
    player: Combatant,
    profiles: &[Combatant],
) -> (Arena, Vec<String>) {
    let mut player = player;
    let mut notes = Vec::new();
    match arrival_position(area) {
        Some(at) => player.unit.position = at,
        None => {
            notes.push("the area has no arrival point; the player keeps its own place".to_string())
        }
    }
    let (arena, spawner_notes) = from_spawners(source, spawners, player, profiles);
    notes.extend(spawner_notes);
    (arena, notes)
}

/// Builds an arena's world from records: each combatant's abilities are read
/// and built by `combat::definition` (the record's cooldown, cost, range and
/// damage or heal, at its caster's table key and level), the units are placed
/// as the arena has them, and each ability sits in the world once.
///
/// Problems are returned rather than skipped: a record that cannot be read, a
/// table row a key lacks, two combatants who build one ability differently
/// (the sim keeps one definition per ability id), or an arena without exactly
/// one player.
pub fn build(
    source: &dyn PrototypeSource,
    arena: &Arena,
    keys: &Keys,
    kinds: &known::ActionKinds,
) -> Result<Encounter, Vec<String>> {
    let mut problems = Vec::new();
    if arena.player().is_none() {
        problems.push("an arena needs exactly one player (a unit that is not hostile)".to_string());
    }
    // A table that could not be read needs no separate problem: an ability
    // that needs its row fails below, naming the key and level.
    let (tables, _) = Tables::read(source);
    let mut defs: Vec<sim::AbilityDef> = Vec::new();
    let mut built: HashMap<AbilityId, (sim::AbilityDef, Caster)> = HashMap::new();
    for member in &arena.combatants {
        for choice in &member.abilities {
            let id = play::rotation::ability(&choice.ability);
            let def = source.fields_by_name(&choice.ability).and_then(|fields| {
                let a = Ability::from_record_with(&choice.ability, &fields, kinds);
                combat::definition(&a, &tables, keys, member.caster, choice.shape)
            });
            let def = match def {
                Ok(def) => def,
                Err(error) => {
                    problems.push(format!("{}: {error}", choice.ability));
                    continue;
                }
            };
            match built.get(&id) {
                Some((first, caster)) if *first != def => problems.push(format!(
                    "{} is built two different ways (level {} and {}, bonus damage {} and {}, or a different shape); the sim holds one definition per ability id",
                    choice.ability, caster.level, member.caster.level, caster.bonus_damage, member.caster.bonus_damage
                )),
                Some(_) => {}
                None => {
                    built.insert(id, (def.clone(), member.caster));
                    defs.push(def);
                }
            }
        }
    }
    if !problems.is_empty() {
        return Err(problems);
    }
    let mut world = sim::World::default();
    world.abilities = defs;
    let mut player = None;
    let mut enemies = Vec::new();
    for member in &arena.combatants {
        if member.unit.hostile {
            enemies.push(member.unit.id);
        } else if player.is_none() {
            player = Some(member.unit.id);
        }
        world.units.push(member.unit.clone());
    }
    Ok(Encounter {
        world,
        player: player.expect("checked above"),
        enemies,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use fmt_swtor::area::{Area, Path, PathPoint};
    use fmt_swtor::gom::fields::{Field, Fields, Value};
    use fmt_swtor::math::Quat;
    use std::collections::HashMap;
    use swtor_prep::combat::Pool;
    use swtor_prep::stats::NpcRank;
    use swtor_world::catalog::{ENCOUNTER_SPAWNERS, SPAWNED_ID};
    use swtor_world::spawners::EncounterSlot;

    // The fields an ability's record holds its numbers in
    // (`fmt_swtor::gom::known`, checked on real abilities).
    const COOLDOWN: u64 = 0x4000_0000_3d2e_41ff;
    const FORCE_COST: u64 = 0x4000_0000_3d2e_421c;
    const RANGE: u64 = 0x4000_0000_3d2e_4220;
    /// An action type that heals, named only by this test: the reader claims
    /// none until `tor ability --actions` finds the real one.
    const HEALS: i64 = 92;

    fn levels(base: i64) -> Value {
        Value::Map(
            (1..=5)
                .map(|level| (Value::Int(level), Value::Int(base * level)))
                .collect(),
        )
    }

    fn table_fields(rows: &[(i64, i64)]) -> Fields {
        Fields {
            header_ids: vec![],
            class: 0,
            fields: vec![Field {
                id: 1,
                kind: 8,
                value: Value::Map(
                    rows.iter()
                        .map(|(key, base)| (Value::Int(*key), levels(*base)))
                        .collect(),
                ),
            }],
        }
    }

    fn action(kind: i64) -> Value {
        let params = Value::Map(vec![
            (Value::Int(known::PARAM_COEFFICIENT), Value::Float(1.0)),
            (
                Value::Int(known::PARAM_STANDARD_HEALTH_MIN),
                Value::Float(0.1),
            ),
            (
                Value::Int(known::PARAM_STANDARD_HEALTH_MAX),
                Value::Float(0.2),
            ),
        ]);
        Value::List(vec![Value::Object(vec![
            Field {
                id: known::ACTION_TYPE,
                kind: 0,
                value: Value::Enum(kind),
            },
            Field {
                id: known::FLOAT_PARAMS,
                kind: 0,
                value: params,
            },
        ])])
    }

    fn record(kind: i64, numbers: &[(u64, Value)]) -> Fields {
        let mut fields = vec![Field {
            id: known::EFFECTS,
            kind: 0,
            value: action(kind),
        }];
        fields.extend(numbers.iter().map(|(id, value)| Field {
            id: *id,
            kind: 0,
            value: value.clone(),
        }));
        Fields {
            header_ids: vec![],
            class: 0,
            fields,
        }
    }

    fn fields(entries: Vec<(u64, Value)>) -> Fields {
        Fields {
            header_ids: vec![],
            class: 0,
            fields: entries
                .into_iter()
                .map(|(id, value)| Field { id, kind: 0, value })
                .collect(),
        }
    }

    /// One spawner row, as the install keeps them: the record it posts.
    fn spawner_row(record: &str) -> Value {
        Value::Object(vec![
            Field {
                id: SPAWNED_FQN,
                kind: 0,
                value: Value::Str(record.into()),
            },
            Field {
                id: SPAWNED_ID,
                kind: 0,
                value: Value::Ref(0xe000_0000_0000_0201),
            },
        ])
    }

    struct Fixture(HashMap<String, Fields>);

    impl PrototypeSource for Fixture {
        fn fields_by_name(&self, name: &str) -> Result<Fields, String> {
            self.0
                .get(name)
                .cloned()
                .ok_or_else(|| format!("no fixture {name}"))
        }
        fn fields_and_name_by_id(&self, id: u64) -> Result<(String, Fields), String> {
            Err(format!("no fixture id {id:#x}"))
        }
    }

    fn fixture() -> Fixture {
        Fixture(HashMap::from([
            (
                known::STANDARD_DAMAGE.to_string(),
                table_fields(&[(3, 100), (7, 200)]),
            ),
            (
                known::STANDARD_HEALING.to_string(),
                table_fields(&[(3, 150), (7, 300)]),
            ),
            (
                "abl.fixture.hit/2/1".to_string(),
                record(
                    known::ACTION_DAMAGE,
                    &[
                        (COOLDOWN, Value::Float(15.0)),
                        (FORCE_COST, Value::Float(20.0)),
                        (RANGE, Value::Float(3.0)),
                    ],
                ),
            ),
            ("abl.fixture.mend/2/1".to_string(), record(HEALS, &[])),
            (
                "spn.fixture.guard".to_string(),
                fields(vec![(
                    SPAWNER_ROWS,
                    Value::List(vec![spawner_row("npc.fixture.guard")]),
                )]),
            ),
            (
                "enc.fixture.crew".to_string(),
                fields(vec![(
                    ENCOUNTER_SPAWNERS,
                    Value::Map(vec![(
                        Value::Str("GUARD".into()),
                        Value::Str("spn.fixture.guard".into()),
                    )]),
                )]),
            ),
            (
                "spn.fixture.empty".to_string(),
                fields(vec![(SPAWNER_ROWS, Value::List(vec![]))]),
            ),
            (
                "spn.fixture.plain".to_string(),
                fields(vec![(
                    SPAWNER_ROWS,
                    Value::List(vec![spawner_row("plc.fixture.door")]),
                )]),
            ),
        ]))
    }

    fn keyed() -> Keys {
        Keys {
            player: 3,
            ..Keys::default()
        }
    }

    fn player() -> Caster {
        Caster {
            off_hand: None,
            attacker: combat::Attacker::Player,
            level: 50,
            bonus_damage: 0.0,
            weapon: None,
        }
    }

    fn foe() -> Caster {
        Caster {
            off_hand: None,
            attacker: combat::Attacker::Rank(NpcRank::Standard),
            level: 50,
            bonus_damage: 0.0,
            weapon: None,
        }
    }

    fn me() -> Combatant {
        Combatant {
            record: None,
            unit: sim::Unit::new(EntityId(1), 300_000, [0, 0, 0], false),
            caster: player(),
            abilities: vec![Choice::new("abl.fixture.hit/2/1")],
        }
    }

    /// What the fixture's guard fights with. The hit points, pool, stats and
    /// abilities are the plan's, as no field names an NPC's yet.
    fn guard() -> Combatant {
        let mut unit = sim::Unit::new(EntityId(0), 60_000, [0, 0, 0], true);
        unit.resource = Pool::new(0, 1_000, 0, 0);
        unit.brain = Some(sim::ai::Brain::new(
            [0, 0, 0],
            vec![play::rotation::ability("abl.fixture.hit/2/1")],
            400,
        ));
        Combatant {
            record: Some("npc.fixture.guard".into()),
            unit,
            caster: foe(),
            abilities: vec![Choice::new("abl.fixture.hit/2/1")],
        }
    }

    /// An area with one arrival path, in the files' own units.
    fn area(position: [f32; 3]) -> Area {
        Area {
            rooms: vec![],
            assets: vec![],
            paths: vec![Path {
                id: 1,
                name: "Arrival".into(),
                fqn: String::new(),
                color: [0.0; 4],
                circular: false,
                smooth: false,
                points: vec![PathPoint {
                    id: 1,
                    position,
                    rotation: [0.0; 3],
                    properties: String::new(),
                }],
            }],
            name: "Fixture".into(),
            id: 1,
        }
    }

    fn spawner(name: &str, fqn: &str, kind: SpawnerKind, position: [f32; 3]) -> Spawner {
        Spawner {
            name: name.into(),
            path: format!("{name}.spn_c"),
            fqn: fqn.into(),
            kind,
            encounter: None,
            encounter_instance: None,
            position,
            rotation: Quat::IDENTITY,
        }
    }

    fn arena(player_ability: &str, enemy_ability: &str) -> Arena {
        let spell = play::rotation::ability(enemy_ability);
        let mut enemy = sim::Unit::new(EntityId(10), 60_000, [300, 400, 0], true);
        enemy.brain = Some(sim::ai::Brain::new([300, 400, 0], vec![spell], 400));
        let mut player = me();
        player.abilities = vec![Choice::new(player_ability)];
        Arena {
            combatants: vec![
                player,
                Combatant {
                    record: None,
                    unit: enemy,
                    caster: foe(),
                    abilities: vec![Choice::new(enemy_ability)],
                },
            ],
        }
    }

    #[test]
    fn an_arena_places_its_combatants_and_builds_their_abilities() {
        let arena = arena("abl.fixture.hit/2/1", "abl.fixture.hit/2/1");
        let encounter = build(&fixture(), &arena, &keyed(), &known::ActionKinds::default())
            .expect("the arena builds");
        assert_eq!(encounter.player, EntityId(1));
        assert_eq!(encounter.enemies, vec![EntityId(10)]);
        assert_eq!(encounter.world.units.len(), 2);
        assert_eq!(
            encounter.world.unit(EntityId(10)).unwrap().position,
            [300, 400, 0]
        );
        assert!(
            encounter.world.unit(EntityId(10)).unwrap().brain.is_some(),
            "the enemy keeps its brain"
        );
        assert_eq!(
            encounter.world.abilities.len(),
            1,
            "one ability read once, though both sides use it"
        );
        let def = encounter
            .world
            .ability(play::rotation::ability("abl.fixture.hit/2/1"))
            .expect("the built ability");
        assert_eq!(def.cooldown, 15_000);
        assert_eq!(def.cost, 2_000, "20 Force in hundredths");
        assert_eq!(def.range, 3_000, "3 units of 10 m is 30 m");
        assert_eq!(def.damage, 3_000, "level 2's 0.1..0.2 of 200, middled");
    }

    #[test]
    fn two_casters_who_build_one_ability_differently_are_refused() {
        let mut arena = arena("abl.fixture.hit/2/1", "abl.fixture.hit/2/1");
        arena.combatants[1].caster.bonus_damage = 100.0;
        let error = build(&fixture(), &arena, &keyed(), &known::ActionKinds::default())
            .expect_err("one id, two definitions");
        assert!(
            error.iter().any(|p| p.contains("two different ways")),
            "{error:?}"
        );
    }

    #[test]
    fn a_record_that_cannot_be_read_is_named() {
        let arena = arena("abl.missing", "abl.fixture.hit/2/1");
        let error = build(&fixture(), &arena, &keyed(), &known::ActionKinds::default())
            .expect_err("no such record");
        assert!(error.iter().any(|p| p.contains("abl.missing")), "{error:?}");
    }

    #[test]
    fn an_arena_needs_exactly_one_player() {
        let mut arena = arena("abl.fixture.hit/2/1", "abl.fixture.hit/2/1");
        arena.combatants[1].unit.hostile = false;
        let error = build(&fixture(), &arena, &keyed(), &known::ActionKinds::default())
            .expect_err("two players");
        assert!(error.iter().any(|p| p.contains("one player")), "{error:?}");
    }

    #[test]
    fn the_action_kinds_decide_whether_a_record_is_a_heal() {
        let arena = arena("abl.fixture.mend/2/1", "abl.fixture.hit/2/1");
        let kinds = known::ActionKinds {
            damage: &[known::ACTION_DAMAGE],
            heal: &[HEALS],
        };
        let encounter = build(&fixture(), &arena, &keyed(), &kinds).expect("the arena builds");
        let def = encounter
            .world
            .ability(play::rotation::ability("abl.fixture.mend/2/1"))
            .expect("the built heal");
        let heal = def.heal.expect("a heal, once its action type is named");
        assert_eq!(heal.coefficient, 1.0);
        assert_eq!(heal.standard_health, 300.0, "level 2 for key 3: 150 x 2");
        assert_eq!(heal.share, (0.1, 0.2));
        // With no healing type named, the same record builds as nothing.
        let encounter = build(&fixture(), &arena, &keyed(), &known::ActionKinds::default())
            .expect("it still builds");
        assert!(
            encounter
                .world
                .ability(play::rotation::ability("abl.fixture.mend/2/1"))
                .unwrap()
                .heal
                .is_none()
        );
    }

    #[test]
    fn a_combatants_pool_and_hit_points_are_kept() {
        let mut arena = arena("abl.fixture.hit/2/1", "abl.fixture.hit/2/1");
        arena.combatants[0].unit.resource = Pool::new(800, 1_000, 0, 0);
        let encounter = build(&fixture(), &arena, &keyed(), &known::ActionKinds::default())
            .expect("the arena builds");
        let player = encounter.world.unit(EntityId(1)).unwrap();
        assert_eq!(player.hp, 300_000);
        assert_eq!(player.resource.current, 800);
        assert_eq!(player.resource.max, 1_000);
    }

    #[test]
    fn a_creature_spawner_posts_its_record_and_anchor() {
        let spawners = vec![
            spawner(
                "guard",
                "spn.fixture.guard",
                SpawnerKind::Creature,
                [1.5, 0.0, -2.0],
            ),
            spawner(
                "door",
                "spn.fixture.door",
                SpawnerKind::Placeable,
                [9.0, 9.0, 9.0],
            ),
        ];
        let (arena, notes) = from_spawners(&fixture(), &spawners, me(), &[guard()]);
        assert!(notes.is_empty(), "{notes:?}");
        assert_eq!(arena.combatants.len(), 2, "a placeable is not a combatant");
        assert_eq!(arena.combatants[0].record, None, "the player comes first");
        let enemy = &arena.combatants[1];
        assert_eq!(enemy.record.as_deref(), Some("npc.fixture.guard"));
        assert_eq!(enemy.unit.id, EntityId(FIRST_ENEMY));
        assert_eq!(
            enemy.unit.position,
            [150, 200, 0],
            "1.5 m right, 2 m forward in the models' y-up space"
        );
        assert_eq!(enemy.unit.brain.as_ref().unwrap().home, [150, 200, 0]);
        assert!(enemy.unit.hostile);
        // The posted arena still builds its abilities from the records.
        let encounter = build(&fixture(), &arena, &keyed(), &known::ActionKinds::default())
            .expect("the posted arena builds");
        assert_eq!(encounter.player, EntityId(1));
        assert_eq!(encounter.enemies, vec![EntityId(FIRST_ENEMY)]);
        assert_eq!(
            encounter
                .world
                .unit(EntityId(FIRST_ENEMY))
                .unwrap()
                .position,
            [150, 200, 0]
        );
    }

    #[test]
    fn spawners_no_profile_names_are_reported_not_guessed() {
        let spawners = vec![
            spawner(
                "guard one",
                "spn.fixture.guard",
                SpawnerKind::Creature,
                [0.0; 3],
            ),
            spawner(
                "guard two",
                "spn.fixture.guard",
                SpawnerKind::Creature,
                [1.0, 0.0, 0.0],
            ),
            spawner(
                "empty",
                "spn.fixture.empty",
                SpawnerKind::Creature,
                [2.0; 3],
            ),
            spawner(
                "plain",
                "spn.fixture.plain",
                SpawnerKind::Creature,
                [3.0; 3],
            ),
            spawner(
                "unknown",
                "spn.fixture.unknown",
                SpawnerKind::Creature,
                [4.0; 3],
            ),
        ];
        let without: &[Combatant] = &[];
        let (arena, notes) = from_spawners(&fixture(), &spawners, me(), without);
        assert_eq!(arena.combatants.len(), 1, "only the player");
        let joined = notes.join("\n");
        assert_eq!(
            joined.matches("npc.fixture.guard").count(),
            1,
            "one note for both spawners of one record: {joined}"
        );
        assert!(joined.contains("empty"), "{joined}");
        assert!(joined.contains("plain"), "{joined}");
        assert!(joined.contains("unknown"), "{joined}");
    }

    #[test]
    fn an_encounter_slot_names_the_creature_its_record_posts() {
        let mut crew = spawner(
            "crew",
            "enc.fixture.crew",
            SpawnerKind::Creature,
            [0.0, 0.0, 5.0],
        );
        crew.encounter = Some(EncounterSlot {
            fqn: "enc.fixture.crew".into(),
            slot: "GUARD".into(),
        });
        let (arena, notes) = from_spawners(&fixture(), &[crew], me(), &[guard()]);
        assert!(notes.is_empty(), "{notes:?}");
        let enemy = &arena.combatants[1];
        assert_eq!(enemy.record.as_deref(), Some("npc.fixture.guard"));
        assert_eq!(enemy.unit.position, [0, -500, 0], "5 m behind is -y");
    }

    #[test]
    fn the_player_stands_at_the_areas_arrival_point() {
        // The files keep the arrival in 10 m units with y up: 1 unit right
        // and 2 units behind is 10 m right and 20 m back, which the sim
        // keeps as centimetres with +y forward.
        assert_eq!(
            arrival_position(&area([1.0, 0.0, -2.0])),
            Some([1_000, 2_000, 0])
        );
        let spawners = vec![spawner(
            "guard",
            "spn.fixture.guard",
            SpawnerKind::Creature,
            [1.5, 0.0, -2.0],
        )];
        let (arena, notes) = from_area(
            &fixture(),
            &area([1.0, 0.0, -2.0]),
            &spawners,
            me(),
            &[guard()],
        );
        assert!(notes.is_empty(), "{notes:?}");
        let player = &arena.combatants[0];
        assert_eq!(player.unit.id, EntityId(1));
        assert_eq!(player.record, None);
        assert_eq!(player.unit.position, [1_000, 2_000, 0]);
        assert_eq!(
            arena.combatants[1].unit.position,
            [150, 200, 0],
            "the enemies still stand at their own anchors"
        );
    }

    #[test]
    fn an_area_with_no_arrival_point_keeps_the_players_place_and_says_so() {
        let empty = Area {
            paths: vec![],
            ..area([0.0; 3])
        };
        assert_eq!(arrival_position(&empty), None);
        let (arena, notes) = from_area(&fixture(), &empty, &[], me(), &[]);
        assert_eq!(arena.combatants[0].unit.position, [0, 0, 0]);
        assert!(
            notes.iter().any(|note| note.contains("no arrival point")),
            "{notes:?}"
        );
    }

    #[test]
    fn live_area_enemies_resolve_factions_encounters_and_brain_swtor() {
        let Some(install) = tor_vfs::Install::find().and_then(|p| tor_vfs::Install::open(&p).ok())
        else {
            return;
        };
        let catalog = swtor_world::catalog::PrototypeCatalog::with_abilities(&install);
        let source = swtor_world::catalog::InstallSource {
            catalog: &catalog,
            install: &install,
        };
        let faction_fields = catalog
            .fields_by_name(&install, known::CHR_FACTION_PACKAGES_PROTOTYPE)
            .unwrap();
        let factions = known::FactionTable::from_fields(&faction_fields);
        assert!(
            factions.packages.len() >= 60,
            "expected ~69 faction packages, got {}",
            factions.packages.len()
        );

        let (tables, _) = crate::combat::Tables::read(&source);
        let keys = crate::combat::Keys::default();
        let practice = crate::arsenal::Practice::default();

        let classify = |area_id: &str| {
            let spawners = swtor_world::spawners::area_spawners(&install, area_id).unwrap();
            let mut friendly = 0usize;
            let mut hostile = Vec::new();
            let mut groups: std::collections::BTreeMap<u64, Vec<usize>> =
                std::collections::BTreeMap::new();
            for s in spawners
                .into_iter()
                .filter(|s| s.kind == SpawnerKind::Creature)
            {
                let Ok(rec) = posted_record(&source, &s) else {
                    continue;
                };
                let Ok(fields) = catalog.fields_by_name(&install, &rec) else {
                    continue;
                };
                let npc = known::Npc::from_fields(&fields);
                let is_hostile = npc
                    .faction
                    .is_some_and(|fid| factions.is_hostile_to(fid, false));
                if is_hostile {
                    let idx = hostile.len();
                    if let Some(enc_inst) = s.encounter_instance {
                        groups.entry(enc_inst).or_default().push(idx);
                    }
                    hostile.push((s, rec, npc, fields));
                } else {
                    friendly += 1;
                }
            }
            (friendly, hostile, groups)
        };

        // 1. Jedi Knight's Republic ship: zero hostile enemies for a Republic player.
        let (ship_friendly, ship_hostile, _) = classify("4611686051284476033");
        eprintln!(
            "Defender ship: {ship_friendly} friendly, {} hostile",
            ship_hostile.len()
        );
        assert!(ship_friendly > 0);
        assert_eq!(
            ship_hostile.len(),
            0,
            "Republic ship crew must not be marked hostile to a Republic player"
        );

        // 2. The Esseles: both friendly Republic crew and hostile Imperial encounter packs.
        let (ess_friendly, ess_hostile, ess_groups) = classify("4611686033507370314");
        let multi_packs: Vec<(&u64, &Vec<usize>)> =
            ess_groups.iter().filter(|(_, v)| v.len() >= 2).collect();
        eprintln!(
            "The Esseles: {ess_friendly} friendly, {} hostile, {} encounter groups ({} multi-member packs)",
            ess_hostile.len(),
            ess_groups.len(),
            multi_packs.len()
        );
        assert!(
            ess_friendly > 0,
            "Esseles should have friendly Republic NPCs"
        );
        assert!(
            ess_hostile.len() > 20,
            "Esseles should have hostile Imperial enemies"
        );
        assert!(
            !multi_packs.is_empty(),
            "Esseles should have multi-member encounter_instance aggro groups"
        );

        // Build a live sim::World around one real multi-member Esseles encounter pack
        // and verify Brain::swtor proximity pull, group pull, pull delay, and ability hit.
        let (_, member_indices) = *multi_packs
            .iter()
            .find(|(_, members)| {
                members.iter().all(|&i| {
                    let (_, _, npc, _) = &ess_hostile[i];
                    npc.aggressive != Some(false)
                        && npc
                            .aggro_package
                            .as_deref()
                            .and_then(known::aggro_radius_metres)
                            .unwrap_or(known::STANDARD_AGGRO_RADIUS_METRES)
                            > 0.0
                })
            })
            .expect("Esseles should have an aggressive multi-member encounter pack");

        let mut world = sim::World::default();
        let lead_pos = sim_position(ess_hostile[member_indices[0]].0.position);
        let player_id = EntityId(1);
        let player_pos = [lead_pos[0] + 200, lead_pos[1], lead_pos[2]];
        world
            .units
            .push(sim::Unit::new(player_id, 500_000, player_pos, false));

        let mut enemy_ids = Vec::new();
        for (slot, &i) in member_indices.iter().enumerate() {
            let (spawner, rec, npc, fields) = &ess_hostile[i];
            let fight = crate::arsenal::npc_fight(&source, &tables, &keys, fields, &practice);
            assert!(
                !fight.kit.bar.is_empty(),
                "{rec} should have playable abilities"
            );
            for (def, _) in &fight.kit.abilities {
                if !world.abilities.iter().any(|a| a.id == def.id) {
                    world.abilities.push(def.clone());
                }
            }
            let id = EntityId(FIRST_ENEMY + slot as u32);
            let pos = sim_position(spawner.position);
            let mut unit = sim::Unit::new(id, fight.max_hp, pos, true);
            unit.speed = 12;
            let aggro_m = npc
                .aggro_package
                .as_deref()
                .and_then(known::aggro_radius_metres)
                .unwrap_or(known::STANDARD_AGGRO_RADIUS_METRES);
            let mut brain = sim::ai::Brain::swtor(
                pos,
                fight.kit.bar.clone(),
                crate::arsenal::reach(&fight.kit),
                (aggro_m * 100.0).round() as i32,
                Some(1),
            );
            brain.chances = fight.kit.chances.clone();
            brain.thresholds = fight.kit.thresholds.clone();
            unit.brain = Some(brain);
            unit.passives = fight.kit.passives.as_slice().into();
            world.units.push(unit);
            enemy_ids.push((
                id,
                rec.clone(),
                fight.level,
                fight.max_hp,
                fight.kit.bar.len(),
            ));
        }
        eprintln!("Esseles live pack trace: {enemy_ids:?}");
        world.step(&[]);
        for (id, rec, ..) in &enemy_ids {
            assert_eq!(
                world.unit(*id).unwrap().target,
                Some(player_id),
                "pack member {rec} should pull with its encounter group"
            );
        }
        let hp_before = world.unit(player_id).unwrap().hp;
        for _ in 0..200 {
            world.step(&[]);
            if world.unit(player_id).unwrap().hp < hp_before {
                break;
            }
        }
        eprintln!(
            "Esseles live pack after {} ms: player hp {} -> {}",
            world.now,
            hp_before,
            world.unit(player_id).unwrap().hp
        );
        assert!(
            world.unit(player_id).unwrap().hp < hp_before,
            "Esseles encounter pack should damage the player after pull delay"
        );

        // 3. Tython: verify both friendly Jedi NPCs and hostile Flesh Raider enemies.
        let (tython_friendly, tython_hostile, tython_groups) = classify("4611686019869492753");
        eprintln!(
            "Tython: {tython_friendly} friendly, {} hostile, {} encounter groups",
            tython_hostile.len(),
            tython_groups.len()
        );
        assert!(tython_friendly > 0);
        assert!(tython_hostile.len() > 20);
    }

    #[test]
    fn encounter_max_alive_and_wave_progression() {
        let mut wave = EncounterWaveState::new("enc.test.waves", Some(2), Some(3));
        assert!(wave.can_spawn_more(0));
        assert!(wave.can_spawn_more(1));
        assert!(!wave.can_spawn_more(2));
        assert_eq!(wave.active_wave, 0);
        assert_eq!(wave.advance_wave(), 1);
        assert_eq!(wave.advance_wave(), 2);
        wave.reset();
        assert_eq!(wave.active_wave, 0);

        let postings = vec![
            Posting {
                spawner: "spn.a".into(),
                record: "npc.a".into(),
                position: [0, 0, 0],
            },
            Posting {
                spawner: "spn.b".into(),
                record: "npc.b".into(),
                position: [100, 0, 0],
            },
            Posting {
                spawner: "spn.c".into(),
                record: "npc.c".into(),
                position: [200, 0, 0],
            },
        ];
        let filtered = filter_postings_by_cap_and_band(postings, Some(1), Some(3), |p| {
            if p.record == "npc.a" {
                Some(1)
            } else {
                Some(3)
            }
        });
        assert_eq!(filtered.len(), 1);
        assert_eq!(filtered[0].record, "npc.b");
    }
}
