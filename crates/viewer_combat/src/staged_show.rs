//! Staged scenes: the shots, parries and other shows that characters of the
//! world play for whoever passes by, such as the Jedi who hold off flesh
//! raiders outside Tython's Gnarls.
//!
//! The game keeps such a scene in the script of a spawner. A timer of the
//! character's own picks one of several groups of commands by weight. The group
//! picks a target, plays an appearance script on it and sets the timer again.
//! Nobody is hurt, and the scene stops as long as the character really fights.
//!
//! The scripts of spawners also do much else, such as opening encounters and
//! changing missions. OpenHero runs only the groups that do nothing but stage a
//! scene (see [`runs`]). Each character has its own timers and targets.

use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex};

use bevy::prelude::*;
use bevy::tasks::{AsyncComputeTaskPool, Task, futures::check_ready};
use play::targeting;
use play::{AbilityId, EntityId};
use swtor_combat_data::appearance_script::{ScriptPlan, Start};
use swtor_story::hydra::{self, Action, ActorType, Condition, Event, Group, Term};
use swtor_world::catalog::PrototypeCatalog;
use swtor_world::clipset::Weapon;
use viewer::{Game, PLAYER, Walk};
use viewer_area::hydra_runner::conditions::{next_weight_unit, pick_weighted};
use viewer_bodies::driven::{self, Ask, Asks, Wait};
use viewer_bodies::fx::{FxCue, FxCues, HitPart, set_ability_scripts};

use crate::armory::Armory;
use crate::spawn_ledger::SpawnLedger;

/// How far from the player a scene still plays, in metres. OpenHero's own
/// bound. The timers of a farther one run on.
const SEEN_FROM: f32 = 120.0;

/// How high over the ground a shot goes at a target that has no body, in
/// metres. OpenHero's own choice, at about the height of a chest.
const AIM_HEIGHT: f32 = 1.2;

/// The events of a character that start a scene or go on with it.
const SPAWN: &str = "On Spawn";
const IDLE: &str = "On Enter Idle";
const TIMER: &str = "On Timer Callback";

fn is(action: &Action, name: &str) -> bool {
    action.name.trim().eq_ignore_ascii_case(name)
}

fn plays(action: &Action) -> bool {
    !action.ignored && is(action, "Play Appearance")
}

/// Whether a group does nothing but stage a scene. It only looks at whether
/// somebody fights, and all of its commands are known here.
fn runs(group: &Group) -> bool {
    let known = |a: &Action| {
        [
            "Set Target",
            "Play Appearance",
            "Set Callback Timer",
            "Wait",
        ]
        .iter()
        .any(|name| is(a, name))
            || is(a, "Clear Actions")
    };
    group.actions.iter().filter(|a| !a.ignored).all(known)
        && group
            .conditions
            .iter()
            .filter(|c| !c.ignored)
            .all(|c| c.op.trim().eq_ignore_ascii_case("Is In Combat"))
}

/// A script that stages a scene, with the placed objects its words name.
struct Show {
    script: hydra::Script,
    placed: HashMap<i64, u64>,
}

impl Show {
    /// `None` when no group of the script stages anything.
    fn new(script: hydra::Script, placed: HashMap<i64, u64>) -> Option<Self> {
        [SPAWN, IDLE, TIMER]
            .iter()
            .filter_map(|event| script.event_named(event))
            .flat_map(|event| &event.groups)
            .any(|group| runs(group) && group.actions.iter().any(plays))
            .then_some(Self { script, placed })
    }

    /// Every placed object that the script names.
    fn ids(&self) -> impl Iterator<Item = u64> + '_ {
        self.placed.values().copied()
    }
}

/// The script with the id `id` as a scene, read once.
fn show(install: &tor_vfs::Install, catalog: &PrototypeCatalog, id: u64) -> Option<Arc<Show>> {
    static SHOWS: Mutex<Option<HashMap<u64, Option<Arc<Show>>>>> = Mutex::new(None);
    let mut shows = SHOWS.lock().ok()?;
    shows
        .get_or_insert_default()
        .entry(id)
        .or_insert_with(|| {
            let (name, record) = catalog.fields_and_name_by_id(install, id).ok()?;
            let placed = hydra::placed_by_key(&record.fields);
            Show::new(hydra::read(&name, &record.fields), placed).map(Arc::new)
        })
        .clone()
}

