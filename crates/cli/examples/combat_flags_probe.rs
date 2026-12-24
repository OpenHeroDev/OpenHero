//! Where the ability and effect combat flags sit in the install's `abl.*`
//! records, and what they hold: for each field, how many ability records
//! (`abl.<name>`) and effect records (`abl.<name>/<level>/<n>`) carry it at
//! the top level, how many carry it deeper, and a few samples.
//!
//! Usage:
//!   OPENHERO_GAME_DIR=<install> cargo run --release -p cli --example combat_flags_probe [-- <record name>]
//!
//! With a record name, it prints that record's fields of interest instead.

use std::collections::BTreeMap;

use fmt_swtor::gom::fields::{Field, Value};
use tor_vfs::Install;

const FIELDS: &[(u64, &str)] = &[
    (0x4000_0027_a21e_57ff, "ablIgnoreAlacrity"),
    (0x4000_0027_a21f_1b4e, "effIgnoreAlacrity"),
    (0x4000_0041_c8b3_1e21, "ablCanCastWhileMoving"),
    (0x4000_0040_ec7a_b6c6, "ablRequiresGroundedCaster"),
    (0x4000_004c_bb27_9988, "ablUseableWhileStunned"),
    (0x4000_0041_f90f_5611, "ablUseableWhileSilenced"),
    (0x4000_0001_97d6_d791, "ablBreaksStealth"),
    (0x4000_0009_ae2f_555d, "ablCooldownTimerSpecs"),
    (0x4000_0044_bbf3_b15d, "ablHasSharedCooldown"),
    (0x4000_0000_3d2e_4222, "ablTargetArc"),
    (0x4000_0003_a372_5986, "ablTargetArcOffset"),
    (0x4000_004e_41cd_db6c, "ablGroundTargetReticuleRadius"),
    (0x4000_0000_2f5d_7058, "effStackLimit"),
    (0x4000_0000_2f5d_705b, "effStackLimitIsByCaster"),
    (0x4000_0000_2f5d_7059, "effStackLimitIsByTag"),
    (0x4000_0003_28de_a650, "effStackLimitRelevantTags"),
    (0x4000_0001_d1e4_984e, "effStackLimitIsMultiTarget"),
];

#[derive(Default)]
struct Seen {
    ability_top: usize,
    effect_top: usize,
    nested: usize,
    samples: Vec<String>,
}

fn short(v: &Value) -> String {
    let s = format!("{v:?}");
    if s.len() > 160 {
        format!("{}…", &s[..160])
    } else {
        s
    }
}

fn walk(fields: &[Field], depth: usize, name: &str, seen: &mut BTreeMap<u64, Seen>) {
    for f in fields {
        if let Some(s) = seen.get_mut(&f.id) {
            if depth == 0 {
                if name.contains('/') {
                    s.effect_top += 1;
                } else {
                    s.ability_top += 1;
                }
            } else {
                s.nested += 1;
            }
            if s.samples.len() < 4 {
                s.samples
                    .push(format!("{name} (depth {depth}): {}", short(&f.value)));
            }
        }
        visit(&f.value, depth + 1, name, seen);
    }
}

fn visit(v: &Value, depth: usize, name: &str, seen: &mut BTreeMap<u64, Seen>) {
    match v {
        Value::Object(f) => walk(f, depth, name, seen),
        Value::List(items) => items.iter().for_each(|x| visit(x, depth, name, seen)),
        Value::Map(items) => items.iter().for_each(|(k, x)| {
            visit(k, depth, name, seen);
            visit(x, depth, name, seen);
        }),
        _ => {}
    }
}

/// With `--timers`: the shared cooldown timers (`ablCooldownTimerSpecs`).
/// Each ability lists timer ids; its own id is its private timer. Prints
/// every timer id that more than one ability lists, with the abilities.
fn timers(install: &Install, catalog: &swtor_world::catalog::PrototypeCatalog) {
    const SELF: u64 = 0x4000_0009_ae2f_555c;
    const SPECS: u64 = 0x4000_0009_ae2f_555d;
    const SHARED: u64 = 0x4000_0044_bbf3_b15d;
    let records = catalog.records_starting_with(install, "abl.");
    let mut by_timer: BTreeMap<u64, Vec<String>> = BTreeMap::new();
    let (mut with_self, mut without_self, mut flagged_without_other) = (0, 0, 0);
    for (_, name, fields) in &records {
        if name.contains('/') {
            continue;
        }
        let get = |id| fields.fields.iter().find(|f| f.id == id).map(|f| &f.value);
        let own = match get(SELF) {
            Some(Value::Ref(r) | Value::Ref2(r)) => Some(*r),
            _ => None,
        };
        let specs: Vec<u64> = match get(SPECS) {
            Some(Value::List(items)) => items
                .iter()
                .filter_map(|x| match x {
                    Value::Ref(r) | Value::Ref2(r) => Some(*r),
                    _ => None,
                })
                .collect(),
            _ => continue,
        };
        if own.is_some_and(|o| specs.contains(&o)) {
            with_self += 1;
        } else {
            without_self += 1;
        }
        let shared = matches!(get(SHARED), Some(Value::Bool(true)));
        if shared && specs.iter().all(|s| Some(*s) == own) {
            flagged_without_other += 1;
        }
        for t in specs {
            by_timer.entry(t).or_default().push(format!(
                "{name}{}{}",
                if Some(t) == own { " (own)" } else { "" },
                if shared { " [shared flag]" } else { "" }
            ));
        }
    }
    println!(
        "lists with own id {with_self}, without {without_self}; shared flag but no other timer {flagged_without_other}"
    );
    let multi: Vec<_> = by_timer.iter().filter(|(_, v)| v.len() > 1).collect();
    println!("timers listed by more than one ability: {}", multi.len());
    for (t, names) in multi
        .iter()
        .filter(|(_, v)| {
            v.iter().any(|n| {
                n.starts_with("abl.agent.")
                    || n.starts_with("abl.jedi_knight.")
                    || n.starts_with("abl.sith_warrior.")
            })
        })
        .take(25)
    {
        println!("{t:#x}: {}", names.join(", "));
    }
}

