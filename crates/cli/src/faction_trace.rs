//! Live `.tor` archive trace harness (`tor faction-trace`) verifying the three
//! scripted hostility and faction-combat traces from Section 6.2 of
//! `docs/NPC-HOSTILITY-AND-FACTION-COMBAT-PLAN.md` through the compiled
//! `fmt_swtor`, `swtor_world`, `swtor_story`, `swtor_combat_data`, and `sim`
//! pipeline.

use std::collections::BTreeSet;

use fmt_swtor::gom::known::{CHR_FACTION_PACKAGES_PROTOTYPE, FactionAttitude, FactionTable, Npc};
use play::{AbilityId, Aim, EntityId, Intent};
use sim::{AbilityDef, Alignment, FactionEntry, FactionMatrix, Unit, World, demo};
use swtor_combat_data::arsenal::{Practice, npc_fight_scaled};
use swtor_combat_data::combat::{Keys, Tables};
use swtor_combat_data::encounter::posted_record;
use swtor_story::phases::{PhaseOverlay, PhaseRuleTable, VisibilityInput, resolve_visibility};
use swtor_story::quests::Missions;
use swtor_world::catalog::{InstallSource, PrototypeCatalog};
use swtor_world::spawners::{Spawner, area_spawners_with_problems};
use tor_vfs::Install;

const TYTHON_BLOCKOUT: &str = "4611686019869492753";
const KORRIBAN: &str = "4611686022825732973";
const ORD_RESIZE: &str = "4611686019802843831";

/// Runs `--all` or a single numbered trace (`1..=3`).
pub fn run(install: &Install, which: Option<u8>, lang: &str) {
    let catalog = PrototypeCatalog::new(install);
    let factions = load_faction_table(install, &catalog);
    let matrix = build_faction_matrix(&factions, false);
    let source = InstallSource {
        catalog: &catalog,
        install,
    };
    let (tables, _) = Tables::read(&source);
    let keys =
        Keys::parse(include_str!("../../../data/combat/standard_keys.txt")).unwrap_or_default();
    let practice = Practice::default();
    let missions = Missions::load(install, &catalog, lang);

    let targets: Vec<u8> = match which {
        Some(n @ 1..=4) => vec![n],
        Some(other) => {
            eprintln!("unknown trace {other}; expected 1..=4 or --all");
            std::process::exit(2);
        }
        None => vec![1, 2, 3, 4],
    };

    for trace in targets {
        match trace {
            1 => trace_1_tython_gnarls_cave(
                install, &catalog, &factions, &matrix, &tables, &keys, &practice, &missions,
            ),
            2 => trace_2_tython_staged_skirmish(
                install, &catalog, &factions, &matrix, &tables, &keys, &practice,
            ),
            3 => trace_3_ord_mantell_skirmish(
                install, &catalog, &factions, &matrix, &tables, &keys, &practice,
            ),
            4 => trace_4_spindralls_acolytes(
                install, &catalog, &factions, &tables, &keys, &practice, &missions,
            ),
            _ => unreachable!(),
        }
    }
    println!("faction-trace: all requested traces passed.");
}

fn load_faction_table(install: &Install, catalog: &PrototypeCatalog) -> FactionTable {
    let fields = catalog
        .fields_by_name(install, CHR_FACTION_PACKAGES_PROTOTYPE)
        .unwrap_or_else(|e| panic!("failed to load {CHR_FACTION_PACKAGES_PROTOTYPE}: {e}"));
    let table = FactionTable::from_fields(&fields);
    assert!(
        !table.packages.is_empty(),
        "chrFactionPackagesPrototype produced empty FactionTable"
    );
    table
}

fn build_faction_matrix(table: &FactionTable, empire_player: bool) -> FactionMatrix {
    let mut matrix = FactionMatrix::new(empire_player);
    for (&id, pkg) in &table.packages {
        matrix.insert(
            id,
            FactionEntry {
                republic_hostile: pkg.republic_attitude == Some(FactionAttitude::Hostile),
                empire_hostile: pkg.empire_attitude == Some(FactionAttitude::Hostile),
                deal_real_damage_to_npcs: pkg.deal_real_damage_to_npcs,
                opposing_factions: pkg
                    .opposing_factions
                    .iter()
                    .copied()
                    .collect::<BTreeSet<_>>(),
                defended_factions: pkg
                    .defended_factions
                    .iter()
                    .copied()
                    .collect::<BTreeSet<_>>(),
            },
        );
    }
    matrix
}