/// Whether the script with the id `id` stages a scene.
pub fn is_show(install: &tor_vfs::Install, catalog: &PrototypeCatalog, id: u64) -> bool {
    show(install, catalog, id).is_some()
}

/// What a scene is played on.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Aim {
    Unit(EntityId),
    /// A place in Bevy's metres, for a target that has no body.
    Place(Vec3),
}

/// Who stands where, for the words of a script.
trait Stage {
    /// The character or the place that the area's room holds under `id`. A
    /// character who is defeated or away gives `None`.
    fn placed(&self, id: u64) -> Option<Aim>;
    /// The nearest character of the record `name` to `who`.
    fn nearest(&self, who: EntityId, name: &str) -> Option<EntityId>;
    fn fights(&self, who: EntityId) -> bool;
}

/// Whoever a command or a test is about. Without a subject that is the
/// character itself.
fn subject(term: Option<&Term>, me: EntityId, stage: &dyn Stage) -> Option<EntityId> {
    let Some(term) = term else {
        return Some(me);
    };
    match term.id.and_then(|id| stage.placed(id)) {
        Some(Aim::Unit(who)) => Some(who),
        _ if term.actor_type == ActorType::Npc => stage.nearest(me, &term.name),
        _ => None,
    }
}

/// The target that a `Set Target` command names.
fn target(show: &Show, words: &str, me: EntityId, stage: &dyn Stage) -> Option<Aim> {
    let words = words.trim();
    if words.is_empty() {
        return None;
    }
    if words.eq_ignore_ascii_case("OBJECT SELF") || words.eq_ignore_ascii_case("SELF") {
        return Some(Aim::Unit(me));
    }
    let key = hydra::fnv1a_64_upper(words) as i64;
    match show.placed.get(&key) {
        Some(id) => stage.placed(*id),
        None => stage.nearest(me, words).map(Aim::Unit),
    }
}

/// Whether a group may run. Every test of a group that [`runs`] asks whether
/// somebody fights.
fn passes(group: &Group, me: EntityId, stage: &dyn Stage) -> bool {
    let test = |c: &Condition| {
        let who = subject(c.subject.as_ref(), me, stage);
        let fights = who.is_some_and(|who| stage.fights(who));
        let wanted = !c.value.trim().eq_ignore_ascii_case("false");
        Some((fights == wanted) != c.negated)
    };
    group.eval_three_valued(&mut { test }) == Some(true)
}

/// The groups of an event that run now. The first one without a weight runs
/// alone. Of those with a weight one is drawn, and `draw` is a number from 0
/// to 1 for that.
fn choose<'a>(event: &'a Event, me: EntityId, stage: &dyn Stage, draw: f32) -> Vec<&'a Group> {
    let open = event
        .groups
        .iter()
        .filter(|group| runs(group) && passes(group, me, stage));
    if event.fire_all_passing_blocks {
        return open.collect();
    }
    let mut weighted = Vec::new();
    for group in open {
        let weight = group.weight.unwrap_or(0) as f32;
        if weight > 0.0 {
            weighted.push((group, weight));
        } else if weighted.is_empty() {
            return vec![group];
        }
    }
    pick_weighted(&weighted, draw).into_iter().collect()
}

/// Commands that run one after another from `at` on, in seconds.
struct Strand {
    at: f32,
    actions: VecDeque<Action>,
}

/// One appearance for a character to play.
#[derive(Clone, Debug, PartialEq)]
struct Act {
    who: EntityId,
    aim: Option<Aim>,
    appearance: String,
}