/// With `--param <key>`: every effect action holding the parameter `key`
/// (any value kind), counted by action kind, with player-class samples.
/// With `--param -<kind>`: every action of that kind.
fn params(install: &Install, catalog: &swtor_world::catalog::PrototypeCatalog, key: i64) {
    let records = catalog.records_starting_with(install, "abl.");
    let mut by_kind: BTreeMap<i64, (usize, Vec<String>)> = BTreeMap::new();
    let mut values: BTreeMap<String, usize> = BTreeMap::new();
    let mut nonzero: Vec<String> = vec![];
    for (_, name, fields) in &records {
        if !name.contains('/') {
            continue;
        }
        let r = fmt_swtor::gom::effect::record(&fields.fields);
        for (sub, a) in r.actions() {
            // A negative key asks for every action of that kind instead.
            let has = (key < 0 && a.kind == -key)
                || a.floats.iter().any(|(k, _)| *k == key)
                || a.ints.iter().any(|(k, _)| *k == key)
                || a.strings.iter().any(|(k, _)| *k == key)
                || a.flags.contains(&key);
            if !has {
                continue;
            }
            if let Some((_, v)) = a.ints.iter().find(|(k, _)| *k == key) {
                *values.entry(format!("{}:i{v}", a.kind)).or_insert(0usize) += 1;
            }
            if let Some((_, v)) = a.floats.iter().find(|(k, _)| *k == key) {
                *values.entry(format!("{}:{v}", a.kind)).or_insert(0usize) += 1;
                if *v != 0.0 && nonzero.len() < 12 {
                    nonzero.push(format!("{name} action {}: {v}", a.kind));
                }
            }
            let e = by_kind.entry(a.kind).or_default();
            e.0 += 1;
            let player = [
                "abl.jedi_knight.",
                "abl.sith_warrior.",
                "abl.trooper.",
                "abl.bounty_hunter.",
                "abl.jedi_consular.",
                "abl.sith_inquisitor.",
                "abl.smuggler.",
                "abl.agent.",
            ];
            if e.1.len() < 6 && player.iter().any(|p| name.starts_with(p)) {
                e.1.push(format!(
                    "{name}: floats {:?} ints {:?} flags {:?} triggers {:?} dur {:?}",
                    a.floats, a.ints, a.flags, sub.triggers, r.duration_ms
                ));
            }
        }
    }
    println!("float values by action kind: {values:?}");
    for x in &nonzero {
        println!("  nonzero: {x}");
    }
    for (kind, (n, samples)) in by_kind {
        println!("action {kind}: {n}");
        for x in samples {
            println!("    {x}");
        }
    }
}

/// With `--def <ability>...`: each ability built as the sim's definition
/// through `combat::definition_from_record`, for a level 75 player, with
/// the fields the combat flags fill.
fn defs(install: &Install, catalog: &swtor_world::catalog::PrototypeCatalog, names: &[String]) {
    let source = swtor_world::catalog::InstallSource { catalog, install };
    let (tables, _) = swtor_combat_data::combat::Tables::read(&source);
    let keys = swtor_combat_data::combat::Keys::default();
    // A level 75 premium lightsaber in each hand.
    let saber = tables.weapon.damage(0xe000_34eb_16dd_a0f6, 3, 75);
    let caster = swtor_combat_data::combat::Caster {
        off_hand: saber,
        attacker: swtor_combat_data::combat::Attacker::Player,
        level: 75,
        bonus_damage: 0.0,
        weapon: saber,
    };
    println!("saber: {saber:?}");
    for name in names {
        let fields = match catalog.fields_by_name(install, name) {
            Ok(f) => f,
            Err(e) => {
                println!("{name}: {e}");
                continue;
            }
        };
        let a =
            swtor_combat_data::abilities::Ability::from_record(name, &fields).with_effects(&source);
        match swtor_combat_data::combat::definition_from_record(&a, &tables, &keys, caster) {
            Err(e) => println!("{name}: {e}"),
            Ok(d) => {
                println!(
                    "{name}: flags {:?}\n    shared timers {:x?} arc {} offset {} reticule {} cm\n    threat x{}% change {:?} damage {} type {:?} attack {:?}",
                    d.flags,
                    d.shared_timers,
                    d.target_arc_deg,
                    d.target_arc_offset_deg,
                    d.ground_reticule_cm,
                    d.threat_multiplier,
                    d.threat_change,
                    d.damage,
                    d.damage_type,
                    d.attack
                );
                println!("    stacks cost {:?} gain {:?}", d.stack_cost, d.stack_gain);
                println!("    off-hand actions {:?}", a.off_hand);
                for f in &d.off_hand {
                    println!(
                        "    off-hand strike {}..{}",
                        f.amount(0, 0),
                        f.amount(0, 1000)
                    );
                }
                println!("    follow-ups {:?}", d.follow_ups);
                if let Some(f) = d.formula {
                    println!(
                        "    formula {f:?}\n    at 0 bonus {}..{}, at 1000 bonus {}..{}",
                        f.amount(0, 0),
                        f.amount(0, 1000),
                        f.amount(100_000, 0),
                        f.amount(100_000, 1000)
                    );
                }
                for u in &d.auras {
                    println!(
                        "    aura {:?} stacks {} ignore_alacrity {} knockback {} knockdown {:?} stacking {:?}",
                        u.aura.id,
                        u.aura.max_stacks,
                        u.aura.ignore_alacrity,
                        u.aura.knockback,
                        u.aura.knockdown,
                        u.aura.stacking
                    );
                    println!(
                        "        stealth {} speed {:?} stats {:?} runtime {:?} requires {:?}",
                        u.aura.stealth,
                        u.aura.speed.or(u.aura.slow),
                        u.aura.stats,
                        u.aura.runtime,
                        u.aura.requires
                    );
                    println!(
                        "        on_self {} whom {:?} hidden {} tick {:?} absorb {:?} redirect {:?} knockback_ms {} reactions {}",
                        u.on_self,
                        u.whom,
                        u.aura.hidden,
                        u.aura.tick,
                        u.aura.absorb,
                        u.aura.redirect,
                        u.aura.knockback_ms,
                        u.aura.reactions.len()
                    );
                    println!(
                        "        root {} immune {:?} tags {:?} immune_tags {:?} out_of_range {:?} looks {:?} channel_bound {} duration {}",
                        u.aura.root,
                        u.aura.immune,
                        u.aura.tags,
                        u.aura.immune_tags,
                        u.aura.out_of_range,
                        u.aura.looks,
                        u.aura.channel_bound,
                        u.aura.duration
                    );
                    for r in &u.aura.reactions {
                        println!(
                            "            on {:?} every {} to {:?} checks {:?} deeds {:?}",
                            r.on, r.every, r.to, r.checks, r.deeds
                        );
                    }
                }
            }
        }
    }
}

