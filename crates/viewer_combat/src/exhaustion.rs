//! Exhaustion zones and other area hazards: drowning, killing heat or cold,
//! campfires, lava and deadly falls.
//!
//! A room places a hazard as a trigger volume with a zone name. The record
//! `hzdExhaustionDatatablePrototype` gives each zone name an ability. While
//! the player stands in the volume, that ability's own effects run on them:
//! its warning, its damage each second, its timing and its defeat. Nothing
//! here carries a time or an amount of its own.
//!
//! These parts of an ability are not run: its visual effects, its movement
//! speed changes, its dispels of the player's other buffs, and the damage to
//! a space ship.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock, Weak};

use bevy::prelude::*;
use fmt_swtor::gom::effect::{
    self, ACTION_EXECUTE_HYDRA_HOOK, COND_IF_CALLED_BY_EFFECT, COND_IS_ALIVE, COND_IS_DEAD,
    COND_IS_NOT_PLAYER, COND_IS_PLAYER, EffectRecord, P_AMOUNT_PERCENT, P_HOOK_EVENT, SubEffect,
    TRIGGER_ON_APPLY, TRIGGER_ON_PRE_REMOVE, TRIGGER_ON_REFRESH, TRIGGER_ON_TICK,
    TRIGGER_ON_TIMER_EXPIRED,
};
use fmt_swtor::gom::fields::Value;
use fmt_swtor::gom::known;
use swtor_story::hydra::{PhaseTrigger, TRIGGER_PHASE_GATE, TRIGGER_PHASE_INSIDE};
use swtor_world::areas::ParsedArea;
use swtor_world::catalog::{PrototypeCatalog, as_id, field};
use viewer_area::hydra_runner::{self, ActorContext, travel_requests};

use super::{Game, PLAYER, to_bevy};

/// The record that gives each zone name its ability, and its map.
const ZONE_TABLE: &str = "hzdExhaustionDatatablePrototype";
const ZONE_ABILITIES: u64 = 0x4000_000a_4e60_daf8;

/// Damage by a share of the target's maximum health.
const ACTION_DAMAGE: i64 = 4;
const ACTION_DISPEL: i64 = 10;
const ACTION_INSTANT_KILL: i64 = 17;
const ACTION_REVIVE: i64 = 48;

/// How deep one effect may call another.
const CALL_DEPTH: usize = 8;
/// The most ticks and endings handled in one step. It only matters after a
/// long pause.
const MOST_PER_STEP: usize = 64;

/// What a zone does to the player in one step.
#[derive(Debug, Clone, PartialEq)]
enum Act {
    /// Takes this share of maximum health.
    Hurt {
        ability: String,
        share: f32,
    },
    Kill {
        ability: String,
    },
    /// Runs an event of a script, such as the screen warning.
    Hook {
        script: String,
        event: String,
    },
    /// Brings the defeated player back at the medical center.
    Return,
}

/// A zone's ability: its effects by number, and the names of the scripts
/// they run.
#[derive(Debug, Default)]
struct ZoneAbility {
    name: String,
    effects: Vec<(i64, EffectRecord)>,
    scripts: HashMap<u64, String>,
}

impl ZoneAbility {
    fn read(install: &tor_vfs::Install, catalog: &PrototypeCatalog, id: u64) -> Option<Self> {
        let (name, fields) = catalog.fields_and_name_by_id(install, id).ok()?;
        let mut out = ZoneAbility {
            name,
            ..Default::default()
        };
        for effect_id in known::Ability::from_fields(&fields).effect_ids {
            let Ok((name, fields)) = catalog.fields_and_name_by_id(install, effect_id) else {
                continue;
            };
            let Some(number) = effect::number_of(&name) else {
                continue;
            };
            let record = effect::record(&fields.fields);
            for script in record.subs.iter().filter_map(|s| s.hydra) {
                if !out.scripts.contains_key(&script)
                    && let Some(name) = catalog.name_by_id(install, script)
                {
                    out.scripts.insert(script, name);
                }
            }
            out.effects.push((number, record));
        }
        Some(out)
    }

    fn effect(&self, number: i64) -> Option<&EffectRecord> {
        self.effects
            .iter()
            .find(|(n, _)| *n == number)
            .map(|(_, r)| r)
    }