/// One character's part in a scene.
#[derive(Default)]
struct Part {
    now: f32,
    spawned: bool,
    /// Whether the character has started its scene since its last fight.
    idle: bool,
    timers: Vec<f32>,
    strands: Vec<Strand>,
    /// Whom each character that the script moves has as its target.
    targets: HashMap<EntityId, Aim>,
}

impl Part {
    /// Stops the scene. It starts over once [`Part::step`] runs again.
    fn stop(&mut self) {
        self.idle = false;
        self.timers.clear();
        self.strands.clear();
        self.targets.clear();
    }

    fn fire(&mut self, show: &Show, event: &str, me: EntityId, stage: &dyn Stage) {
        let Some(event) = show.script.event_named(event) else {
            return;
        };
        for group in choose(event, me, stage, next_weight_unit()) {
            for (delay, actions) in viewer_area::hydra_runner::group_action_slices(group) {
                self.strands.push(Strand {
                    at: self.now + delay,
                    actions: actions.into(),
                });
            }
        }
    }

    /// Moves the scene on by `dt` seconds. `perform` plays an appearance. It
    /// answers false when the appearance is not read yet, and then the scene
    /// waits for it.
    fn step(
        &mut self,
        dt: f32,
        show: &Show,
        me: EntityId,
        stage: &dyn Stage,
        perform: &mut dyn FnMut(&Act) -> bool,
    ) {
        self.now += dt;
        if !std::mem::replace(&mut self.spawned, true) {
            self.fire(show, SPAWN, me, stage);
        }
        if !std::mem::replace(&mut self.idle, true) {
            self.fire(show, IDLE, me, stage);
        }
        let before = self.timers.len();
        let now = self.now;
        self.timers.retain(|at| *at > now);
        for _ in self.timers.len()..before {
            self.fire(show, TIMER, me, stage);
        }
        let mut strands = std::mem::take(&mut self.strands);
        let mut cleared = false;
        for strand in &mut strands {
            while strand.at <= self.now
                && let Some(action) = strand.actions.front()
            {
                let who = subject(action.subject.as_ref(), me, stage);
                if is(action, "Wait") {
                    strand.at = self.now + seconds(&action.arg);
                } else if is(action, "Set Callback Timer") {
                    self.timers.push(self.now + seconds(&action.arg));
                } else if is(action, "Clear Actions") {
                    cleared = true;
                } else if let Some(who) = who {
                    if is(action, "Set Target") {
                        match target(show, &action.arg, me, stage) {
                            Some(aim) => self.targets.insert(who, aim),
                            None => self.targets.remove(&who),
                        };
                    } else if plays(action) {
                        let act = Act {
                            who,
                            aim: self.targets.get(&who).copied(),
                            appearance: action.arg.trim().to_string(),
                        };
                        if !perform(&act) {
                            break;
                        }
                    }
                }
                strand.actions.pop_front();
            }
        }
        strands.retain(|strand| !cleared && !strand.actions.is_empty());
        self.strands = strands;
    }
}

fn seconds(arg: &str) -> f32 {
    arg.trim()
        .parse::<f32>()
        .ok()
        .filter(|s| s.is_finite())
        .map_or(0.0, |s| s.max(0.0))
}

/// The area's characters and places as the game has them now.
struct AreaStage<'a> {
    game: &'a Game,
    ledger: &'a SpawnLedger,
    /// Where the rooms hold the objects that scripts name, in metres.
    places: &'a HashMap<u64, [f32; 3]>,
}

impl Stage for AreaStage<'_> {
    fn placed(&self, id: u64) -> Option<Aim> {
        let at = *self.places.get(&id)?;
        match self.ledger.placed_at(at) {
            Some(who) => self
                .game
                .world
                .unit(who)
                .is_some_and(|u| u.alive())
                .then_some(Aim::Unit(who)),
            None => Some(Aim::Place(Vec3::from(at) + Vec3::Y * AIM_HEIGHT)),
        }
    }

    fn nearest(&self, who: EntityId, name: &str) -> Option<EntityId> {
        let from = self.game.world.unit(who)?.position;
        let distance = |at: [i32; 3]| -> i64 {
            at.iter()
                .zip(from)
                .map(|(a, b)| i64::from(a - b).pow(2))
                .sum()
        };
        self.game
            .world
            .units
            .iter()
            .filter(|u| u.id != who && u.alive())
            .filter(|u| {
                self.game
                    .foe_records
                    .get(&u.id)
                    .is_some_and(|record| record.eq_ignore_ascii_case(name.trim()))
            })
            .min_by_key(|u| distance(u.position))
            .map(|u| u.id)
    }

    fn fights(&self, who: EntityId) -> bool {
        self.game
            .world
            .unit(who)
            .is_some_and(|u| u.in_combat || u.target.is_some() || u.engaged_by_player)
    }
}