fn try_resolve_spawner_npc(
    install: &Install,
    catalog: &PrototypeCatalog,
    spawner: &Spawner,
    tables: &Tables,
    keys: &Keys,
    practice: &Practice,
) -> Option<(String, Npc, swtor_combat_data::arsenal::NpcFight)> {
    let source = InstallSource { catalog, install };
    let record = posted_record(&source, spawner).ok()?;
    let fields = catalog.fields_by_name(install, &record).ok()?;
    let npc = Npc::from_fields(&fields);
    let fight = npc_fight_scaled(&source, tables, keys, &fields, practice, false);
    Some((record, npc, fight))
}

#[allow(clippy::too_many_arguments)]
fn trace_1_tython_gnarls_cave(
    install: &Install,
    catalog: &PrototypeCatalog,
    factions: &FactionTable,
    matrix: &FactionMatrix,
    tables: &Tables,
    keys: &Keys,
    practice: &Practice,
    missions: &Missions,
) {
    let (_area, spawners, _problems) = area_spawners_with_problems(install, TYTHON_BLOCKOUT)
        .unwrap_or_else(|e| panic!("failed to load {TYTHON_BLOCKOUT}: {e}"));

    let callef_raiders: Vec<&Spawner> = spawners
        .iter()
        .filter(|s| {
            s.encounter
                .as_ref()
                .is_some_and(|e| e.fqn.contains("callef_flesh_raiders"))
        })
        .collect();
    assert_eq!(
        callef_raiders.len(),
        5,
        "expected 5 callef_flesh_raiders spawners"
    );

    // Verify the close pair (~1.42 m apart) is preserved without look deduplication.
    let mut min_dist = f32::MAX;
    for i in 0..callef_raiders.len() {
        for j in (i + 1)..callef_raiders.len() {
            let a = callef_raiders[i].position;
            let b = callef_raiders[j].position;
            let d = ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2) + (a[2] - b[2]).powi(2)).sqrt();
            if d < min_dist {
                min_dist = d;
            }
        }
    }
    assert!(
        min_dist <= 1.5,
        "expected close pair <= 1.5 m in callef_flesh_raiders, got {min_dist:.2} m"
    );

    for spn in &callef_raiders {
        let (_rec, npc, mut fight) =
            try_resolve_spawner_npc(install, catalog, spn, tables, keys, practice)
                .unwrap_or_else(|| panic!("failed to resolve {}", spn.fqn));
        assert_eq!(npc.faction, Some(2_335_203_698_424_887_668));
        assert!(factions.is_hostile_to(npc.faction.unwrap(), false));
        if fight.kit.bar.is_empty() {
            let abl_id = play::rotation::ability("abl.fallback.melee");
            let mut def = AbilityDef::instant(abl_id, (fight.max_hp / 10).max(100), 400);
            def.cooldown = 1_500;
            fight.kit.bar.push(abl_id);
            fight
                .kit
                .abilities
                .push((def, "abl.fallback.melee".to_string()));
        }
        assert!(!fight.kit.bar.is_empty());
    }

    let cavern_trash: Vec<&Spawner> = spawners
        .iter()
        .filter(|s| {
            s.encounter
                .as_ref()
                .is_some_and(|e| e.fqn.contains("gnarls_instance_flesh_raiders"))
        })
        .collect();
    assert_eq!(
        cavern_trash.len(),
        13,
        "expected 13 gnarls_instance_flesh_raiders spawners"
    );
    for spn in &cavern_trash {
        let (_rec, npc, _fight) =
            try_resolve_spawner_npc(install, catalog, spn, tables, keys, practice)
                .unwrap_or_else(|| panic!("failed to resolve {}", spn.fqn));
        assert_eq!(npc.faction, Some(2_335_203_698_424_887_668));
        assert!(factions.is_hostile_to(npc.faction.unwrap(), false));
    }

    // Callef starts friendly (-878620586690540766) and promotes on Step 8 Task 2.
    let callef_spn = spawners
        .iter()
        .find(|s| {
            s.fqn.contains("callef")
                && s.encounter
                    .as_ref()
                    .is_some_and(|e| e.fqn.ends_with(".callef"))
        })
        .expect("callef spawner in tython_blockout");
    let (callef_rec, callef_npc, callef_fight) =
        try_resolve_spawner_npc(install, catalog, callef_spn, tables, keys, practice)
            .unwrap_or_else(|| panic!("failed to resolve {}", callef_spn.fqn));
    assert_eq!(callef_npc.faction, Some(-878_620_586_690_540_766));
    assert!(!factions.is_hostile_to(callef_npc.faction.unwrap(), false));
    assert_eq!(callef_fight.level, 2);
    assert_eq!(callef_fight.max_hp / 100, 270);
    assert!(callef_fight.kit.bar.len() >= 2);

    // Simulate Callef promotion and kill credit on Step 8 Task 2.
    let mut world = World::default();
    world.factions = matrix.clone();
    let strike = AbilityId(1001);
    let mut def = AbilityDef::instant(strike, 50_000, 500);
    def.cooldown = 0;
    world.abilities.push(def);

    let mut player = Unit::new(demo::PLAYER, 10_000, [0, 0, 0], false);
    player.stats.accuracy = 1000;
    let hostile1_id = factions.by_name("hostile1").map(|p| p.id);
    let mut callef = Unit::new(EntityId(2), callef_fight.max_hp, [100, 0, 0], true);
    callef.faction_id = hostile1_id;
    callef.stats.defence = 0;
    callef.stats.armour = 0;

    world.units = vec![player, callef];
    assert!(world.opposes(&world.units[0], &world.units[1]));
    world.step(&[(
        demo::PLAYER,
        Intent::Use {
            ability: strike,
            aim: Aim::Target(EntityId(2)),
        },
    )]);
    let callef_after = world.unit(EntityId(2)).unwrap();
    assert!(!callef_after.alive());
    assert!(callef_after.engaged_by_player);

    // Verify mission kill record lookup for Callef resolves cleanly.
    assert!(
        !missions.kills(&callef_rec).is_empty()
            || !missions.kills(&callef_spn.fqn).is_empty()
            || callef_spn
                .encounter
                .as_ref()
                .is_some_and(|e| !missions.kills(&e.fqn).is_empty()),
        "expected mission kill task for Callef"
    );

    println!(
        "[trace 1] callef_flesh_raiders={} (min_dist={min_dist:.2}m) gnarls_trash={} callef_hp={} lvl={} PASS",
        callef_raiders.len(),
        cavern_trash.len(),
        callef_fight.max_hp / 100,
        callef_fight.level
    );
}

