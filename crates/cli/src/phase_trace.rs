//! Live `.tor` archive trace harness (`tor phase-trace`) verifying the five
//! scripted phasing traces from Section 6.2 of
//! `docs/PHASED-NPCS-AND-WORLD-ITEMS-IMPLEMENTATION-PLAN.md` through the
//! compiled `swtor_world`, `swtor_story`, and `swtor_combat_data` pipeline.

use std::collections::BTreeMap;
use std::path::Path;

use fmt_swtor::gom::known::PhaseRecord;
use sim::quests::Log;
use swtor_combat_data::conditions::{
    Fact, PlayerContext, class_record, evaluate_by_id, quest_owners,
};
use swtor_story::phase_access::PhaseAccess;
use swtor_story::phases::{PhaseOverlay, PhaseRuleTable, VisibilityInput, resolve_visibility};
use swtor_story::placeables::{PlaceableMeta, placeable_meta};
use swtor_story::quests::Missions;
use swtor_world::catalog::{InstallSource, PrototypeCatalog, PrototypeSource};
use swtor_world::spawners::{Spawner, SpawnerKind};
use tor_vfs::Install;

/// Runs `--all` or a single numbered trace (`1..=5`).
pub fn run(install: &Install, which: Option<u8>, lang: &str) {
    let catalog = PrototypeCatalog::new(install);
    let rules = PhaseRuleTable::load(Path::new("data/quests/phases.txt"));
    let missions = Missions::load(install, &catalog, lang);

    let targets: Vec<u8> = match which {
        Some(n @ 1..=5) => vec![n],
        Some(other) => {
            eprintln!("unknown trace {other}; expected 1..=5 or --all");
            std::process::exit(2);
        }
        None => vec![1, 2, 3, 4, 5],
    };

    for trace in targets {
        match trace {
            1 => trace_1_world_events(install, &catalog, &rules),
            2 => trace_2_jedi_knight_ship(install, &catalog, &rules),
            3 => trace_3_korriban_tremel(install, &catalog, &rules, &missions),
            4 => trace_4_korriban_warblade(install, &catalog, &rules, &missions),
            5 => trace_5_korriban_shield_door(install, &catalog, &rules, &missions),
            _ => unreachable!(),
        }
    }
    println!("phase-trace: all requested traces passed.");
}

fn dyn_piece_visibility_map(
    meta: &PlaceableMeta,
    dyn_state: Option<&str>,
    record: &str,
    overlay: &PhaseOverlay,
) -> BTreeMap<String, bool> {
    let mut map = BTreeMap::new();
    let active_state = dyn_state.unwrap_or("");
    for (i, piece) in meta.piece_states.iter().enumerate() {
        let piece_key = piece.visual.clone().unwrap_or_else(|| format!("piece_{i}"));
        let mut shown = piece.shows_in_state(active_state);
        if let Some(&ov) = overlay
            .hydra_dyn_piece
            .get(&(record.to_string(), piece_key.clone()))
        {
            shown = ov;
        }
        map.insert(piece_key, shown);
    }
    map
}

fn lookup_spawner_meta(
    install: &Install,
    catalog: &PrototypeCatalog,
    fqn: &str,
) -> swtor_world::catalog::SpawnerVisibilityMeta {
    let spawner = Spawner {
        name: fqn.to_string(),
        path: String::new(),
        fqn: fqn.to_string(),
        kind: SpawnerKind::Creature,
        encounter: None,
        encounter_instance: None,
        position: [0.0; 3],
        rotation: Default::default(),
    };
    catalog
        .spawner_visibility_meta(install, &spawner)
        .unwrap_or_default()
}

fn load_placeable_meta(
    install: &Install,
    catalog: &PrototypeCatalog,
    plc_fqn: &str,
    dyn_fqn: &str,
) -> PlaceableMeta {
    let source = InstallSource { catalog, install };
    let plc_fields = source.fields_by_name(plc_fqn).ok();
    let dyn_fields = source.fields_by_name(dyn_fqn).ok();
    match (plc_fields.as_ref(), dyn_fields.as_ref()) {
        (Some(p), _) => placeable_meta(&source, p),
        (None, Some(d)) => placeable_meta(&source, d),
        (None, None) => PlaceableMeta::default(),
    }
}