/// With `--stealth <ability>...`: each stealth ability built as the sim's
/// definition, used by a player in a running sim, then used again. It
/// prints the player's stealth level after each use, and the distances in
/// front of a normal enemy at which that enemy notices the player.
fn stealth(install: &Install, catalog: &swtor_world::catalog::PrototypeCatalog, names: &[String]) {
    use play::{EntityId, Intent};
    use sim::{Unit, World};
    let source = swtor_world::catalog::InstallSource { catalog, install };
    let (tables, _) = swtor_combat_data::combat::Tables::read(&source);
    let keys = swtor_combat_data::combat::Keys::default();
    let saber = tables.weapon.damage(0xe000_34eb_16dd_a0f6, 3, 75);
    let caster = swtor_combat_data::combat::Caster {
        off_hand: saber,
        attacker: swtor_combat_data::combat::Attacker::Player,
        level: 75,
        bonus_damage: 0.0,
        weapon: saber,
    };
    const ME: EntityId = EntityId(1);
    const FOE: EntityId = EntityId(2);
    for name in names {
        let fields = match catalog.fields_by_name(install, name) {
            Ok(f) => f,
            Err(e) => {
                println!("{name}: {e}");
                continue;
            }
        };
        let a =
            swtor_combat_data::abilities::Ability::from_record(name, &fields).with_effects(&source);
        let d = match swtor_combat_data::combat::definition_from_record(&a, &tables, &keys, caster)
        {
            Ok(d) => d,
            Err(e) => {
                println!("{name}: {e}");
                continue;
            }
        };
        let id = d.id;
        let mut w = World::default();
        let me = Unit::new(ME, 100_000, [0, 0, 0], false);
        // A normal enemy 30 m away, facing the player, not in combat.
        let mut foe = Unit::new(FOE, 100_000, [0, 3_000, 0], true);
        foe.facing_deg = 180;
        foe.brain = Some(sim::ai::Brain::new([0, 3_000, 0], vec![], 0));
        w.units = vec![me, foe];
        w.abilities = vec![d];
        // Uses it, prints any refusal, then waits 3 seconds, past the
        // global cooldown.
        let use_it = |w: &mut World| {
            w.step(&[(
                ME,
                Intent::Use {
                    ability: id,
                    aim: play::Aim::None,
                },
            )]);
            for e in &w.events {
                if matches!(e, sim::Event::Refused { .. }) {
                    println!("    {e:?}");
                }
            }
            for _ in 0..3_000 / sim::TICK {
                w.step(&[]);
            }
        };
        use_it(&mut w);
        let on = w.unit(ME).unwrap().stealthed;
        let level = w.stealth_level(ME);
        let speed = w.speed_of(ME);
        let looker = w.unit(FOE).unwrap().clone();
        let mut seen_at = vec![];
        for cm in [3_000, 1_500, 1_000, 500, 300, 200, 150, 100, 50] {
            let mut target = w.unit(ME).unwrap().clone();
            target.position = [0, 3_000 - cm, 0];
            let d2 = i64::from(cm) * i64::from(cm);
            if w.detects(&looker, &target, d2) {
                seen_at.push(cm);
            }
        }
        use_it(&mut w);
        println!(
            "{name}: first use stealthed {on} level {level} speed {speed} seen at {seen_at:?} cm; second use stealthed {} level {}",
            w.unit(ME).unwrap().stealthed,
            w.stealth_level(ME)
        );
    }
}

