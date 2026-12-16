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
    for (t, names) in multi.iter().filter(|(_, v)| v.iter().any(|n| n.starts_with("abl.agent.") || n.starts_with("abl.jedi_knight.") || n.starts_with("abl.sith_warrior."))).take(25) {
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
            let player = ["abl.jedi_knight.", "abl.sith_warrior.", "abl.trooper.", "abl.bounty_hunter.", "abl.jedi_consular.", "abl.sith_inquisitor.", "abl.smuggler.", "abl.agent."];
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
    let (tables, _) = swtor_world::combat::Tables::read(&source);
    let keys = swtor_world::combat::Keys::default();
    // A level 75 premium lightsaber in each hand.
    let saber = tables.weapon.damage(0xe000_34eb_16dd_a0f6, 3, 75);
    let caster = swtor_world::combat::Caster {
        off_hand: saber,
        attacker: swtor_world::combat::Attacker::Player,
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
        let a = swtor_world::abilities::Ability::from_record(name, &fields).with_effects(&source);
        match swtor_world::combat::definition_from_record(&a, &tables, &keys, caster) {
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
                println!("    off-hand actions {:?}", a.off_hand);
                for f in &d.off_hand {
                    println!("    off-hand strike {}..{}", f.amount(0, 0), f.amount(0, 1000));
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
                        u.aura.id, u.aura.max_stacks, u.aura.ignore_alacrity, u.aura.knockback, u.aura.knockdown, u.aura.stacking
                    );
                }
            }
        }
    }
}

/// With `--sheet`: a player's sheet with no gear at several levels, for
/// the player table keys 7 and 10, against the practice-based health; then
/// the shipped level 80 loadout's sheet.
fn sheets(install: &Install, catalog: &swtor_world::catalog::PrototypeCatalog) {
    use swtor_world::arsenal;
    let source = swtor_world::catalog::InstallSource { catalog, install };
    let (tables, _) = swtor_world::combat::Tables::read(&source);
    let practice = arsenal::Practice::default();
    for player_key in [7, 10] {
        let keys = swtor_world::combat::Keys {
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
                tables.at(swtor_world::combat::Kind::Healing, player_key, i64::from(level)),
                s.bonus_damage,
                s.crit_percent,
                s.surge_percent,
            );
        }
    }
    for key in [2, 3, 4, 5, 6, 7, 8, 9, 10, 11] {
        let row: Vec<_> = [10i64, 50, 75, 80]
            .iter()
            .map(|l| tables.at(swtor_world::combat::Kind::Damage, key, *l))
            .collect();
        println!("standard damage key {key} at levels 10, 50, 75, 80: {row:?}");
    }
    for (spec, name) in [(0xe000_34eb_16dd_a0f6u64, "lightsaber")] {
        for level in [10i64, 50, 75, 80] {
            println!("{name} q3 level {level}: {:?}", tables.weapon.damage(spec, 3, level));
        }
    }
    for class in ["jedi_knight", "jedi_consular", "smuggler", "agent"] {
        let w = arsenal::player_weapon(
            &source,
            &tables,
            arsenal::class_kit(class),
            10,
        );
        println!("{class} level 10 weapon: {w:?}");
    }
    let shipped = std::fs::read_to_string("data/combat/loadout.txt").unwrap_or_default();
    let (loadout, problems) =
        swtor_world::combat::read_loadout_from_install(install, &shipped, 80);
    println!("loadout problems: {problems:?}");
    let mut gear = Vec::new();
    for (_, item) in &loadout.items {
        if let Ok(f) = catalog.fields_by_name(install, item) {
            gear.extend(swtor_world::combat::item_stats(&f));
        }
    }
    let keys = swtor_world::combat::Keys {
        player: 7,
        ..Default::default()
    };
    let s = arsenal::player_sheet(&tables, &keys, &practice, &arsenal::player_ratings(80, gear, 0.0));
    println!("level 80 shipped gear: {s:?}");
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
            let a = swtor_world::abilities::Ability::from_record(&name, &f);
            let id = play::AbilityId(0);
            let Some(r) = a.name_ref.clone() else {
                println!("{name}: no string ref");
                continue;
            };
            let refs = vec![(id, r)];
            let names = swtor_world::abilities::english_names(&install, &refs);
            let descs = swtor_world::abilities::english_descriptions(&install, &refs);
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
                        swtor_world::combat::item_stats(&f),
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
    if std::env::args().nth(1).as_deref() == Some("--timers") {
        timers(&install, &catalog);
        return;
    }
    if std::env::args().nth(1).as_deref() == Some("--def") {
        let names: Vec<String> = std::env::args().skip(2).collect();
        defs(&install, &catalog, &names);
        return;
    }
    if std::env::args().nth(1).as_deref() == Some("--enums") {
        let want = std::env::args().nth(2).unwrap_or_default().to_ascii_lowercase();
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
    if std::env::args().nth(1).as_deref() == Some("--param") {
        let key: i64 = std::env::args().nth(2).and_then(|k| k.parse().ok()).expect("key");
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
    let mut seen: BTreeMap<u64, Seen> = FIELDS.iter().map(|(id, _)| (*id, Seen::default())).collect();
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