fn gateway_eligible_summary(
    install: &Install,
    catalog: &PrototypeCatalog,
    phs_fqn: &str,
    class: &str,
    level: u8,
    log: &Log,
    access: &PhaseAccess,
) -> (bool, String) {
    // The catalog finds no phase by its name alone. The game reads them by
    // the start of the name too.
    let found = catalog.records_starting_with(install, phs_fqn);
    let Some((_, _, fields)) = found.into_iter().find(|(_, name, _)| name == phs_fqn) else {
        return (false, format!("no record {phs_fqn}"));
    };
    let phs = PhaseRecord::from_fields(&fields);
    let class_id = catalog.id_by_name(install, &class_record(class));
    if !phs.required_classes.is_empty()
        && class_id.is_none_or(|id| !phs.required_classes.contains(&id))
    {
        return (false, format!("closed to {class}"));
    }
    if let Some(req_lvl) = phs.required_level
        && i64::from(level) < req_lvl
    {
        return (false, format!("requires level {req_lvl}"));
    }
    let listed = phs.name_id.filter(|phase| access.lists(*phase));
    let mut missions = phs
        .access_quests
        .iter()
        .chain(&phs.normal_mode_access_quests)
        .chain(&phs.solo_mode_access_quests)
        .chain(&phs.only_solo_mode_access_quests)
        .peekable();
    if !phs.always_enter
        && (listed.is_some() || missions.peek().is_some())
        && !listed.is_some_and(|phase| access.granted(phase, log))
        && !missions.any(|&q| log.progress(q).is_some() || log.has_finished(q))
    {
        return (false, "requires a mission that leads there".to_string());
    }
    (true, "eligible".to_string())
}

fn trace_1_world_events(install: &Install, catalog: &PrototypeCatalog, rules: &PhaseRuleTable) {
    println!("=== Trace 1: World-event NPC and placeable (Hutta / Rakghoul) ===");
    let droid = "spn.dynamic_events.hutta.jiguuna_cleanup.droid_console";
    let shady = "enc.event.bounty_hunting.investigation.hutta.enc_hutta_shady_characters";
    let holo = "plc.event.rakghoul.tunnels.imperial.holoterminal";

    let droid_meta = lookup_spawner_meta(install, catalog, droid);
    let mut overlay = PhaseOverlay::new();

    // Phase A: OPENHERO_EVENTS unset.
    let d_droid_a = resolve_visibility(
        &VisibilityInput {
            area_id: "hutta",
            record: droid,
            is_event_content: true,
            event_tags: &["bounty_hunting"],
            default_visible: droid_meta.auto_start,
            ..Default::default()
        },
        &overlay,
        rules,
    );
    let d_shady_a = resolve_visibility(
        &VisibilityInput {
            area_id: "hutta",
            record: shady,
            is_event_content: true,
            event_tags: &["bounty_hunting"],
            default_visible: true,
            ..Default::default()
        },
        &overlay,
        rules,
    );
    let d_holo_a = resolve_visibility(
        &VisibilityInput {
            area_id: "corellia_rakghoul",
            record: holo,
            is_event_content: true,
            event_tags: &["Rakghoul_Alderaan"],
            default_visible: true,
            blocks_collision: true,
            ..Default::default()
        },
        &overlay,
        rules,
    );
    println!("  Phase A (events off): droid={d_droid_a:?} shady={d_shady_a:?} holo={d_holo_a:?}");
    assert!(!d_droid_a.visible && !d_shady_a.visible && !d_holo_a.visible);

    // Phase B: bounty_hunting + Rakghoul_Alderaan active.
    overlay.start_world_event("bounty_hunting");
    overlay.start_world_event("Rakghoul_Alderaan");
    let d_shady_b = resolve_visibility(
        &VisibilityInput {
            area_id: "hutta",
            record: shady,
            is_event_content: true,
            event_tags: &["bounty_hunting"],
            default_visible: true,
            ..Default::default()
        },
        &overlay,
        rules,
    );
    let d_droid_b = resolve_visibility(
        &VisibilityInput {
            area_id: "hutta",
            record: droid,
            is_event_content: true,
            event_tags: &["bounty_hunting"],
            default_visible: droid_meta.auto_start,
            ..Default::default()
        },
        &overlay,
        rules,
    );
    println!("  Phase B (events on):  droid={d_droid_b:?} shady={d_shady_b:?}");
    assert!(d_shady_b.visible);
    assert!(!d_droid_b.visible);

    overlay.set_hydra_active(droid, true, None);
    let d_droid_c = resolve_visibility(
        &VisibilityInput {
            area_id: "hutta",
            record: droid,
            is_event_content: true,
            event_tags: &["bounty_hunting"],
            default_visible: droid_meta.auto_start,
            ..Default::default()
        },
        &overlay,
        rules,
    );
    println!("  Phase B + Hydra Set Active(true): droid={d_droid_c:?}");
    assert!(d_droid_c.visible);
}