/// With `--sheet`: a player's sheet with no gear at several levels, for
/// the player table keys 7 and 10, against the practice-based health; then
/// the shipped level 80 loadout's sheet.
fn sheets(install: &Install, catalog: &swtor_world::catalog::PrototypeCatalog) {
    use swtor_combat_data::arsenal;
    let source = swtor_world::catalog::InstallSource { catalog, install };
    let (tables, _) = swtor_combat_data::combat::Tables::read(&source);
    let practice = arsenal::Practice::default();
    for player_key in [7, 10] {
        let keys = swtor_combat_data::combat::Keys {
            player: player_key,
            ..Default::default()
        };
        for level in [1u8, 10, 20, 30, 50, 60, 70, 75, 80] {
            let s = arsenal::player_sheet(
                &tables,
                &keys,
                &practice,
                &arsenal::player_ratings(level, [], 0.0),
            );
            println!(
                "key {player_key} level {level}: sheet health {:.0}, standard enemy health {}, standard healing {:?}, bonus damage {:.1}, crit {:.2}%, surge {:.2}%",
                s.max_health,
                arsenal::npc_base_health(&tables, &keys, &practice, level),
                tables.at(
                    swtor_combat_data::combat::Kind::Healing,
                    player_key,
                    i64::from(level)
                ),
                s.bonus_damage,
                s.crit_percent,
                s.surge_percent,
            );
        }
    }
    for key in [2, 3, 4, 5, 6, 7, 8, 9, 10, 11] {
        let row: Vec<_> = [10i64, 50, 75, 80]
            .iter()
            .map(|l| tables.at(swtor_combat_data::combat::Kind::Damage, key, *l))
            .collect();
        println!("standard damage key {key} at levels 10, 50, 75, 80: {row:?}");
    }
    for (spec, name) in [(0xe000_34eb_16dd_a0f6u64, "lightsaber")] {
        for level in [10i64, 50, 75, 80] {
            println!(
                "{name} q3 level {level}: {:?}",
                tables.weapon.damage(spec, 3, level)
            );
        }
    }
    for class in ["jedi_knight", "jedi_consular", "smuggler", "agent"] {
        let w = arsenal::player_weapon(&source, &tables, arsenal::class_kit(class), 10);
        println!("{class} level 10 weapon: {w:?}");
    }
    let shipped = std::fs::read_to_string("data/combat/loadout.txt").unwrap_or_default();
    let (loadout, problems) =
        swtor_combat_data::combat::read_loadout_from_install(install, &shipped, 80);
    println!("loadout problems: {problems:?}");
    let mut gear = Vec::new();
    for (_, item) in &loadout.items {
        if let Ok(f) = catalog.fields_by_name(install, item) {
            gear.extend(swtor_combat_data::combat::item_stats(&f));
        }
    }
    let keys = swtor_combat_data::combat::Keys {
        player: 7,
        ..Default::default()
    };
    let s = arsenal::player_sheet(
        &tables,
        &keys,
        &practice,
        &arsenal::player_ratings(80, gear, 0.0),
    );
    println!("level 80 shipped gear: {s:?}");
}

/// With `--channels`: every player ability with a channel time
/// (`ablChannelingTime`), with its ticking effect's interval, the keys of
/// that effect's `SetTickRate` time parameters (a first-tick delay would
/// show as a second key), whether the sub-effects that tick also fire on
/// apply, and the ability's alacrity and pushback flags.
fn channels(install: &Install, catalog: &swtor_world::catalog::PrototypeCatalog) {
    use fmt_swtor::gom::effect;
    const PUSHBACK: u64 = 0x4000_000b_733b_dcf7;
    let source = swtor_world::catalog::InstallSource { catalog, install };
    let records = catalog.records_starting_with(install, "abl.");
    let mut shapes: BTreeMap<String, usize> = BTreeMap::new();
    let mut tick_keys: BTreeMap<String, usize> = BTreeMap::new();
    for (_, name, fields) in &records {
        if name.contains('/') {
            continue;
        }
        let a = swtor_combat_data::abilities::Ability::from_record(name, fields);
        let Some(secs) = a.numbers.channeling_seconds.filter(|s| *s > 0.0) else {
            continue;
        };
        let pushback = fields
            .fields
            .iter()
            .any(|f| f.id == PUSHBACK && matches!(f.value, Value::Bool(true)));
        // The tooltip's tokens: (type, multiplier, effect index), from
        // `ablDescriptionTokens`. A channel's damage token multiplies one
        // tick's amount by the ticks the tooltip counts.
        let tokens: Vec<(i64, f32, i64)> = fields
            .fields
            .iter()
            .find(|f| f.id == 0x4000_000a_384b_793a)
            .and_then(|f| match &f.value {
                Value::List(items) => Some(
                    items
                        .iter()
                        .filter_map(|t| match t {
                            Value::Object(fs) => {
                                let g = |id| fs.iter().find(|f| f.id == id).map(|f| &f.value);
                                let kind = match g(0x4000_000a_384b_7939) {
                                    Some(Value::Enum(k) | Value::Int(k)) => *k,
                                    _ => 0,
                                };
                                let mult = match g(0x4000_000a_384b_793c) {
                                    Some(Value::Float(m)) => *m,
                                    _ => 0.0,
                                };
                                let eff = match g(0x4000_000b_a38c_a337) {
                                    Some(Value::Int(e)) => *e,
                                    _ => -1,
                                };
                                Some((kind, mult, eff))
                            }
                            _ => None,
                        })
                        .collect(),
                ),
                _ => None,
            })
            .unwrap_or_default();
        let a = a.with_effects(&source);
        let mut line = format!(
            "{name}: channel {secs}s ignore_alacrity {} pushback {pushback} tokens {tokens:?}",
            a.numbers.ignore_alacrity
        );
        let mut shape = String::from("none");
        for (_, ename, r) in &a.effect_records {
            let Some(tick) = r.tick_ms else { continue };
            // The SetTickRate initializers' time-parameter keys, raw.
            if let Ok(f) = catalog.fields_by_name(install, ename) {
                let mut keys = Vec::new();
                collect_tick_keys(&f.fields, &mut keys);
                *tick_keys.entry(format!("{keys:?}")).or_insert(0) += 1;
            }
            let ticking: Vec<_> = r
                .subs
                .iter()
                .filter(|s| s.triggers.contains(&effect::TRIGGER_ON_TICK))
                .collect();
            let on_apply = ticking
                .iter()
                .filter(|s| s.triggers.contains(&effect::TRIGGER_ON_APPLY))
                .count();
            let tick_numbers: Vec<_> = ticking
                .iter()
                .flat_map(|s| s.trigger_info.iter())
                .filter(|t| t.kind == effect::TRIGGER_ON_TICK)
                .map(|t| t.count)
                .collect();
            line += &format!(
                "\n    {ename}: tick {tick} ms, duration {:?}, ticking subs {}, also on apply {on_apply}, tick numbers {tick_numbers:?}, ignore_alacrity {}",
                r.duration_ms,
                ticking.len(),
                r.ignore_alacrity
            );
            if shape == "none" && !ticking.is_empty() {
                let whole = (secs * 1000.0).round() as i64;
                shape = format!(
                    "{}x{} apply {}",
                    whole / tick.max(1),
                    if whole % tick.max(1) == 0 {
                        "even"
                    } else {
                        "uneven"
                    },
                    on_apply == ticking.len()
                );
            }
        }
        *shapes.entry(shape).or_insert(0) += 1;
        if [
            "abl.jedi_",
            "abl.sith_",
            "abl.trooper.",
            "abl.bounty_",
            "abl.smuggler.",
            "abl.agent.",
            "abl.imperial_agent.",
        ]
        .iter()
        .any(|p| name.starts_with(p))
        {
            println!("{line}");
        }
    }
    println!("shapes (ticks per channel, even, every ticking sub also fires on apply): {shapes:?}");
    println!("SetTickRate time keys: {tick_keys:?}");
}