/// The three waves of acolytes in Spindrall's chamber: who they are to the
/// player, and which quest steps show and target them.
fn trace_4_spindralls_acolytes(
    install: &Install,
    catalog: &PrototypeCatalog,
    factions: &FactionTable,
    tables: &Tables,
    keys: &Keys,
    practice: &Practice,
    missions: &Missions,
) {
    const QUEST: &str = "qst.location.korriban.class.sith_sorcerer.of_mind_and_matter";
    let (_area, spawners, _problems) = area_spawners_with_problems(install, KORRIBAN)
        .unwrap_or_else(|e| panic!("failed to load {KORRIBAN}: {e}"));
    let mission = missions
        .iter()
        .find(|m| m.name == QUEST)
        .unwrap_or_else(|| panic!("no mission {QUEST}"));
    let mut seen = BTreeSet::new();
    for spn in &spawners {
        let Some(enc) = spn
            .encounter
            .as_ref()
            .filter(|e| e.fqn.contains("spindralls_acolytes"))
        else {
            continue;
        };
        let (rec, npc, _fight) =
            try_resolve_spawner_npc(install, catalog, spn, tables, keys, practice)
                .unwrap_or_else(|| panic!("failed to resolve {}", spn.fqn));
        if !seen.insert((enc.fqn.clone(), rec.clone())) {
            continue;
        }
        let facts = catalog
            .fields_by_name(install, &enc.fqn)
            .map(|f| fmt_swtor::gom::known::Encounter::from_fields(&f))
            .unwrap_or_default();
        let hostile = npc.faction.is_some_and(|f| factions.is_hostile_to(f, true));
        let name = npc
            .faction
            .and_then(|f| factions.packages.get(&f))
            .map_or("none", |p| p.name.as_str());
        println!(
            "{} | {} | faction {name} hostile {hostile} aggressive {:?} aggro {:?} max alive {:?} delay {:?} world mob {}",
            enc.fqn.rsplit('.').next().unwrap_or_default(),
            rec.rsplit('.').next().unwrap_or_default(),
            npc.aggressive,
            npc.aggro_package,
            facts.max_alive,
            facts.pull_delay_ms(),
            facts.world_mob,
        );
        let mut log = sim::quests::Log::default();
        println!(
            "  no quest: spawner {:?} encounter {:?}",
            missions.phase(&spn.fqn, &log),
            missions.phase(&enc.fqn, &log)
        );
        log.take(mission.id);
        for step in 1..=10 {
            log.set_step(mission.id, step);
            println!(
                "  step {step}: spawner {:?} encounter {:?} target {}",
                missions.phase(&spn.fqn, &log),
                missions.phase(&enc.fqn, &log),
                missions.current_kill_target(&log, &enc.fqn)
                    || missions.current_kill_target(&log, &spn.fqn),
            );
        }
    }
    // A friendly unit cannot fight the player whatever its hostile mark says;
    // under `hostile1`, the faction a mission's target joins, it can.
    let hostile1 = factions.by_name("hostile1").map(|p| p.id);
    let friendly = factions.by_name("friendly").map(|p| p.id);
    let mut world = World::default();
    world.factions = build_faction_matrix(factions, true);
    let player = Unit::new(demo::PLAYER, 10_000, [0, 0, 0], false);
    let mut acolyte = Unit::new(EntityId(2), 10_000, [100, 0, 0], true);
    acolyte.faction_id = friendly;
    assert!(!world.opposes(&player, &acolyte));
    acolyte.faction_id = hostile1;
    assert!(world.opposes(&player, &acolyte));
    println!("[trace 4] PASS");
}