fn trace_2_jedi_knight_ship(install: &Install, catalog: &PrototypeCatalog, rules: &PhaseRuleTable) {
    println!("=== Trace 2: Unlocked vs locked companion (spc_ps_jedi_knight) ===");
    let alliance_kira = "spn.companion.alliance.kira_carsen_ship";
    let story_kira = "spn.location.ship.jedi_knight.kira_carsen";

    let alliance_meta = lookup_spawner_meta(install, catalog, alliance_kira);
    let story_meta = lookup_spawner_meta(install, catalog, story_kira);
    let overlay = PhaseOverlay::new();
    let pctx = PlayerContext {
        level: 1,
        filled: vec![Fact::Missions],
        ..Default::default()
    };
    let cond_result = alliance_meta
        .client_visibility_conditional_id
        .and_then(|cid| evaluate_by_id(install, catalog, cid, &pctx));

    let d_alliance_a = resolve_visibility(
        &VisibilityInput {
            area_id: "spc_ps_jedi_knight",
            record: alliance_kira,
            is_companion_spawner: true,
            client_condition_result: cond_result,
            player_class: Some("jedi_knight"),
            default_visible: alliance_meta.auto_start,
            ..Default::default()
        },
        &overlay,
        rules,
    );
    let d_story_a = resolve_visibility(
        &VisibilityInput {
            area_id: "spc_ps_jedi_knight",
            record: story_kira,
            is_companion_spawner: true,
            player_class: Some("jedi_knight"),
            default_visible: story_meta.auto_start,
            ..Default::default()
        },
        &overlay,
        rules,
    );
    println!("  Phase A (locked): alliance_kira={d_alliance_a:?} story_kira={d_story_a:?}");
    assert!(!d_story_a.visible);
    assert!(!d_alliance_a.visible);

    let unlocked = vec!["kira_carsen".to_string()];
    let d_story_b = resolve_visibility(
        &VisibilityInput {
            area_id: "spc_ps_jedi_knight",
            record: story_kira,
            is_companion_spawner: true,
            player_class: Some("jedi_knight"),
            unlocked_contacts: &unlocked,
            default_visible: story_meta.auto_start,
            ..Default::default()
        },
        &overlay,
        rules,
    );

    let mut pctx_kotfe = pctx;
    // The condition names the first KOTFE chapter by the id of its texts.
    let chapter = quest_owners(install, catalog).get(&0x000c_9bfe_0000_0000);
    pctx_kotfe.completed_quests.extend(chapter);
    let cond_result_b = alliance_meta
        .client_visibility_conditional_id
        .and_then(|cid| evaluate_by_id(install, catalog, cid, &pctx_kotfe));
    let d_alliance_b = resolve_visibility(
        &VisibilityInput {
            area_id: "spc_ps_jedi_knight",
            record: alliance_kira,
            is_companion_spawner: true,
            client_condition_result: cond_result_b,
            player_class: Some("jedi_knight"),
            default_visible: alliance_meta.auto_start,
            ..Default::default()
        },
        &overlay,
        rules,
    );
    println!(
        "  Phase B (Kira unlocked): story_kira={d_story_b:?} alliance_kira(KOTFE ch1)={d_alliance_b:?}"
    );
    assert!(d_story_b.visible);
    assert!(d_alliance_b.visible);
}