fn collect_tick_keys(fields: &[Field], out: &mut Vec<String>) {
    const INIT_NAME: u64 = 0x4000_0004_e251_d1d0;
    let is_tick = fields
        .iter()
        .any(|f| f.id == INIT_NAME && matches!(f.value, Value::Enum(9) | Value::Int(9)));
    if is_tick {
        for f in fields {
            if let Value::Map(m) = &f.value {
                for (k, _) in m {
                    out.push(format!("{:x}:{k:?}", f.id & 0xffff_ffff));
                }
            }
        }
        return;
    }
    for f in fields {
        visit_tick(&f.value, out);
    }
}

fn visit_tick(v: &Value, out: &mut Vec<String>) {
    match v {
        Value::Object(f) => collect_tick_keys(f, out),
        Value::List(items) => items.iter().for_each(|x| visit_tick(x, out)),
        Value::Map(items) => items.iter().for_each(|(_, x)| visit_tick(x, out)),
        _ => {}
    }
}

/// With `--pushback`: how many abilities with a cast time
/// (`ablCastingTime`) or a channel time carry `ablUsesSpellPushback`, and
/// the player-class ones each way.
fn pushback(install: &Install, catalog: &swtor_world::catalog::PrototypeCatalog) {
    const PUSHBACK: u64 = 0x4000_000b_733b_dcf7;
    let records = catalog.records_starting_with(install, "abl.");
    let mut counts: BTreeMap<String, usize> = BTreeMap::new();
    for (_, name, fields) in &records {
        if name.contains('/') {
            continue;
        }
        let a = swtor_combat_data::abilities::Ability::from_record(name, fields);
        let cast = a.numbers.casting_seconds.unwrap_or(0.0) > 0.0;
        let channel = a.numbers.channeling_seconds.unwrap_or(0.0) > 0.0;
        let flag = fields
            .fields
            .iter()
            .any(|f| f.id == PUSHBACK && matches!(f.value, Value::Bool(true)));
        let kind = match (cast, channel) {
            (true, _) => "cast",
            (false, true) => "channel",
            _ => "instant",
        };
        *counts.entry(format!("{kind} pushback {flag}")).or_insert(0) += 1;
        if (cast || channel || flag)
            && [
                "abl.jedi_",
                "abl.sith_",
                "abl.trooper.",
                "abl.bounty_",
                "abl.smuggler.",
                "abl.agent.",
            ]
            .iter()
            .any(|p| name.starts_with(p))
        {
            println!("{name}: {kind} pushback {flag}");
        }
    }
    println!("{counts:?}");
}

/// With `--kind <n>`: every player-class effect record holding an action of
/// kind `n`, with that action's parameters and its sub-effect's triggers.
fn kind(install: &Install, catalog: &swtor_world::catalog::PrototypeCatalog, kind: i64) {
    const PLAYER: [&str; 8] = [
        "abl.jedi_knight.",
        "abl.sith_warrior.",
        "abl.trooper.",
        "abl.bounty_hunter.",
        "abl.jedi_consular.",
        "abl.sith_inquisitor.",
        "abl.smuggler.",
        "abl.agent.",
    ];
    let records = catalog.records_starting_with(install, "abl.");
    for (_, name, fields) in &records {
        if !name.contains('/') || !PLAYER.iter().any(|p| name.starts_with(p)) {
            continue;
        }
        let r = fmt_swtor::gom::effect::record(&fields.fields);
        for (sub, a) in r.actions() {
            if a.kind != kind {
                continue;
            }
            println!(
                "{name}: floats {:?} ints {:?} flags {:?} tags {} triggers {:?} dur {:?} tick {:?} hidden {}",
                a.floats,
                a.ints,
                a.flags,
                a.tags.len(),
                sub.triggers,
                r.duration_ms,
                r.tick_ms,
                r.hidden
            );
        }
    }
}