/// Where the rooms of an area hold the objects `ids`, in metres. The numbers
/// are the same ones that the spawners there have.
fn find_places(area: &swtor_world::areas::ParsedArea, ids: &[u64]) -> HashMap<u64, [f32; 3]> {
    let mut found = HashMap::new();
    for (_, room) in &area.rooms {
        let Some(Ok(room)) = room else {
            continue;
        };
        if !room.iter().any(|i| ids.contains(&i.id)) {
            continue;
        }
        let objects: HashMap<u64, _> = room.iter().map(|i| (i.id, i)).collect();
        for id in ids {
            if let Some((at, _)) = swtor_world::spawners::world_transform(&objects, *id) {
                found.insert(*id, (at * swtor_world::spawners::GR2_TO_METRES).to_array());
            }
        }
    }
    found
}

/// The number that a scene's appearance has among the abilities. The clips of
/// a script differ by weapon, so each weapon has its own.
fn appearance_id(appearance: &str, weapon: Weapon) -> AbilityId {
    play::rotation::ability(&format!("{appearance}#{}", weapon.table_value()))
}

/// Whether the caster of a script fights with their weapon in it. Such a
/// character stands in the fight's stance and holds the weapon.
fn is_attack(plan: &ScriptPlan) -> bool {
    use fmt_swtor::gom::epp::Who;
    plan.launches_projectile()
        || plan
            .script
            .actions
            .iter()
            .any(|a| a.who == Who::Caster && a.action.to_ascii_lowercase().starts_with("cb_"))
}

/// An appearance as far as it is read.
enum Read {
    Going(Task<Option<ScriptPlan>>),
    Ready { attack: bool },
    Missing,
}

/// The scenes that play in the area.
#[derive(Resource, Default)]
pub struct StagedShows {
    generation: Option<u32>,
    parts: HashMap<EntityId, Part>,
    /// Where the objects that each script names are, by the script's id.
    places: HashMap<u64, Task<HashMap<u64, [f32; 3]>>>,
    found: HashMap<u64, Arc<HashMap<u64, [f32; 3]>>>,
    appearances: HashMap<AbilityId, Read>,
}

impl StagedShows {
    /// The number of `appearance` for a holder of `weapon`, and whether it is
    /// an attack. `Err(true)` while it is being read, and `Err(false)` when the
    /// game has no such script.
    fn appearance(
        &mut self,
        armory: &Armory,
        install: &Arc<tor_vfs::Install>,
        appearance: &str,
        weapon: Weapon,
    ) -> Result<(AbilityId, bool), bool> {
        let id = appearance_id(appearance, weapon);
        let read = self.appearances.entry(id).or_insert_with(|| {
            let (install, catalog) = (install.clone(), armory.catalog.clone());
            let (table, name) = (armory.actions.clone(), appearance.to_string());
            Read::Going(AsyncComputeTaskPool::get().spawn(async move {
                tor_vfs::priority::background();
                crate::armory::appearance_script_plan(
                    &install,
                    &catalog,
                    table.as_deref(),
                    &name,
                    (Start::Use, None, false),
                    weapon.table_value(),
                )
            }))
        });
        if let Read::Going(task) = read {
            let Some(plan) = check_ready(task) else {
                return Err(true);
            };
            *read = match plan {
                Some(plan) => {
                    let attack = is_attack(&plan);
                    set_ability_scripts(id, vec![plan]);
                    Read::Ready { attack }
                }
                None => {
                    warn!("staged scenes: the game has no {appearance}");
                    Read::Missing
                }
            };
        }
        match read {
            Read::Ready { attack } => Ok((id, *attack)),
            _ => Err(false),
        }
    }
}