fn trace_3_korriban_tremel(
    install: &Install,
    catalog: &PrototypeCatalog,
    rules: &PhaseRuleTable,
    missions: &Missions,
) {
    println!("=== Trace 3: Quest-phased NPC (Korriban overseer_tremel_intro) ===");
    let qst_fqn = "qst.location.korriban.class.sith_warrior.arm_yourself";
    let spn_fqn = "spn.location.korriban.class.sith_warrior.multi.overseer_tremel_intro";
    let spn_meta = lookup_spawner_meta(install, catalog, spn_fqn);
    let overlay = PhaseOverlay::new();

    let mut log = Log::default();
    if let Some(m) = missions.find(qst_fqn) {
        log.take(m.id);
        log.set_step(m.id, 1);
    }
    let phase_a = missions.phase(spn_fqn, &log);
    let d_a = resolve_visibility(
        &VisibilityInput {
            area_id: "korriban",
            record: spn_fqn,
            missions_phase: phase_a,
            default_visible: spn_meta.auto_start,
            ..Default::default()
        },
        &overlay,
        rules,
    );
    println!("  Phase A (step 1): missions_phase={phase_a:?} decision={d_a:?}");

    if let Some(m) = missions.find(qst_fqn) {
        log.set_step(m.id, 10);
    }
    let phase_b = missions.phase(spn_fqn, &log);
    let d_b = resolve_visibility(
        &VisibilityInput {
            area_id: "korriban",
            record: spn_fqn,
            missions_phase: phase_b,
            default_visible: spn_meta.auto_start,
            ..Default::default()
        },
        &overlay,
        rules,
    );
    println!("  Phase B (step 10): missions_phase={phase_b:?} decision={d_b:?}");
    // Arm Yourself lists Tremel's chamber on its steps 6, 7 and 8.
    let access = PhaseAccess::load(install, catalog);
    let arm_yourself = missions
        .find("qst.location.korriban.class.sith_warrior.arm_yourself")
        .expect("Arm Yourself is in the install");
    for (class, step, enters) in [
        ("sith_warrior", 5, false),
        ("sith_warrior", 6, true),
        ("jedi_knight", 6, false),
    ] {
        let mut log = Log::default();
        log.take(arm_yourself.id);
        log.set_step(arm_yourself.id, step);
        let (open, why) = gateway_eligible_summary(
            install,
            catalog,
            "phs.kor_academy_tremel_chamber",
            class,
            1,
            &log,
            &access,
        );
        println!("  Phase wall for {class} on step {step}: open={open} ({why})");
        assert_eq!(
            open, enters,
            "Tremel's chamber for {class} on step {step}: {why}"
        );
    }
}