/// With `--census`: every player-class ability built as the sim's
/// definition, one line per aura it leaves, in a stable form for diffing
/// two builds.
fn census(install: &Install, catalog: &swtor_world::catalog::PrototypeCatalog) {
    const PLAYER: [&str; 8] = [
        "abl.jedi_knight.",
        "abl.sith_warrior.",
        "abl.trooper.",
        "abl.bounty_hunter.",
        "abl.jedi_consular.",
        "abl.sith_inquisitor.",
        "abl.smuggler.",
        "abl.agent.",
    ];
    let source = swtor_world::catalog::InstallSource { catalog, install };
    let (tables, _) = swtor_combat_data::combat::Tables::read(&source);
    let keys = swtor_combat_data::combat::Keys::default();
    let saber = tables.weapon.damage(0xe000_34eb_16dd_a0f6, 3, 75);
    let caster = swtor_combat_data::combat::Caster {
        off_hand: None,
        attacker: swtor_combat_data::combat::Attacker::Player,
        level: 75,
        bonus_damage: 1_000.0,
        weapon: saber,
    };
    let records = catalog.records_starting_with(install, "abl.");
    let mut n = 0;
    for (_, name, fields) in &records {
        if name.contains('/') || !PLAYER.iter().any(|p| name.starts_with(p)) {
            continue;
        }
        let a =
            swtor_combat_data::abilities::Ability::from_record(name, fields).with_effects(&source);
        let Ok(d) = swtor_combat_data::combat::definition_from_record(&a, &tables, &keys, caster)
        else {
            continue;
        };
        n += 1;
        for u in &d.auras {
            let x = &u.aura;
            println!(
                "{name} {:?} self={} whom={:?} dur={} stats={:?} slow={:?} speed={:?} tick={:?} absorb={:?} redirect={:?} kb={}/{} kd={:?} stun={} root={} runtime={:?} reactions={}",
                x.id,
                u.on_self,
                u.whom,
                x.duration,
                x.stats,
                x.slow,
                x.speed,
                x.tick,
                x.absorb,
                x.redirect,
                x.knockback,
                x.knockback_ms,
                x.knockdown,
                x.stun,
                x.root,
                x.runtime,
                x.reactions.len()
            );
        }
    }
    eprintln!("{n} abilities");
}

/// With `--trace <ability>...`: each ability built from the install and
/// used by a level 75 player in a running sim, on an enemy 5 m in front
/// (a standard enemy, rank 3, then a strong one, rank 4) or, for a friendly ability, on an
/// ally. Prints the throws, knockdowns, ticks with their damage types,
/// absorbs, auras and, for Guard, how an enemy's hit and an enemy player's
/// hit on the ward are split.
/// With `--interrupt <interrupt> <ward>...`: an enemy starts an
/// interruptible cast, wearing each ward ability's auras in turn (and then
/// none), and the player uses the real interrupt on it. Prints the
/// interrupt's tags, each ward aura's tags and immunities, and whether the
/// cast broke.
fn interrupt_trace(
    install: &Install,
    catalog: &swtor_world::catalog::PrototypeCatalog,
    names: &[String],
) {
    use play::{Aim, EntityId, Intent};
    use sim::{Event, Unit, World};
    let source = swtor_world::catalog::InstallSource { catalog, install };
    let (tables, _) = swtor_combat_data::combat::Tables::read(&source);
    let keys = swtor_combat_data::combat::Keys::default();
    let caster = swtor_combat_data::combat::Caster {
        off_hand: None,
        attacker: swtor_combat_data::combat::Attacker::Player,
        level: 75,
        bonus_damage: 1_000.0,
        weapon: tables.weapon.damage(0xe000_34eb_16dd_a0f6, 3, 75),
    };
    let def_of = |name: &str| {
        let fields = catalog.fields_by_name(install, name).ok()?;
        let a =
            swtor_combat_data::abilities::Ability::from_record(name, &fields).with_effects(&source);
        swtor_combat_data::combat::definition_from_record(&a, &tables, &keys, caster).ok()
    };
    const ME: EntityId = EntityId(1);
    const FOE: EntityId = EntityId(2);
    let Some(kick) = names.first().and_then(|n| def_of(n)) else {
        println!("no interrupt");
        return;
    };
    println!(
        "{}: interrupts {} ms, tags {:?}, refused on {:?}",
        names[0], kick.interrupts, kick.interrupt_tags, kick.interrupt_unless
    );
    let zap_id = play::rotation::ability("trace.zap");
    let mut wards: Vec<Option<&String>> = names[1..].iter().map(Some).collect();
    wards.push(None);
    for ward in wards {
        let mut w = World::default();
        let mut me = Unit::new(ME, 1_000_000, [0, 0, 0], false);
        me.target = Some(FOE);
        me.resource = swtor_prep::combat::Pool::new(100_000, 100_000, 0, 0);
        let mut foe = Unit::new(FOE, 1_000_000, [0, 300, 0], true);
        foe.target = Some(ME);
        foe.toughness = 3;
        w.units = vec![me, foe];
        for u in &mut w.units {
            u.stats.accuracy = 2_000;
            u.stats.defence = 0;
            u.stats.resist = 0;
        }
        let mut zap = sim::AbilityDef::instant(zap_id, 100, 3_000);
        zap.activation = Some(swtor_prep::combat::Activation::Cast { ms: 2_000 });
        zap.interruptible = true;
        w.abilities = vec![kick.clone(), zap];
        let label = match ward {
            Some(n) => {
                let Some(d) = def_of(n) else {
                    println!("  {n}: not built");
                    continue;
                };
                for u in &d.auras {
                    println!(
                        "  {n}: aura {:?} tags {:?} immune to {:?}",
                        u.aura.id, u.aura.tags, u.aura.immune_tags
                    );
                    w.apply_aura(FOE, FOE, &u.aura);
                }
                n.as_str()
            }
            None => "no ward",
        };
        w.step(&[(
            FOE,
            Intent::Use {
                ability: zap_id,
                aim: Aim::Target(ME),
            },
        )]);
        for _ in 0..10 {
            w.step(&[]);
        }
        w.step(&[(
            ME,
            Intent::Use {
                ability: kick.id,
                aim: Aim::Target(FOE),
            },
        )]);
        let broke = w
            .events
            .iter()
            .any(|e| matches!(e, Event::Interrupted { who: FOE, .. }));
        let refused = w.events.iter().find_map(|e| match e {
            Event::Refused { by: ME, why, .. } => Some(format!("{why:?}")),
            _ => None,
        });
        println!(
            "  {label}: cast interrupted {broke}{}",
            refused.map_or(String::new(), |r| format!(" (refused: {r})"))
        );
    }
}