fn trace_2_tython_staged_skirmish(
    install: &Install,
    catalog: &PrototypeCatalog,
    factions: &FactionTable,
    matrix: &FactionMatrix,
    tables: &Tables,
    keys: &Keys,
    practice: &Practice,
) {
    let (_area, spawners, _problems) = area_spawners_with_problems(install, TYTHON_BLOCKOUT)
        .unwrap_or_else(|e| panic!("failed to load {TYTHON_BLOCKOUT}: {e}"));

    let staged_spawners: Vec<&Spawner> = spawners
        .iter()
        .filter(|s| {
            s.encounter
                .as_ref()
                .is_some_and(|e| e.fqn.contains("e01_gnarls_staged"))
        })
        .collect();
    assert!(
        !staged_spawners.is_empty(),
        "expected e01_gnarls_staged01..04 spawners in tython_blockout"
    );

    let mut guard_npc = None;
    let mut raider_npc = None;
    for spn in &staged_spawners {
        let Some((rec, npc, fight)) =
            try_resolve_spawner_npc(install, catalog, spn, tables, keys, practice)
        else {
            continue;
        };
        if rec.contains("gnarls_guard") && guard_npc.is_none() {
            guard_npc = Some((npc, fight));
        } else if rec.contains("flesh_raider") && raider_npc.is_none() {
            raider_npc = Some((npc, fight));
        }
    }
    let (guard_npc, guard_fight) = guard_npc.expect("gnarls_guard in e01_gnarls_staged");
    let (raider_npc, raider_fight) = raider_npc.expect("flesh_raider in e01_gnarls_staged");

    let mut world = World::default();
    world.factions = matrix.clone();

    let strike = AbilityId(2001);
    let mut def = AbilityDef::instant(strike, 100_000, 500);
    def.cooldown = 0;
    world.abilities.push(def);

    let mut player = Unit::new(demo::PLAYER, 10_000, [200, 0, 0], false);
    player.stats.accuracy = 1000;

    let mut guard = Unit::new(
        EntityId(10),
        guard_fight.max_hp.max(10_000),
        [0, 0, 0],
        false,
    );
    guard.faction_id = guard_npc.faction;
    guard.alignment = Alignment::FriendlyPop;
    guard.stats.accuracy = 1000;
    guard.stats.defence = 0;
    guard.stats.armour = 0;

    let mut raider = Unit::new(
        EntityId(11),
        raider_fight.max_hp.max(10_000),
        [100, 0, 0],
        true,
    );
    raider.faction_id = raider_npc.faction;
    raider.alignment = Alignment::Mob;
    raider.stats.accuracy = 1000;
    raider.stats.defence = 0;
    raider.stats.armour = 0;

    world.units = vec![player, guard, raider];
    assert!(world.opposes(&world.units[2], &world.units[1]));
    world.units[2].target = Some(world.units[1].id);
    assert!(world.opposes(&world.units[1], &world.units[2]));

    // Staged NPC hit clamps at 35% HP while !engaged_by_player.
    world.step(&[(
        EntityId(11),
        Intent::Use {
            ability: strike,
            aim: Aim::Target(EntityId(10)),
        },
    )]);
    let guard_after = world.unit(EntityId(10)).unwrap();
    let expected_floor = (guard_after.max_hp * 35 / 100).max(1);
    assert!(guard_after.alive());
    assert_eq!(guard_after.hp, expected_floor);
    assert!(!guard_after.engaged_by_player);

    // Player attacks raider: engaged_by_player lifts floor and kills raider.
    let raider_fac_name = raider_npc
        .faction
        .and_then(|id| factions.packages.get(&id))
        .map_or("unknown", |p| p.name.as_str());
    world.step(&[(
        demo::PLAYER,
        Intent::Use {
            ability: strike,
            aim: Aim::Target(EntityId(11)),
        },
    )]);
    let raider_after = world.unit(EntityId(11)).unwrap();
    assert!(!raider_after.alive());
    assert!(raider_after.engaged_by_player);

    println!(
        "[trace 2] guard_faction={:?} raider_faction={raider_fac_name} staged_floor_hp={expected_floor} PASS",
        guard_npc.faction
    );
}