/// Plays the staged scenes of the characters near the player.
#[allow(clippy::too_many_arguments)]
pub fn play_shows(
    mut shows: ResMut<StagedShows>,
    time: Res<Time>,
    game: Res<Game>,
    mut walk: ResMut<Walk>,
    ledger: Option<Res<SpawnLedger>>,
    armory: Option<Res<Armory>>,
    install: Option<Res<viewer::SharedInstall>>,
    area: Option<Res<openhero_state::ParsedAreaCache>>,
    mut cues: ResMut<FxCues>,
    mut asks: ResMut<Asks>,
) {
    let (Some(ledger), Some(armory), Some(install), Some(area)) = (ledger, armory, install, area)
    else {
        return;
    };
    let shows = &mut *shows;
    if shows.generation != ledger.generation() {
        shows.generation = ledger.generation();
        shows.parts.clear();
        shows.places.clear();
        shows.found.clear();
    }
    if game.tactical.paused {
        return;
    }
    let Some(player) = game.world.unit(PLAYER).map(|u| viewer::to_bevy(u.position)) else {
        return;
    };
    for (me, id) in ledger.shows() {
        let mut part = shows.parts.remove(&me).unwrap_or_default();
        play_part(
            shows,
            &mut part,
            time.delta_secs(),
            (me, id),
            player,
            &game,
            &mut walk,
            &ledger,
            &armory,
            &install.0,
            &area.0,
            &mut cues,
            &mut asks,
        );
        shows.parts.insert(me, part);
    }
}