fn trace(install: &Install, catalog: &swtor_world::catalog::PrototypeCatalog, names: &[String]) {
    use play::{Aim, EntityId, Intent};
    use sim::{Event, Unit, World};
    let source = swtor_world::catalog::InstallSource { catalog, install };
    let (tables, _) = swtor_combat_data::combat::Tables::read(&source);
    let keys = swtor_combat_data::combat::Keys::default();
    let saber = tables.weapon.damage(0xe000_34eb_16dd_a0f6, 3, 75);
    let caster = swtor_combat_data::combat::Caster {
        off_hand: None,
        attacker: swtor_combat_data::combat::Attacker::Player,
        level: 75,
        bonus_damage: 1_000.0,
        weapon: saber,
    };
    const ME: EntityId = EntityId(1);
    const FOE: EntityId = EntityId(2);
    const ALLY: EntityId = EntityId(3);
    const RIVAL: EntityId = EntityId(4);
    let hit_id = play::rotation::ability("trace.hit");
    for name in names {
        let Ok(fields) = catalog.fields_by_name(install, name) else {
            println!("{name}: not found");
            continue;
        };
        let a =
            swtor_combat_data::abilities::Ability::from_record(name, &fields).with_effects(&source);
        let d = match swtor_combat_data::combat::definition_from_record(&a, &tables, &keys, caster)
        {
            Ok(d) => d,
            Err(e) => {
                println!("{name}: {e}");
                continue;
            }
        };
        let id = d.id;
        let friendly = d.target_rule == sim::TargetRule::Friendly;
        for toughness in [3u8, 4] {
            let mut w = World::default();
            let mut me = Unit::new(ME, 1_000_000, [0, 0, 0], false);
            me.target = Some(if friendly { ALLY } else { FOE });
            me.resource = swtor_prep::combat::Pool::new(100_000, 100_000, 0, 0);
            let mut foe = Unit::new(FOE, 1_000_000, [0, 500, 0], true);
            foe.toughness = toughness;
            foe.facing_deg = 180;
            foe.brain = Some(sim::ai::Brain::new([0, 500, 0], vec![], 0));
            let ally = Unit::new(ALLY, 1_000_000, [300, 0, 0], false);
            // An enemy player: hostile, with no brain.
            let rival = Unit::new(RIVAL, 1_000_000, [300, 600, 0], true);
            w.units = vec![me, foe, ally, rival];
            for u in &mut w.units {
                u.stats.defence = 0;
                u.stats.resist = 0;
                u.stats.accuracy = 2_000;
                u.stats.crit = 0;
                u.stats.armour = 0;
                u.stats.shield = 0;
            }
            let mut hit = sim::AbilityDef::instant(hit_id, 10_000, 3_000);
            hit.on_gcd = false;
            w.abilities = vec![d.clone(), hit];
            let aim = Aim::Target(if friendly { ALLY } else { FOE });
            w.step(&[(ME, Intent::Use { ability: id, aim })]);
            let mut events: Vec<(u64, Event)> =
                w.events.iter().map(|e| (w.now, e.clone())).collect();
            let start = w.unit(FOE).unwrap().position;
            let mut thrown = w.unit(FOE).unwrap().leaping;
            for _ in 0..1_000 / sim::TICK {
                if thrown.is_none() {
                    thrown = w.unit(FOE).unwrap().leaping;
                }
                w.step(&[]);
                events.extend(w.events.iter().map(|e| (w.now, e.clone())));
            }
            if let Some(l) = thrown {
                println!(
                    "  {name} rank {toughness}: thrown {} cm in {} ms",
                    l.to[1] - l.from[1],
                    l.end - l.start
                );
            }
            // Guard: the foe (an enemy) and the rival (an enemy player) each
            // hit the ward for 10,000.
            if w.auras_on(ALLY).any(|x| x.def.redirect.is_some()) {
                for by in [FOE, RIVAL] {
                    let (ally0, me0) = (w.unit(ALLY).unwrap().hp, w.unit(ME).unwrap().hp);
                    w.units.iter_mut().find(|u| u.id == by).unwrap().target = Some(ALLY);
                    w.step(&[(
                        by,
                        Intent::Use {
                            ability: hit_id,
                            aim: Aim::Target(ALLY),
                        },
                    )]);
                    println!(
                        "  {name}: {} hits the ward for 10000: ward loses {}, guardian loses {}",
                        if by == FOE {
                            "an enemy"
                        } else {
                            "an enemy player"
                        },
                        ally0 - w.unit(ALLY).unwrap().hp,
                        me0 - w.unit(ME).unwrap().hp
                    );
                    for _ in 0..1_000 / sim::TICK {
                        w.step(&[]);
                    }
                }
            }
            for _ in 0..5_000 / sim::TICK {
                w.step(&[]);
                events.extend(w.events.iter().map(|e| (w.now, e.clone())));
            }
            let end = w.unit(FOE).unwrap().position;
            println!(
                "  {name} rank {toughness}: foe moved {} cm, resolve {}",
                end[1] - start[1],
                w.unit(FOE).unwrap().resolve
            );
            for (t, e) in &events {
                match e {
                    Event::KnockedDown { who, until, .. } => {
                        println!("    {t} ms: knocked down {who:?} until {until}")
                    }
                    Event::Stunned { who, until, .. } => {
                        println!("    {t} ms: stunned {who:?} until {until}")
                    }
                    Event::AuraApplied {
                        who, aura, until, ..
                    } => {
                        let def = d.auras.iter().find(|u| u.aura.id == *aura).map(|u| &u.aura);
                        println!(
                            "    {t} ms: aura {aura:?} on {who:?} until {until} {}",
                            def.map_or(String::new(), |x| format!(
                                "stats {:?} tick {:?} absorb {:?} redirect {:?} kb {} hidden {}",
                                x.stats, x.tick, x.absorb, x.redirect, x.knockback, x.hidden
                            ))
                        );
                    }
                    Event::Hit {
                        by,
                        on,
                        ability,
                        amount,
                        absorbed,
                        ..
                    } if *ability != hit_id => {
                        println!(
                            "    {t} ms: hit {by:?} -> {on:?} {ability:?} for {amount} (absorbed {absorbed})"
                        )
                    }
                    Event::Refused { .. } => println!("    {t} ms: {e:?}"),
                    _ => {}
                }
            }
            if friendly {
                break;
            }
        }
    }
}