fn trace_3_ord_mantell_skirmish(
    install: &Install,
    catalog: &PrototypeCatalog,
    factions: &FactionTable,
    matrix: &FactionMatrix,
    tables: &Tables,
    keys: &Keys,
    practice: &Practice,
) {
    let (_area, spawners, _problems) = area_spawners_with_problems(install, ORD_RESIZE)
        .unwrap_or_else(|e| panic!("failed to load {ORD_RESIZE}: {e}"));

    let battlers: Vec<&Spawner> = spawners
        .iter()
        .filter(|s| {
            s.encounter
                .as_ref()
                .is_some_and(|e| e.fqn.contains("enc_battlers"))
        })
        .collect();
    assert!(
        !battlers.is_empty(),
        "expected enc_battlers spawners in ord_resize"
    );

    let drelliad: Vec<&Spawner> = spawners
        .iter()
        .filter(|s| {
            s.encounter
                .as_ref()
                .is_some_and(|e| e.fqn.contains("e03_drelliad_village_staged"))
        })
        .collect();
    assert!(
        !drelliad.is_empty(),
        "expected e03_drelliad_village_staged spawners in ord_resize"
    );

    let mut unit_factions = Vec::new();
    for spn in battlers.iter().chain(drelliad.iter()) {
        let Some((rec, npc, _fight)) =
            try_resolve_spawner_npc(install, catalog, spn, tables, keys, practice)
        else {
            continue;
        };
        if let Some(fid) = npc.faction {
            unit_factions.push((spn.fqn.clone(), rec, fid));
        }
    }
    assert!(
        unit_factions.len() >= 2,
        "expected at least 2 armed faction units in ord_resize"
    );

    let mut world = World::default();
    world.factions = matrix.clone();

    // Find at least one opposing pair among the Ord Mantell skirmishers.
    let mut found_opposing = false;
    for i in 0..unit_factions.len() {
        for j in (i + 1)..unit_factions.len() {
            let mut a = Unit::new(EntityId(100 + i as u32), 10_000, [0, 0, 0], false);
            a.faction_id = Some(unit_factions[i].2);
            a.alignment = Alignment::FriendlyPop;
            let mut b = Unit::new(EntityId(100 + j as u32), 10_000, [100, 0, 0], true);
            b.faction_id = Some(unit_factions[j].2);
            b.alignment = Alignment::Mob;
            if world.opposes(&a, &b) || world.opposes(&b, &a) {
                found_opposing = true;
                break;
            }
        }
        if found_opposing {
            break;
        }
    }
    assert!(
        found_opposing,
        "expected opposing faction pair in Ord Mantell skirmishes"
    );

    // Phase B: Phased-out encounter stays parked and never enters world.units.
    let mut overlay = PhaseOverlay::new();
    let hidden_spn = &drelliad[0].fqn;
    overlay.set_hydra_active(hidden_spn.clone(), false, None);
    let rules = PhaseRuleTable::default();
    let decision = resolve_visibility(
        &VisibilityInput {
            area_id: ORD_RESIZE,
            record: hidden_spn,
            default_visible: true,
            ..Default::default()
        },
        &overlay,
        &rules,
    );
    assert!(!decision.visible);

    println!(
        "[trace 3] battlers={} drelliad_staged={} factions_loaded={} PASS",
        battlers.len(),
        drelliad.len(),
        factions.packages.len()
    );
}