    /// The effects the ability itself applies: those no other effect calls.
    fn roots(&self) -> Vec<i64> {
        let called: Vec<i64> = self
            .effects
            .iter()
            .flat_map(|(_, r)| r.actions())
            .filter_map(|(s, a)| effect::Call::of(s, a))
            .map(|c| c.effect)
            .collect();
        self.effects
            .iter()
            .map(|(n, _)| *n)
            .filter(|n| !called.contains(n))
            .collect()
    }

    /// Whether it can hurt or defeat the player. Many zones only mark a
    /// place for a mission or give a buff.
    fn harms(&self) -> bool {
        self.effects.iter().any(|(_, r)| {
            gate_passes(r, true, true)
                && r.actions().any(|(_, a)| {
                    a.kind == ACTION_INSTANT_KILL
                        || (a.kind == ACTION_DAMAGE && health_share(a) > 0.0)
                })
        })
    }

    /// Whether its zones are on before any script says so.
    ///
    /// The rooms place thousands of zone volumes, and the scripts that toggle
    /// zones name none of them. The volumes would never do anything if they
    /// waited for a script. A boss fight's or a warzone's own hazard depends
    /// on the state of the fight, which its volume does not give. Keeping
    /// those off until a script turns them on is our choice.
    fn starts_on(&self) -> bool {
        ["abl.world_design.environmental.", "abl.player."]
            .iter()
            .any(|general| self.name.starts_with(general))
    }
}

fn health_share(action: &known::Action) -> f32 {
    action
        .floats
        .iter()
        .find(|(key, _)| *key == P_AMOUNT_PERCENT)
        .map_or(0.0, |(_, share)| *share)
}

/// Whether a part of an effect runs on the player. A condition this module
/// cannot judge does not hold.
fn passes(sub: &SubEffect, called: bool, alive: bool) -> bool {
    sub.checks.iter().all(|c| {
        let holds = match c.kind {
            COND_IF_CALLED_BY_EFFECT => called,
            COND_IS_ALIVE => alive,
            COND_IS_DEAD => !alive,
            COND_IS_PLAYER => true,
            COND_IS_NOT_PLAYER => false,
            _ => return false,
        };
        holds != c.negated
    })
}

/// Whether an effect may be applied: the conditions of the parts that hold no
/// action are the whole effect's.
fn gate_passes(record: &EffectRecord, called: bool, alive: bool) -> bool {
    record
        .subs
        .iter()
        .filter(|s| s.actions.is_empty())
        .all(|s| passes(s, called, alive))
}

/// An effect of a zone's ability that is on the player.
#[derive(Debug, Clone)]
struct Running {
    ability: Arc<ZoneAbility>,
    number: i64,
    called: bool,
    charges: i64,
    ticks: i64,
    next_tick: Option<u64>,
    ends: u64,
}

/// One placed volume.
#[derive(Debug, Clone)]
struct Zone {
    volume: PhaseTrigger,
    ability: Arc<ZoneAbility>,
    on: bool,
}

/// The loaded area's zones and what they have put on the player.
#[derive(Default)]
struct Zones {
    /// The area they were read from.
    source: Weak<ParsedArea>,
    area: String,
    zones: Vec<Zone>,
    /// The abilities of the zones the player stands in.
    held: Vec<Arc<ZoneAbility>>,
    running: Vec<Running>,
    /// The player was defeated at the last step.
    defeated: bool,
}

impl Zones {
    fn inside(&self, at: [f32; 3]) -> Vec<Arc<ZoneAbility>> {
        let mut out: Vec<Arc<ZoneAbility>> = Vec::new();
        for zone in self.zones.iter().filter(|z| z.on && z.volume.contains(at)) {
            if !out.iter().any(|a| Arc::ptr_eq(a, &zone.ability)) {
                out.push(zone.ability.clone());
            }
        }
        out
    }