#[allow(clippy::too_many_arguments)]
fn play_part(
    shows: &mut StagedShows,
    part: &mut Part,
    dt: f32,
    (me, id): (EntityId, u64),
    player: Vec3,
    game: &Game,
    walk: &mut Walk,
    ledger: &SpawnLedger,
    armory: &Armory,
    install: &Arc<tor_vfs::Install>,
    area: &Arc<swtor_world::areas::ParsedArea>,
    cues: &mut FxCues,
    asks: &mut Asks,
) {
    // A foe that a mission hides is not among the units.
    let Some(unit) = game.world.unit(me).filter(|u| u.alive()) else {
        part.stop();
        part.spawned = false;
        return;
    };
    let Some(show) = show(install, &armory.catalog, id) else {
        return;
    };
    if !shows.found.contains_key(&id) {
        let task = shows.places.entry(id).or_insert_with(|| {
            let (area, ids) = (area.clone(), show.ids().collect::<Vec<_>>());
            AsyncComputeTaskPool::get().spawn(async move { find_places(&area, &ids) })
        });
        let Some(found) = check_ready(task) else {
            return;
        };
        shows.places.remove(&id);
        shows.found.insert(id, Arc::new(found));
    }
    let places = shows.found[&id].clone();
    let stage = AreaStage {
        game,
        ledger,
        places: &places,
    };
    if stage.fights(me) {
        part.stop();
        return;
    }
    let near = viewer::to_bevy(unit.position).distance(player) < SEEN_FROM;
    part.step(dt, &show, me, &stage, &mut |act| {
        if !near || stage.fights(act.who) {
            return true;
        }
        // A body that is not made yet has reported no weapon.
        let Some(weapon) = driven::body_weapon(act.who) else {
            return true;
        };
        let (ability, attack) = match shows.appearance(armory, install, &act.appearance, weapon) {
            Ok(read) => read,
            Err(reading) => return !reading,
        };
        let (target, ground_pos) = match act.aim {
            Some(Aim::Unit(on)) => (Some(on), None),
            Some(Aim::Place(at)) => (None, Some(at)),
            None => (None, None),
        };
        debug!(
            "staged scenes: {:?} plays {} on {:?}",
            act.who, act.appearance, act.aim
        );
        if let Some(from) = game.world.unit(act.who).map(|u| u.position) {
            let to = match act.aim {
                Some(Aim::Unit(on)) if on != act.who => game.world.unit(on).map(|u| u.position),
                Some(Aim::Place(at)) => Some(viewer::from_bevy(at).map(|v| v.round() as i32)),
                _ => None,
            };
            if let (Some(to), Some(body)) = (to, walk.foes.get_mut(&act.who)) {
                let flat = |p: [i32; 3]| p.map(|v| v as f32);
                body.facing_yaw = Some(targeting::face_yaw(flat(from), flat(to)));
            }
        }
        cues.0.push(FxCue {
            caster: act.who,
            target,
            ability,
            on_hit: false,
            ground_pos,
            result: None,
            part: HitPart::Whole,
            blow: None,
        });
        let ask = if attack {
            Ask::Ability(ability)
        } else {
            Ask::Use(ability)
        };
        asks.0.push((act.who, ask, Wait::Seconds(0.0)));
        true
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    const ME: EntityId = EntityId(1);
    const NORTH: EntityId = EntityId(2);
    const SOUTH: EntityId = EntityId(3);
    const GUARD: &str = "npc.test.guard";

    #[derive(Default)]
    struct Two {
        fighting: Cell<bool>,
        north_fell: Cell<bool>,
    }

    impl Stage for Two {
        fn placed(&self, id: u64) -> Option<Aim> {
            match id {
                10 => (!self.north_fell.get()).then_some(Aim::Unit(NORTH)),
                11 => Some(Aim::Unit(SOUTH)),
                12 => Some(Aim::Place(Vec3::X)),
                _ => None,
            }
        }
        fn nearest(&self, _: EntityId, name: &str) -> Option<EntityId> {
            (name == GUARD).then_some(SOUTH)
        }
        fn fights(&self, who: EntityId) -> bool {
            who == ME && self.fighting.get()
        }
    }

    fn act(name: &str, arg: &str, subject: Option<u64>) -> Action {
        Action {
            name: name.into(),
            arg: arg.into(),
            subject: subject.map(|id| Term {
                name: GUARD.into(),
                id: Some(id),
                actor_type: ActorType::Npc,
                ..Default::default()
            }),
            ..Default::default()
        }
    }

    fn group(weight: Option<i64>, actions: Vec<Action>) -> Group {
        Group {
            actions,
            weight,
            conditions: vec![Condition {
                op: "Is In Combat".into(),
                value: "false".into(),
                ..Default::default()
            }],
            ..Default::default()
        }
    }

    fn event(name: &str, groups: Vec<Group>) -> Event {
        Event {
            name: name.into(),
            groups,
            ..Default::default()
        }
    }

    fn shown(events: Vec<Event>) -> Option<Show> {
        let key = |words| hydra::fnv1a_64_upper(words) as i64;
        let placed = [("guard north", 10), ("guard south", 11), ("dummy", 12)];
        Show::new(
            hydra::Script {
                events,
                ..Default::default()
            },
            placed.into_iter().map(|(w, id)| (key(w), id)).collect(),
        )
    }

    fn shoot(at: &str, epp: &str, timer: &str) -> Vec<Action> {
        vec![
            act("Set Target", at, None),
            act("Play Appearance", epp, None),
            act("Set Callback Timer", timer, None),
        ]
    }

    fn run(part: &mut Part, show: &Show, stage: &Two, seconds: f32) -> Vec<Act> {
        let mut out = vec![];
        for _ in 0..(seconds * 10.0).round() as u32 {
            part.step(0.1, show, ME, stage, &mut |a| {
                out.push(a.clone());
                true
            });
        }
        out
    }

    #[test]
    fn a_scene_goes_on_by_its_own_timer_and_names_its_targets() {
        let show = shown(vec![
            event(IDLE, vec![group(None, shoot("guard north", "epp.a", "2"))]),
            event(TIMER, vec![group(Some(1), shoot("Dummy", "epp.b", "2.5"))]),
        ])
        .unwrap();
        let (mut part, stage) = (Part::default(), Two::default());
        let acts = run(&mut part, &show, &stage, 1.0);
        assert_eq!(
            acts,
            [Act {
                who: ME,
                aim: Some(Aim::Unit(NORTH)),
                appearance: "epp.a".into()
            }]
        );
        let acts = run(&mut part, &show, &stage, 6.0);
        assert_eq!(acts.len(), 2, "{acts:?}");
        assert!(acts.iter().all(|a| a.aim == Some(Aim::Place(Vec3::X))));
    }

    #[test]
    fn a_fight_ends_the_scene_and_calm_starts_it_again() {
        let show = shown(vec![
            event(IDLE, vec![group(None, shoot("guard south", "epp.a", "1"))]),
            event(
                TIMER,
                vec![group(Some(1), shoot("guard south", "epp.b", "1"))],
            ),
        ])
        .unwrap();
        let (mut part, stage) = (Part::default(), Two::default());
        run(&mut part, &show, &stage, 0.5);
        part.stop();
        stage.fighting.set(true);
        assert!(run(&mut part, &show, &stage, 3.0).is_empty());
        part.stop();
        stage.fighting.set(false);
        assert_eq!(run(&mut part, &show, &stage, 0.5)[0].appearance, "epp.a");
    }

    #[test]
    fn a_command_can_be_about_another_character() {
        let show = shown(vec![event(
            IDLE,
            vec![group(
                None,
                vec![
                    act("Set Target", "OBJECT SELF", Some(10)),
                    act("Play Appearance", "epp.throw", Some(10)),
                ],
            )],
        )])
        .unwrap();
        let (mut part, stage) = (Part::default(), Two::default());
        let acts = run(&mut part, &show, &stage, 0.2);
        assert_eq!((acts[0].who, acts[0].aim), (NORTH, Some(Aim::Unit(ME))));
        // Once the guard has fallen, the nearest one of the same kind steps in.
        part.stop();
        stage.north_fell.set(true);
        assert_eq!(run(&mut part, &show, &stage, 0.2)[0].who, SOUTH);
    }

    #[test]
    fn every_group_with_a_weight_comes_up() {
        let groups = ["epp.a", "epp.b", "epp.c"]
            .map(|epp| group(Some(1), shoot("guard north", epp, "1")))
            .to_vec();
        let event = event(TIMER, groups);
        let stage = Two::default();
        let drawn = |draw| choose(&event, ME, &stage, draw)[0].actions[1].arg.clone();
        assert_eq!([0.1, 0.5, 0.9].map(drawn), ["epp.a", "epp.b", "epp.c"]);
    }

    #[test]
    fn a_group_that_does_anything_else_does_not_run() {
        let mut other = shoot("guard north", "epp.a", "1");
        other.push(act("Set Quest State", "qst.test:done", None));
        assert!(shown(vec![event(IDLE, vec![group(None, other)])]).is_none());
        let mut asks = group(None, shoot("guard north", "epp.a", "1"));
        asks.conditions[0].op = "Is Phase Owner".into();
        assert!(shown(vec![event(IDLE, vec![asks])]).is_none());
        // Another event's group is not the scene's either.
        let used = group(None, shoot("guard north", "epp.a", "1"));
        assert!(shown(vec![event("On Use", vec![used])]).is_none());
    }

    #[test]
    fn a_scene_waits_for_an_appearance_that_is_being_read() {
        let show = shown(vec![event(
            IDLE,
            vec![group(None, shoot("guard north", "epp.a", "1"))],
        )])
        .unwrap();
        let (mut part, stage) = (Part::default(), Two::default());
        part.step(0.1, &show, ME, &stage, &mut |_| false);
        assert!(part.timers.is_empty(), "the timer comes after it");
        assert_eq!(run(&mut part, &show, &stage, 0.1).len(), 1);
        assert_eq!(part.timers.len(), 1);
    }
}

#[cfg(test)]
mod live_tests;