fn main() {
    let game_dir = std::env::var("OPENHERO_GAME_DIR").expect("OPENHERO_GAME_DIR");
    let install = Install::open(std::path::Path::new(&game_dir)).expect("open install");
    let catalog = swtor_world::catalog::PrototypeCatalog::with_abilities(&install);
    if std::env::args().nth(1).as_deref() == Some("--desc") {
        for name in std::env::args().skip(2) {
            let Ok(f) = catalog.fields_by_name(&install, &name) else {
                println!("{name}: not found");
                continue;
            };
            let a = swtor_combat_data::abilities::Ability::from_record(&name, &f);
            let id = play::AbilityId(0);
            let Some(r) = a.name_ref.clone() else {
                println!("{name}: no string ref");
                continue;
            };
            let refs = vec![(id, r)];
            let names = swtor_combat_data::abilities::english_names(&install, &refs);
            let descs = swtor_combat_data::abilities::english_descriptions(&install, &refs);
            println!("{name}: {:?}: {:?}", names.get(&id), descs.get(&id));
        }
        return;
    }
    if std::env::args().nth(1).as_deref() == Some("--items") {
        for name in std::env::args().skip(2) {
            match catalog.fields_by_name(&install, &name) {
                Ok(f) => {
                    let ids: Vec<String> = f.fields.iter().map(|x| format!("{:x}", x.id)).collect();
                    println!(
                        "{name}: stats {:?}; fields {}",
                        swtor_combat_data::combat::item_stats(&f),
                        ids.join(" ")
                    );
                }
                Err(e) => println!("{name}: {e}"),
            }
        }
        return;
    }
    if std::env::args().nth(1).as_deref() == Some("--sheet") {
        sheets(&install, &catalog);
        return;
    }
    if std::env::args().nth(1).as_deref() == Some("--channels") {
        channels(&install, &catalog);
        return;
    }
    if std::env::args().nth(1).as_deref() == Some("--pushback") {
        pushback(&install, &catalog);
        return;
    }
    if std::env::args().nth(1).as_deref() == Some("--timers") {
        timers(&install, &catalog);
        return;
    }
    if std::env::args().nth(1).as_deref() == Some("--def") {
        let names: Vec<String> = std::env::args().skip(2).collect();
        defs(&install, &catalog, &names);
        return;
    }
    if std::env::args().nth(1).as_deref() == Some("--stealth") {
        let names: Vec<String> = std::env::args().skip(2).collect();
        stealth(&install, &catalog, &names);
        return;
    }
    if std::env::args().nth(1).as_deref() == Some("--enums") {
        let want = std::env::args()
            .nth(2)
            .unwrap_or_default()
            .to_ascii_lowercase();
        let bytes = install
            .read("/resources/systemgenerated/client.gom")
            .expect("client.gom")
            .expect("read");
        let recs = fmt_swtor::gom::schema::read(&bytes).expect("schema");
        for r in &recs {
            if fmt_swtor::gom::schema::kind(r) != fmt_swtor::gom::schema::Kind::Enum {
                continue;
            }
            let Ok(vals) = fmt_swtor::gom::schema::enum_values(r) else {
                continue;
            };
            if vals.iter().any(|v| v.to_ascii_lowercase().contains(&want)) {
                println!("{vals:?}");
            }
        }
        return;
    }
    if std::env::args().nth(1).as_deref() == Some("--interrupt") {
        let names: Vec<String> = std::env::args().skip(2).collect();
        interrupt_trace(&install, &catalog, &names);
        return;
    }
    if std::env::args().nth(1).as_deref() == Some("--trace") {
        let names: Vec<String> = std::env::args().skip(2).collect();
        trace(&install, &catalog, &names);
        return;
    }
    if std::env::args().nth(1).as_deref() == Some("--census") {
        census(&install, &catalog);
        return;
    }
    if std::env::args().nth(1).as_deref() == Some("--kind") {
        let k: i64 = std::env::args()
            .nth(2)
            .and_then(|k| k.parse().ok())
            .expect("kind");
        kind(&install, &catalog, k);
        return;
    }
    if std::env::args().nth(1).as_deref() == Some("--param") {
        let key: i64 = std::env::args()
            .nth(2)
            .and_then(|k| k.parse().ok())
            .expect("key");
        params(&install, &catalog, key);
        return;
    }
    if let Some(one) = std::env::args().nth(1) {
        let fields = catalog.fields_by_name(&install, &one).expect("record");
        for f in &fields.fields {
            let label = FIELDS
                .iter()
                .find(|(id, _)| *id == f.id)
                .map_or("", |(_, n)| n);
            println!("{:#x} {label} = {}", f.id, short(&f.value));
        }
        return;
    }
    let records = catalog.records_starting_with(&install, "abl.");
    let mut seen: BTreeMap<u64, Seen> = FIELDS
        .iter()
        .map(|(id, _)| (*id, Seen::default()))
        .collect();
    for (_, name, fields) in &records {
        walk(&fields.fields, 0, name, &mut seen);
    }
    println!("# {} abl records", records.len());
    for (id, label) in FIELDS {
        let s = &seen[id];
        println!(
            "{label} {id:#x}: ability top {}, effect top {}, nested {}",
            s.ability_top, s.effect_top, s.nested
        );
        for x in &s.samples {
            println!("    {x}");
        }
    }
}