    /// Moves the zones on to `now` for a player at `at`, in metres. `None`
    /// is a player no zone reaches, such as a taxi's passenger.
    fn advance(&mut self, at: Option<[f32; 3]>, mut alive: bool, now: u64) -> Vec<Act> {
        let mut acts = Vec::new();
        // A zone the player is revived in takes hold of them again, as it does
        // when they walk in.
        let revived = std::mem::replace(&mut self.defeated, !alive) && alive;
        let here = at.map(|at| self.inside(at)).unwrap_or_default();
        // Leaving a zone ends what its ability applied itself. An effect that
        // one called stays until it runs out, unless the ending takes it off.
        for left in std::mem::take(&mut self.held) {
            if here.iter().any(|a| Arc::ptr_eq(a, &left)) {
                self.held.push(left);
                continue;
            }
            for number in left.roots() {
                self.remove(&left, number, alive, &mut acts);
            }
        }
        // An effect that asks for a living target ends with the player's
        // life. A deadly fall's does not, because it brings them back.
        if !alive {
            let ended: Vec<(Arc<ZoneAbility>, i64)> = self
                .running
                .iter()
                .filter(|r| {
                    r.ability
                        .effect(r.number)
                        .is_some_and(|e| !gate_passes(e, r.called, false))
                })
                .map(|r| (r.ability.clone(), r.number))
                .collect();
            for (ability, number) in ended {
                self.remove(&ability, number, false, &mut acts);
            }
        }
        for _ in 0..MOST_PER_STEP {
            // The earliest thing due. A tick comes before an ending at the
            // same time, because the last tick is what defeats the player.
            let due = self
                .running
                .iter()
                .enumerate()
                .map(|(i, r)| match r.next_tick {
                    Some(tick) if tick <= r.ends => (tick, false, i),
                    _ => (r.ends, true, i),
                })
                .filter(|(when, _, _)| *when <= now)
                .min();
            let Some((when, ending, i)) = due else {
                break;
            };
            if ending {
                let r = self.running[i].clone();
                self.fire(&r, TRIGGER_ON_TIMER_EXPIRED, alive, when, 0, &mut acts);
                self.remove(&r.ability, r.number, alive, &mut acts);
            } else {
                let r = &mut self.running[i];
                r.ticks += 1;
                let every = r
                    .ability
                    .effect(r.number)
                    .and_then(|e| e.tick_ms)
                    .unwrap_or(0);
                r.next_tick = (every > 0).then(|| when + every as u64);
                let r = r.clone();
                self.fire(&r, TRIGGER_ON_TICK, alive, when, 0, &mut acts);
            }
            alive &= !acts.iter().any(|a| matches!(a, Act::Kill { .. }));
        }
        if alive {
            for ability in here {
                let entered = !self.held.iter().any(|a| Arc::ptr_eq(a, &ability));
                let roots = ability.roots();
                // A zone the player stays in applies its lasting effect again
                // once that has run out. One still on them runs to its end
                // first, such as a deadly fall's.
                let lasts = roots
                    .iter()
                    .any(|n| ability.effect(*n).is_some_and(EffectRecord::lasts));
                let running = self
                    .running
                    .iter()
                    .any(|r| Arc::ptr_eq(&r.ability, &ability) && roots.contains(&r.number));
                if entered || ((lasts || revived) && !running) {
                    for number in roots {
                        self.apply(&ability, number, false, alive, now, 0, &mut acts);
                    }
                }
                if entered {
                    self.held.push(ability);
                }
            }
        }
        acts
    }

    #[allow(clippy::too_many_arguments)]
    fn apply(
        &mut self,
        ability: &Arc<ZoneAbility>,
        number: i64,
        called: bool,
        alive: bool,
        now: u64,
        depth: usize,
        acts: &mut Vec<Act>,
    ) {
        let Some(record) = ability.effect(number) else {
            return;
        };
        if depth > CALL_DEPTH || !gate_passes(record, called, alive) {
            return;
        }
        let lasts = record.duration_ms.filter(|ms| *ms > 0).map(|ms| ms as u64);
        if let Some(r) = self
            .running
            .iter_mut()
            .find(|r| Arc::ptr_eq(&r.ability, ability) && r.number == number)
        {
            // Applied again: it lasts longer and gains a charge. The record
            // gives the first and the most charges. That each application
            // adds one is our reading of it.
            r.ends = now + lasts.unwrap_or(0);
            if let Some((_, most)) = record.charges {
                r.charges = (r.charges + 1).min(most.max(1));
            }
            let r = r.clone();
            self.fire(&r, TRIGGER_ON_REFRESH, alive, now, depth, acts);
            return;
        }
        let running = Running {
            ability: ability.clone(),
            number,
            called,
            charges: record.charges.map_or(1, |(first, _)| first.max(1)),
            ticks: 0,
            next_tick: record
                .tick_ms
                .filter(|ms| *ms > 0)
                .map(|ms| now + ms as u64),
            ends: now + lasts.unwrap_or(0),
        };
        if lasts.is_some() {
            self.running.push(running.clone());
        }
        self.fire(&running, TRIGGER_ON_APPLY, alive, now, depth, acts);
    }