fn trace_4_korriban_warblade(
    install: &Install,
    catalog: &PrototypeCatalog,
    rules: &PhaseRuleTable,
    missions: &Missions,
) {
    println!("=== Trace 4: Phased & state-toggled world item (Korriban ancient_warblade) ===");
    let plc_fqn = "plc.location.korriban.class.sith_warrior.arm_yourself.ancient_warblade";
    let dyn_fqn = "dyn.location.korriban.class.sith_warrior.arm_yourself.warblade";
    let meta = load_placeable_meta(install, catalog, plc_fqn, dyn_fqn);
    let mut overlay = PhaseOverlay::new();

    let mut log = Log::default();
    if let Some(m) = missions.find("qst.location.korriban.class.sith_warrior.arm_yourself") {
        log.take(m.id);
        log.set_step(m.id, 1);
    }
    let d_a = resolve_visibility(
        &VisibilityInput {
            area_id: "korriban",
            record: plc_fqn,
            missions_phase: missions.phase(plc_fqn, &log).or(Some(false)),
            default_visible: true,
            default_dyn_state: meta.start_state.as_deref(),
            ..Default::default()
        },
        &overlay,
        rules,
    );
    println!("  Phase A (step 1): decision={d_a:?}");
    assert!(!d_a.visible && !d_a.usable && !d_a.blocks_collision);

    let usable_on = meta.usable_states.get("On").copied().unwrap_or(true);
    let d_b = resolve_visibility(
        &VisibilityInput {
            area_id: "korriban",
            record: plc_fqn,
            missions_phase: Some(true),
            default_visible: true,
            default_dyn_state: Some("On"),
            dyn_usable: Some(usable_on),
            ..Default::default()
        },
        &overlay,
        rules,
    );
    let pieces_b = dyn_piece_visibility_map(&meta, d_b.dyn_state.as_deref(), plc_fqn, &overlay);
    println!("  Phase B (On): decision={d_b:?} pieces={pieces_b:?}");
    assert!(d_b.visible && d_b.usable);

    overlay.set_placeable_state(plc_fqn, "Off");
    let usable_off = meta.usable_states.get("Off").copied().unwrap_or(false);
    let d_c = resolve_visibility(
        &VisibilityInput {
            area_id: "korriban",
            record: plc_fqn,
            missions_phase: Some(true),
            default_visible: true,
            default_dyn_state: Some("On"),
            dyn_usable: Some(usable_off),
            ..Default::default()
        },
        &overlay,
        rules,
    );
    let pieces_c = dyn_piece_visibility_map(&meta, d_c.dyn_state.as_deref(), plc_fqn, &overlay);
    println!("  Phase C (Off): decision={d_c:?} pieces={pieces_c:?}");
    assert!(d_c.visible && !d_c.usable && d_c.dyn_state.as_deref() == Some("Off"));
}

fn trace_5_korriban_shield_door(
    install: &Install,
    catalog: &PrototypeCatalog,
    rules: &PhaseRuleTable,
    missions: &Missions,
) {
    println!("=== Trace 5: Hydra-toggled shield door (arrival_port_shield_door) ===");
    let dyn_fqn = "dyn.location.korriban.class.sith_warrior.arm_yourself.arrival_port_shield_door";
    let meta = load_placeable_meta(install, catalog, dyn_fqn, dyn_fqn);
    let mut overlay = PhaseOverlay::new();

    let d_a = resolve_visibility(
        &VisibilityInput {
            area_id: "korriban",
            record: dyn_fqn,
            default_visible: true,
            default_dyn_state: Some("On"),
            blocks_collision: true,
            ..Default::default()
        },
        &overlay,
        rules,
    );
    let pieces_a = dyn_piece_visibility_map(&meta, d_a.dyn_state.as_deref(), dyn_fqn, &overlay);
    println!("  Phase A (On): decision={d_a:?} pieces={pieces_a:?}");
    assert!(d_a.visible && d_a.blocks_collision);

    overlay.set_placeable_state(dyn_fqn, "Off");
    overlay.set_hydra_active(dyn_fqn, false, None);
    let d_b = resolve_visibility(
        &VisibilityInput {
            area_id: "korriban",
            record: dyn_fqn,
            default_visible: true,
            default_dyn_state: Some("On"),
            blocks_collision: true,
            ..Default::default()
        },
        &overlay,
        rules,
    );
    let pieces_b = dyn_piece_visibility_map(&meta, d_b.dyn_state.as_deref(), dyn_fqn, &overlay);
    println!("  Phase B (Off): decision={d_b:?} pieces={pieces_b:?}");
    assert!(!d_b.visible && !d_b.blocks_collision);

    // Unrelated quest tick: targeted invalidation must preserve the shield override.
    let named = missions.records_named_on_step(0, 1);
    overlay.clear_hydra_for_records(named);
    let d_c = resolve_visibility(
        &VisibilityInput {
            area_id: "korriban",
            record: dyn_fqn,
            default_visible: true,
            default_dyn_state: Some("On"),
            blocks_collision: true,
            ..Default::default()
        },
        &overlay,
        rules,
    );
    println!("  Phase C (after unrelated quest tick): decision={d_c:?}");
    assert!(!d_c.visible && !d_c.blocks_collision && d_c.dyn_state.as_deref() == Some("Off"));
}