    /// Takes an effect off the player, with what it does as it goes.
    fn remove(
        &mut self,
        ability: &Arc<ZoneAbility>,
        number: i64,
        alive: bool,
        acts: &mut Vec<Act>,
    ) {
        let Some(i) = self
            .running
            .iter()
            .position(|r| Arc::ptr_eq(&r.ability, ability) && r.number == number)
        else {
            return;
        };
        let gone = self.running.remove(i);
        self.fire(&gone, TRIGGER_ON_PRE_REMOVE, alive, gone.ends, 0, acts);
    }

    /// Runs the parts of an effect that wait for `trigger`.
    fn fire(
        &mut self,
        r: &Running,
        trigger: i64,
        alive: bool,
        now: u64,
        depth: usize,
        acts: &mut Vec<Act>,
    ) {
        let ability = r.ability.clone();
        let Some(record) = ability.effect(r.number) else {
            return;
        };
        for sub in &record.subs {
            // A part with no trigger runs when the effect is applied.
            let waits = (trigger == TRIGGER_ON_APPLY && sub.triggers.is_empty())
                || sub.trigger_info.iter().any(|t| {
                    t.kind == trigger
                        && (trigger != TRIGGER_ON_TICK
                            || t.tick_number.is_none_or(|n| n == 0 || n == r.ticks))
                });
            if !waits || !passes(sub, r.called, alive) {
                continue;
            }
            for action in &sub.actions {
                match action.kind {
                    ACTION_DAMAGE => {
                        // The charges scale the damage, as the effect's own
                        // initializer says.
                        let share = health_share(action) * r.charges as f32;
                        if share > 0.0 {
                            acts.push(Act::Hurt {
                                ability: ability.name.clone(),
                                share,
                            });
                        }
                    }
                    ACTION_INSTANT_KILL => acts.push(Act::Kill {
                        ability: ability.name.clone(),
                    }),
                    ACTION_REVIVE => acts.push(Act::Return),
                    ACTION_EXECUTE_HYDRA_HOOK => {
                        let script = sub.hydra.and_then(|id| ability.scripts.get(&id));
                        if let (Some(script), Some(event)) = (script, action.string(P_HOOK_EVENT)) {
                            acts.push(Act::Hook {
                                script: script.clone(),
                                event: hydra_runner::resolve_event_name(event),
                            });
                        }
                    }
                    known::ACTION_CALL_EFFECT => {
                        if let Some(call) = effect::Call::of(sub, action) {
                            self.apply(&ability, call.effect, true, alive, now, depth + 1, acts);
                        }
                    }
                    ACTION_DISPEL if depth <= CALL_DEPTH => {
                        let named: Vec<(Arc<ZoneAbility>, i64)> = self
                            .running
                            .iter()
                            .filter(|o| {
                                o.ability.effect(o.number).is_some_and(|e| {
                                    e.tags.iter().any(|tag| action.tags.contains(tag))
                                })
                            })
                            .map(|o| (o.ability.clone(), o.number))
                            .collect();
                        for (other, number) in named {
                            self.remove(&other, number, alive, acts);
                        }
                    }
                    _ => {}
                }
            }
        }
    }

    /// Turns the zones whose volume stands at `centre` on or off, and answers
    /// how many there are.
    fn switch(&mut self, centre: [f32; 3], on: bool) -> usize {
        let mut switched = 0;
        for zone in &mut self.zones {
            if Vec3::from(zone.volume.centre).distance(Vec3::from(centre)) < 0.01 {
                zone.on = on;
                switched += 1;
            }
        }
        switched
    }
}

fn zones() -> &'static Mutex<Zones> {
    static ZONES: OnceLock<Mutex<Zones>> = OnceLock::new();
    ZONES.get_or_init(Default::default)
}

/// Every zone name's ability, in lower case.
fn zone_table(install: &tor_vfs::Install, catalog: &PrototypeCatalog) -> HashMap<String, u64> {
    let Ok(fields) = catalog.fields_by_name(install, ZONE_TABLE) else {
        return HashMap::new();
    };
    let Some(Value::Map(rows)) = field(&fields, ZONE_ABILITIES) else {
        return HashMap::new();
    };
    rows.iter()
        .filter_map(|(name, ability)| match name {
            Value::Str(name) => Some((name.trim().to_ascii_lowercase(), as_id(ability)?)),
            _ => None,
        })
        .collect()
}

/// The harmful zones among an area's trigger volumes.
fn read_zones(
    install: &tor_vfs::Install,
    catalog: &PrototypeCatalog,
    parsed: &ParsedArea,
) -> Vec<Zone> {
    let volumes = swtor_story::hydra::phase_triggers(parsed);
    if volumes.is_empty() {
        return Vec::new();
    }
    let table = zone_table(install, catalog);
    let events = swtor_world::spawners::active_events_from_env();
    let events: Vec<&str> = events.iter().map(String::as_str).collect();
    let mut read: HashMap<u64, Option<Arc<ZoneAbility>>> = HashMap::new();
    let mut out = Vec::new();
    for volume in volumes {
        if matches!(volume.kind, TRIGGER_PHASE_INSIDE | TRIGGER_PHASE_GATE) {
            continue;
        }
        let name = volume
            .name
            .trim_end_matches('\0')
            .trim()
            .to_ascii_lowercase();
        let Some(id) = table.get(&name).copied() else {
            continue;
        };
        let ability = read.entry(id).or_insert_with(|| {
            ZoneAbility::read(install, catalog, id)
                .filter(ZoneAbility::harms)
                .map(Arc::new)
        });
        let Some(ability) = ability.clone() else {
            continue;
        };
        let on = ability.starts_on()
            && swtor_world::spawners::event_content_active(&ability.name, &events);
        out.push(Zone {
            volume,
            ability,
            on,
        });
    }
    out
}

/// Reads the area's zones, once for each load of an area.
pub fn load(install: &tor_vfs::Install, catalog: &PrototypeCatalog, parsed: &Arc<ParsedArea>) {
    let Ok(mut held) = zones().lock() else {
        return;
    };
    if std::ptr::eq(held.source.as_ptr(), Arc::as_ptr(parsed)) {
        return;
    }
    let found = read_zones(install, catalog, parsed);
    info!(
        "exhaustion: {} harmful volume(s), {} on, in area {}",
        found.len(),
        found.iter().filter(|z| z.on).count(),
        parsed.area_id
    );
    // The combat log names a hazard as it names any other ability.
    for zone in &found {
        let id = play::rotation::ability(&zone.ability.name);
        let label = swtor_combat_data::arsenal::display_name(&zone.ability.name);
        crate::armory::remember_name(id, label);
    }
    *held = Zones {
        source: Arc::downgrade(parsed),
        area: parsed.area_id.clone(),
        zones: found,
        ..Default::default()
    };
}

/// Where the placed volume `id` stands, in metres.
fn volume_centre(parsed: &ParsedArea, id: u64) -> Option<[f32; 3]> {
    parsed.rooms.iter().find_map(|(_, instances)| {
        let Some(Ok(instances)) = instances else {
            return None;
        };
        if !instances.iter().any(|i| i.id == id) {
            return None;
        }
        let objects: HashMap<u64, &fmt_swtor::area::Instance> =
            instances.iter().map(|i| (i.id, i)).collect();
        let (at, _) = swtor_world::spawners::world_transform(&objects, id)?;
        let m = swtor_world::spawners::GR2_TO_METRES;
        Some([at.x * m, at.y * m, at.z * m])
    })
}

/// "Toggle Exhaustion Volume": turns the placed volumes `ids` on or off.
pub fn toggle(parsed: &ParsedArea, ids: &[u64], on: bool) -> usize {
    let Ok(mut held) = zones().lock() else {
        return 0;
    };
    ids.iter()
        .filter_map(|id| volume_centre(parsed, *id))
        .map(|centre| held.switch(centre, on))
        .sum()
}

/// Runs the zones the player stands in, just before the fight's next step,
/// which then reports what they did.
pub fn step(g: &mut Game, area: &str) {
    let Some((at, alive)) = g
        .world
        .unit(PLAYER)
        .map(|me| (to_bevy(me.position).to_array(), me.alive()))
    else {
        return;
    };
    let acts = {
        let Ok(mut held) = zones().lock() else {
            return;
        };
        let reached = held.area == area && !area.is_empty() && !travel_requests::on_taxi();
        let acts = held.advance(reached.then_some(at), alive, g.world.now);
        travel_requests::set_in_exhaustion(!held.held.is_empty());
        acts
    };
    for act in acts {
        match act {
            Act::Hurt { ability, share } => {
                let whole = g.world.unit(PLAYER).map_or(0, |me| me.max_hp);
                let amount = (whole as f64 * f64::from(share)).round() as i64;
                let id = play::rotation::ability(&ability);
                sim::defeat::hurt_by_area(&mut g.world, PLAYER, id, amount);
            }
            Act::Kill { ability } => {
                let left = g.world.unit(PLAYER).map_or(0, |me| me.hp);
                let id = play::rotation::ability(&ability);
                sim::defeat::hurt_by_area(&mut g.world, PLAYER, id, left);
            }
            Act::Hook { script, event } => {
                let me = || Some(hydra_runner::actors::PLAYER_ACTOR.to_string());
                let ctx = ActorContext {
                    self_actor: me(),
                    object_self: me(),
                    instigator: me(),
                    effect_target: me(),
                    phase_owner: me(),
                    ..Default::default()
                };
                hydra_runner::enqueue_event(&script, &event, area, false, ctx);
            }
            Act::Return => crate::script_requests::ask_return(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fmt_swtor::gom::effect::{Condition, Trigger};

    const TAG: i64 = 77;

    fn trigger(kind: i64, tick_number: Option<i64>) -> Trigger {
        Trigger {
            kind,
            tick_number,
            ..Default::default()
        }
    }

    fn part(triggers: Vec<Trigger>, conditions: &[i64], actions: Vec<known::Action>) -> SubEffect {
        SubEffect {
            conditions: conditions.to_vec(),
            checks: conditions
                .iter()
                .map(|kind| Condition {
                    kind: *kind,
                    ..Default::default()
                })
                .collect(),
            triggers: triggers.iter().map(|t| t.kind).collect(),
            trigger_info: triggers,
            actions,
            hydra: Some(5),
            ..Default::default()
        }
    }

    fn action(kind: i64) -> known::Action {
        known::Action {
            kind,
            ..Default::default()
        }
    }

    /// The shape of the game's drowning: a warning every 3 seconds, a stack
    /// of damage each time, and defeat at the fifth tick.
    fn drowning() -> Arc<ZoneAbility> {
        let call = known::Action {
            ints: vec![(effect::P_EFFECT_NUMBER, 2)],
            ..action(known::ACTION_CALL_EFFECT)
        };
        let hook = known::Action {
            strings: vec![(P_HOOK_EVENT, "ExhaustionDrowning".into())],
            ..action(ACTION_EXECUTE_HYDRA_HOOK)
        };
        let dispel = known::Action {
            tags: vec![TAG],
            ..action(ACTION_DISPEL)
        };
        let damage = known::Action {
            floats: vec![(P_AMOUNT_PERCENT, 0.025)],
            ..action(ACTION_DAMAGE)
        };
        let root = EffectRecord {
            duration_ms: Some(15_000),
            tick_ms: Some(3_000),
            subs: vec![
                part(vec![], &[COND_IS_ALIVE], vec![]),
                part(
                    vec![
                        trigger(TRIGGER_ON_APPLY, None),
                        trigger(TRIGGER_ON_TICK, Some(0)),
                    ],
                    &[],
                    vec![call, hook],
                ),
                part(
                    vec![trigger(TRIGGER_ON_TICK, Some(5))],
                    &[],
                    vec![action(ACTION_INSTANT_KILL)],
                ),
                part(
                    vec![trigger(TRIGGER_ON_PRE_REMOVE, None)],
                    &[],
                    vec![dispel],
                ),
            ],
            ..Default::default()
        };
        let hurting = EffectRecord {
            duration_ms: Some(6_000),
            tick_ms: Some(1_000),
            charges: Some((1, 10)),
            tags: vec![TAG],
            subs: vec![
                part(vec![], &[COND_IF_CALLED_BY_EFFECT, COND_IS_ALIVE], vec![]),
                part(
                    vec![
                        trigger(TRIGGER_ON_APPLY, None),
                        trigger(TRIGGER_ON_REFRESH, None),
                        trigger(TRIGGER_ON_TICK, Some(0)),
                    ],
                    &[],
                    vec![damage],
                ),
            ],
            ..Default::default()
        };
        Arc::new(ZoneAbility {
            name: "abl.world_design.environmental.exhaustion.exhaustion_drowning".into(),
            effects: vec![(1, root), (2, hurting)],
            scripts: HashMap::from([(5, "hyd.test.warning".to_string())]),
        })
    }

    fn one_zone(ability: Arc<ZoneAbility>) -> Zones {
        Zones {
            zones: vec![Zone {
                volume: PhaseTrigger {
                    name: "exh_drowning".into(),
                    centre: [0.0; 3],
                    half: [5.0; 3],
                    ..Default::default()
                },
                on: ability.starts_on(),
                ability,
            }],
            ..Default::default()
        }
    }

    fn hurt(acts: &[Act]) -> f32 {
        acts.iter()
            .map(|a| match a {
                Act::Hurt { share, .. } => *share,
                _ => 0.0,
            })
            .sum()
    }

    #[test]
    fn a_zone_warns_hurts_more_and_defeats() {
        let ability = drowning();
        assert!(ability.harms() && ability.starts_on());
        assert_eq!(ability.roots(), [1]);
        let mut zones = one_zone(ability);
        let inside = Some([0.0; 3]);
        let first = zones.advance(inside, true, 0);
        assert!(first.contains(&Act::Hook {
            script: "hyd.test.warning".into(),
            event: "On Custom:ExhaustionDrowning".into(),
        }));
        assert!((hurt(&first) - 0.025).abs() < 1e-6);
        assert!((hurt(&zones.advance(inside, true, 1_000)) - 0.025).abs() < 1e-6);
        // The second warning adds a charge.
        zones.advance(inside, true, 3_000);
        assert!((hurt(&zones.advance(inside, true, 4_000)) - 0.05).abs() < 1e-6);
        let killed = |acts: &[Act]| acts.iter().any(|a| matches!(a, Act::Kill { .. }));
        assert!(!killed(&zones.advance(inside, true, 14_900)));
        assert!(killed(&zones.advance(inside, true, 15_000)));
    }

    #[test]
    fn leaving_a_zone_ends_its_effects() {
        let mut zones = one_zone(drowning());
        zones.advance(Some([0.0; 3]), true, 0);
        assert_eq!(zones.running.len(), 2);
        zones.advance(Some([50.0, 0.0, 0.0]), true, 500);
        assert!(zones.running.is_empty() && zones.held.is_empty());
        assert!(zones.advance(None, true, 20_000).is_empty());
    }

    #[test]
    fn a_defeated_player_is_not_hurt() {
        let mut zones = one_zone(drowning());
        zones.advance(Some([0.0; 3]), true, 0);
        let acts = zones.advance(Some([0.0; 3]), false, 9_000);
        assert!(hurt(&acts) == 0.0 && zones.running.is_empty());
    }

    #[test]
    fn a_zone_that_does_not_last_hurts_a_player_revived_in_it() {
        let damage = known::Action {
            floats: vec![(P_AMOUNT_PERCENT, 0.1)],
            ..action(ACTION_DAMAGE)
        };
        let burn = EffectRecord {
            subs: vec![part(
                vec![trigger(TRIGGER_ON_APPLY, None)],
                &[],
                vec![damage],
            )],
            ..Default::default()
        };
        let mut zones = one_zone(Arc::new(ZoneAbility {
            name: "abl.world_design.environmental.fire".into(),
            effects: vec![(1, burn)],
            ..Default::default()
        }));
        let inside = Some([0.0; 3]);
        assert!(hurt(&zones.advance(inside, true, 0)) > 0.0);
        assert!(zones.advance(inside, true, 100).is_empty());
        assert!(zones.advance(inside, false, 200).is_empty());
        assert!(hurt(&zones.advance(inside, true, 300)) > 0.0);
        assert!(zones.advance(inside, true, 400).is_empty());
    }

    #[test]
    fn a_deadly_fall_still_returns_the_player() {
        let fall = EffectRecord {
            duration_ms: Some(1_500),
            tick_ms: Some(1_000),
            subs: vec![
                part(
                    vec![trigger(TRIGGER_ON_TICK, Some(1))],
                    &[],
                    vec![action(ACTION_INSTANT_KILL)],
                ),
                part(
                    vec![trigger(TRIGGER_ON_TIMER_EXPIRED, None)],
                    &[COND_IS_DEAD],
                    vec![action(ACTION_REVIVE)],
                ),
            ],
            ..Default::default()
        };
        let mut zones = one_zone(Arc::new(ZoneAbility {
            name: "abl.world_design.environmental.fall".into(),
            effects: vec![(1, fall)],
            ..Default::default()
        }));
        let inside = Some([0.0; 3]);
        zones.advance(inside, true, 0);
        let acts = zones.advance(inside, true, 1_000);
        assert!(acts.iter().any(|a| matches!(a, Act::Kill { .. })));
        assert!(zones.advance(inside, false, 1_200).is_empty());
        assert!(zones.advance(inside, false, 1_500).contains(&Act::Return));
        // Back at the medical center, nothing of the fall is left.
        let away = Some([50.0, 0.0, 0.0]);
        assert!(zones.advance(away, true, 1_600).is_empty());
        assert!(zones.advance(away, true, 9_000).is_empty());
    }

    #[test]
    fn a_script_turns_a_zone_off_and_on() {
        let mut zones = one_zone(drowning());
        assert_eq!(zones.switch([0.0; 3], false), 1);
        assert!(zones.advance(Some([0.0; 3]), true, 0).is_empty());
        assert_eq!(zones.switch([0.0; 3], true), 1);
        assert!(!zones.advance(Some([0.0; 3]), true, 50).is_empty());
        assert_eq!(zones.switch([90.0; 3], false), 0);
    }

    /// The installed game's own drowning and falling abilities. Skipped when
    /// the game is not installed.
    #[test]
    fn the_games_own_zones_defeat_the_player() {
        let Some(root) = tor_vfs::Install::find() else {
            return;
        };
        let Ok(install) = tor_vfs::Install::open(&root) else {
            return;
        };
        let catalog = PrototypeCatalog::with_abilities(&install);
        let table = zone_table(&install, &catalog);
        assert!(table.len() > 300, "{} zones", table.len());
        let read = |zone: &str| {
            Arc::new(
                ZoneAbility::read(&install, &catalog, table[zone]).expect("the zone's ability"),
            )
        };
        let inside = Some([0.0; 3]);

        let drowning = read("exh_drowning");
        assert!(drowning.harms() && drowning.starts_on());
        let mut zones = one_zone(drowning);
        let first = zones.advance(inside, true, 0);
        assert!((hurt(&first) - 0.025).abs() < 1e-6);
        assert!(first.iter().any(|a| matches!(a, Act::Hook { event, .. }
            if event == "On Custom:ExhaustionDrowning")));
        assert!(
            zones
                .advance(inside, true, 15_000)
                .iter()
                .any(|a| matches!(a, Act::Kill { .. }))
        );

        let mut zones = one_zone(read("falling_death"));
        zones.advance(inside, true, 0);
        let acts = zones.advance(inside, true, 1_000);
        assert!(acts.iter().any(|a| matches!(a, Act::Kill { .. })));
        let acts = zones.advance(inside, false, 1_500);
        assert!(acts.contains(&Act::Return));
    }
}
