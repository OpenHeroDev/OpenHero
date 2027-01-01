//! Carries out what mission scripts ask of the running game.
//!
//! The script runner in `viewer_area` queues requests, such as effects, sounds
//! and world commands. This module drains those queues every frame and applies
//! them to the game.

use std::sync::atomic::{AtomicBool, Ordering};

use viewer_area::hydra_runner::{
    actors::{record_of, target_matches},
    owners, script_items, travel_requests,
};

use super::*;
use crate::loot_tables::{Foe, FoeKind, LootConfig, LootTables, PlayerGear, Rng};
use crate::spawn_ledger::SpawnLedger;

/// Something asked for the defeated player to return to the medical center.
static RETURN: AtomicBool = AtomicBool::new(false);

/// Asks for the defeated player to return to the medical center without
/// choosing it in the revive window.
pub fn ask_return() {
    RETURN.store(true, Ordering::Relaxed);
}

/// Takes the request [`ask_return`] left.
pub fn take_return() -> bool {
    RETURN.swap(false, Ordering::Relaxed)
}

/// The character without a unit that a script means by `target`.
fn npc_named<'a>(g: &'a Game, target: &str) -> Option<&'a viewer::Npc> {
    let (record, place) = owners::record_and_place(target);
    g.npcs.iter().find(|n| match place {
        Some(place) => n.position == place && n.record.eq_ignore_ascii_case(record),
        None => target_matches(&n.record, target) || target_matches(&n.name, target),
    })
}

/// The unit of the one placed character that `target` names. `None` when
/// `target` names no single character, and `Some(None)` when that one has no
/// unit.
pub(crate) fn unit_of_one(target: &str) -> Option<Option<EntityId>> {
    viewer_area::hydra_runner::actors::is_one_character(target)
        .then(|| owners::owner(target).and_then(|owner| owner.unit))
}

/// The living enemies a script means by `target`: a spawner, an encounter or
/// an NPC record.
fn enemies_named(g: &Game, target: &str) -> Vec<EntityId> {
    if let Some(one) = unit_of_one(target) {
        return one
            .filter(|id| g.world.unit(*id).is_some_and(|u| u.alive()))
            .into_iter()
            .collect();
    }
    g.world
        .units
        .iter()
        .filter(|u| u.id != PLAYER && u.alive())
        .filter(|u| {
            let post = g.foe_spawners.get(&u.id);
            [
                post.map(|(spawner, _)| spawner.as_str()),
                post.and_then(|(_, encounter)| encounter.as_deref()),
                g.foe_records.get(&u.id).map(String::as_str),
            ]
            .into_iter()
            .flatten()
            .any(|name| target_matches(name, target))
        })
        .map(|u| u.id)
        .collect()
}

/// Rolls the item a script's loot package gives the player.
///
/// The game files name the packages by number and do not hold what is in
/// them. The item comes from the same estimated tables as a chest's
/// (`loot_tables`), at the player's level and for their class.
fn roll_package(tables: &LootTables, player: &PlayerGear, level: u32, seed: u64) -> Option<String> {
    let chest = Foe {
        level,
        toughness: 5,
        kind: FoeKind::Humanoid,
        junk: "npchumanoid",
    };
    let rolled = tables.roll(&chest, player, 0.0, true, &mut Rng::new(seed));
    rolled.items.into_iter().next()
}

/// The estimated loot tables, read when a script first rolls a package.
fn package_tables(catalog: &swtor_world::catalog::PrototypeCatalog) -> &'static LootTables {
    static TABLES: std::sync::OnceLock<LootTables> = std::sync::OnceLock::new();
    TABLES.get_or_init(|| {
        let names: Vec<String> = ["itm.eq.random.", crate::loot::JUNK_PREFIX]
            .iter()
            .flat_map(|prefix| catalog.names_starting_with(prefix))
            .collect();
        let mut tables = LootTables::from_names(names.iter().map(String::as_str));
        tables.config = LootConfig::load();
        tables
    })
}

/// Carries out `Roll Loot Package`: the item goes in the player's bag.
fn give_package(game: &Game, catalog: &swtor_world::catalog::PrototypeCatalog, package: &str) {
    let class = viewer::run_env::var("OPENHERO_CLASS").unwrap_or_else(|_| "jedi_knight".into());
    let discipline = viewer::run_env::var("OPENHERO_DISCIPLINE").ok();
    let smart = viewer::run_env::var("OPENHERO_SMART_LOOT").as_deref() != Ok("0");
    let player = PlayerGear::of_class_and_discipline(&class, discipline.as_deref(), smart);
    let seed = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(1, |d| d.as_nanos() as u64);
    let level = u32::from(game.player_level.max(1));
    match roll_package(package_tables(catalog), &player, level, seed) {
        Some(item) => {
            info!("hydra_world: loot package {package} gives {item}");
            script_items::queue_bag_change(true, item, 1);
        }
        None => warn!("hydra_world: loot package {package}: the tables hold no item"),
    }
}

/// Opens or closes the medical centers that `spawner` places. Returns how
/// many there are.
fn switch_medical_centers(
    centers: &mut Vec<[i32; 3]>,
    placed: &[swtor_story::cutscene::PlacedStage],
    spawner: &str,
    enabled: bool,
) -> usize {
    let found: Vec<[f32; 3]> = placed
        .iter()
        .filter(|s| target_matches(&s.fqn, spawner))
        .map(|s| s.position)
        .collect();
    for at in &found {
        let sim_at = viewer::from_bevy(Vec3::from(*at)).map(|x| x.round() as i32);
        sim::defeat::switch_medical_center(centers, sim_at, enabled);
        travel_requests::set_center_closed(*at, !enabled);
    }
    found.len()
}

/// Puts the player at the nearest open medical center, or at the area's way
/// in when it has none. A defeated player comes back to life there.
fn jump_to_medical_center(g: &mut Game, walk: Option<&mut Walk>) {
    if g.defeat.is_some() {
        ask_return();
        return;
    }
    let (Some(walk), Some(at)) = (walk, g.world.unit(PLAYER).map(|u| u.position)) else {
        return;
    };
    let center = sim::defeat::nearest_medical_center(&g.med_centers, at).unwrap_or(g.return_to);
    let feet = walk
        .collision
        .spawn_feet(&walk.body, bevy_to_area(to_bevy(center)));
    walk.motion = viewer::collision::Motion {
        feet,
        ..Default::default()
    };
    let sim_at = viewer::from_bevy(area_to_bevy(feet)).map(|x| x.round() as i32);
    if let Some(me) = g.world.units.iter_mut().find(|u| u.id == PLAYER) {
        me.position = sim_at;
    }
}

/// Puts every unit of `encounter` back at its post at full health, also those
/// kept out of the world, and starts their spawners' counts over. Their bodies
/// go with them. Returns how many units there are.
///
/// Those kept out of the world stay out until phasing has looked at them
/// again, which this asks for. A mission may still hide them, and a unit that
/// came back alone would fight without a visible body. Without `phases` nothing
/// would look, so they come back at once.
fn reset_encounter(
    g: &mut Game,
    ledger: Option<&mut SpawnLedger>,
    walk: Option<&mut Walk>,
    phases: Option<&mut openhero_state::phases::PhaseState>,
    encounter: &str,
) -> usize {
    let members: Vec<EntityId> = g
        .foe_spawners
        .iter()
        .filter(|(_, (_, e))| e.as_deref().is_some_and(|e| target_matches(e, encounter)))
        .map(|(id, _)| *id)
        .collect();
    let (back, out): (Vec<sim::Unit>, Vec<sim::Unit>) = std::mem::take(&mut g.phased_units)
        .into_iter()
        .partition(|u| members.contains(&u.id));
    g.phased_units = out;
    let parked: Vec<EntityId> = back.iter().map(|u| u.id).collect();
    for mut u in back {
        let id = u.id;
        u.hp = u.max_hp;
        u.in_combat = false;
        u.target = None;
        g.world.units.push(u);
        g.world.settle(id);
    }
    let mut reset = 0usize;
    for id in &members {
        if g.world.unit(*id).is_none() {
            continue;
        }
        g.world.reset_unit_for_respawn(*id);
        g.respawn.retain(|(who, _)| who != id);
        g.foe_died_at.remove(id);
        reset += 1;
    }
    if let Some(ledger) = ledger {
        ledger.reset(&members);
    }
    if let Some(phases) = phases.filter(|_| !parked.is_empty()) {
        let (again, units): (Vec<sim::Unit>, Vec<sim::Unit>) = std::mem::take(&mut g.world.units)
            .into_iter()
            .partition(|u| parked.contains(&u.id));
        g.world.units = units;
        g.phased_units.extend(again);
        phases.0.dirty_epoch = phases.0.dirty_epoch.saturating_add(1);
    }
    if let Some(walk) = walk {
        for (units, active) in [(&g.world.units, true), (&g.phased_units, false)] {
            for u in units.iter().filter(|u| members.contains(&u.id)) {
                if let Some(fw) = walk.foes.get_mut(&u.id) {
                    place_foe_body(fw, u);
                    fw.active = active;
                }
            }
        }
    }
    reset
}

/// Takes the living and the dead of `encounter` out of the fight, with their
/// bodies' walking.
fn park_encounter(g: &mut Game, walk: Option<&mut Walk>, encounter: &str) {
    let (park, keep): (Vec<sim::Unit>, Vec<sim::Unit>) = std::mem::take(&mut g.world.units)
        .into_iter()
        .partition(|u| {
            u.id != PLAYER
                && g.foe_spawners
                    .get(&u.id)
                    .and_then(|(_, e)| e.as_deref())
                    .is_some_and(|e| target_matches(e, encounter))
        });
    g.world.units = keep;
    if let Some(walk) = walk {
        for u in &park {
            if let Some(fw) = walk.foes.get_mut(&u.id) {
                fw.active = false;
                fw.moving = false;
                fw.walking = false;
            }
        }
    }
    g.phased_units.extend(park);
}

/// Puts an NPC who has a unit on another side. Returns false if there is no
/// such unit.
pub(crate) fn change_side(g: &mut Game, id: EntityId, hostile: bool, faction: Option<i64>) -> bool {
    let Some(u) = g
        .world
        .units
        .iter_mut()
        .chain(&mut g.phased_units)
        .find(|u| u.id == id)
    else {
        return false;
    };
    u.hostile = hostile;
    u.alignment = if hostile {
        sim::Alignment::Mob
    } else {
        sim::Alignment::FriendlyPop
    };
    if faction.is_some() {
        u.faction_id = faction;
    }
    if let Some((spawner, _)) = g.foe_spawners.get(&id) {
        g.npc_attitudes.insert(spawner.clone(), (hostile, hostile));
    }
    true
}

/// Whether `entity` is a body in the cast of the conversation that plays.
fn is_scene_body(scene: &viewer::state::CutsceneState, entity: Entity) -> bool {
    scene.spawned_cast.iter().any(|(_, body)| *body == entity)
}

/// Has `entity` armed as a fighter on its new side. One that waits for that
/// already keeps its place: a second turn would give it a second unit, and the
/// first would fight on without a body.
fn queue_to_arm(
    pending: &mut PendingAreaEnemies,
    entity: Entity,
    spawner: viewer::model::Spawner,
    hostile: bool,
    faction: Option<i64>,
) {
    if hostile {
        pending.forced.insert(entity);
    }
    if let Some(faction) = faction {
        pending.faction_overrides.insert(entity, faction);
    }
    pending.dormant.retain(|(e, ..)| *e != entity);
    if !pending.queue.iter().any(|(e, _)| *e == entity) {
        pending.queue.push((entity, spawner));
    }
}

pub(crate) fn resolve_hydra_actor_entity(
    g: &Game,
    target: Option<&str>,
) -> (Option<EntityId>, Option<Vec3>) {
    let Some(t) = target.map(str::trim).filter(|s| !s.is_empty()) else {
        return (
            Some(PLAYER),
            g.world.unit(PLAYER).map(|u| to_bevy(u.position)),
        );
    };
    if t.eq_ignore_ascii_case("player")
        || t.eq_ignore_ascii_case("instigator")
        || t.eq_ignore_ascii_case("phase owner")
    {
        return (
            Some(PLAYER),
            g.world.unit(PLAYER).map(|u| to_bevy(u.position)),
        );
    }
    if let Some(one) = unit_of_one(t) {
        // One who cannot fight has a place and no unit.
        let at = match one {
            Some(id) => g.world.unit(id).map(|u| u.position),
            None => npc_named(g, t).map(|npc| npc.stands_at()),
        };
        return (one, at.map(to_bevy));
    }
    for (&id, (spn, enc)) in &g.foe_spawners {
        let rec = g.foe_records.get(&id).map(String::as_str).unwrap_or("");
        if viewer_area::hydra_runner::actors::target_matches(spn, t)
            || viewer_area::hydra_runner::actors::target_matches(rec, t)
            || enc
                .as_deref()
                .is_some_and(|e| viewer_area::hydra_runner::actors::target_matches(e, t))
        {
            return (Some(id), g.world.unit(id).map(|u| to_bevy(u.position)));
        }
    }
    if let Some(npc) = npc_named(g, t) {
        return (None, Some(to_bevy(npc.stands_at())));
    }
    if let Some(item) = g.interactables.iter().find(|i| {
        viewer_area::hydra_runner::actors::target_matches(&i.record, t)
            || viewer_area::hydra_runner::actors::target_matches(&i.name, t)
    }) {
        return (None, Some(Vec3::from(item.position)));
    }
    (None, None)
}

/// Drains Hydra presentation and world command queues (`VfxCommand`,
/// `AudioCommand`, `AnimCommand`, `CameraShakeCommand`, `FadeState` overlay,
/// `WorldCommand`, and `SpaceCommand`) into the real viewer subsystems.
#[allow(clippy::too_many_arguments)]
pub fn consume_hydra_commands(
    mut commands: Commands,
    mut game: ResMut<Game>,
    mut fx_sounds: ResMut<viewer_bodies::fx::FxSoundQueue>,
    mut fx_stops: ResMut<viewer_bodies::fx::FxStops>,
    mut camera_shake: ResMut<viewer_bodies::fx::FxCameraShake>,
    mut asks: ResMut<driven::Asks>,
    mut music: Option<ResMut<viewer_music::MusicPlayer>>,
    shared_install: Option<Res<viewer::SharedInstall>>,
    shared_catalog: Option<Res<viewer::SharedCatalog>>,
    (area_play, parsed_area, placed, mut walk, mut ledger, mut phase_state): (
        Option<Res<AreaPlay>>,
        Option<Res<openhero_state::ParsedAreaCache>>,
        Option<Res<viewer::AreaPropSpawners>>,
        Option<ResMut<Walk>>,
        Option<ResMut<SpawnLedger>>,
        Option<ResMut<openhero_state::phases::PhaseState>>,
    ),
    armory: Option<Res<crate::armory::Armory>>,
    mut pending_enemies: Option<ResMut<PendingAreaEnemies>>,
    (area_npcs, owners, cutscene): (
        Query<(Entity, &Transform, &Visibility), With<viewer_bodies::AreaNpc>>,
        Query<(
            Option<&viewer_bodies::NpcSpawner>,
            Option<&viewer_bodies::Body>,
        )>,
        Option<Res<viewer::state::CutsceneState>>,
    ),
    mut active_vfx: Local<std::collections::HashMap<(String, String), Vec<Entity>>>,
    mut active_overlay: Local<Option<String>>,
    mut shake_seed: Local<u32>,
) {
    use viewer_area::hydra_runner::{
        AnimCommand, AudioCommand, SpaceCommand, VfxCommand, WorldCommand,
    };

    let area_id = area_play.as_deref().map_or("", |a| a.id.as_str());
    if let (Some(parsed), Some(install), Some(catalog)) = (
        parsed_area.as_deref(),
        shared_install.as_deref(),
        shared_catalog.as_deref(),
    ) {
        crate::exhaustion::load(&install.0, &catalog.0, &parsed.0);
    }

    // 1. VFX commands (`Play VFX`, `Play Targeted VFX`, `Stop Character VFX`).
    for cmd in viewer_area::hydra_runner::take_vfx_commands() {
        match cmd {
            VfxCommand::PlayVfx { vfx, target, pos } => {
                let (ent_id, resolved_pos) = resolve_hydra_actor_entity(&game, target.as_deref());
                let world_pos = pos.map(Vec3::from).or(resolved_pos);
                let mut spawned_entity = None;
                if let Some(install) = shared_install.as_deref()
                    && let Some(resolved) = swtor_combat_data::fx::resolve(&install.0, &vfx, false)
                {
                    let e = match (ent_id, world_pos) {
                        (Some(id), _) => {
                            viewer_bodies::fx::spawn_actor_fx(&mut commands, resolved, id)
                        }
                        (None, Some(at)) => {
                            viewer_bodies::fx::spawn_world_fx(&mut commands, resolved, at)
                        }
                        (None, None) => {
                            let at = game
                                .world
                                .unit(PLAYER)
                                .map(|u| to_bevy(u.position))
                                .unwrap_or(Vec3::ZERO);
                            viewer_bodies::fx::spawn_world_fx(&mut commands, resolved, at)
                        }
                    };
                    spawned_entity = Some(e);
                }
                if let Some(e) = spawned_entity {
                    let key = (
                        target
                            .unwrap_or_else(|| "player".into())
                            .to_ascii_lowercase(),
                        vfx.to_ascii_lowercase(),
                    );
                    active_vfx.entry(key).or_default().push(e);
                } else {
                    info!("hydra_vfx: Play VFX '{vfx}' on {target:?} (unresolved spec)");
                }
            }
            VfxCommand::PlayTargetedVfx {
                vfx,
                source,
                target,
            } => {
                let (ent_id, resolved_pos) =
                    resolve_hydra_actor_entity(&game, target.as_deref().or(source.as_deref()));
                if let Some(install) = shared_install.as_deref()
                    && let Some(resolved) = swtor_combat_data::fx::resolve(&install.0, &vfx, true)
                {
                    let e = match (ent_id, resolved_pos) {
                        (Some(id), _) => {
                            viewer_bodies::fx::spawn_actor_fx(&mut commands, resolved, id)
                        }
                        (None, Some(at)) => {
                            viewer_bodies::fx::spawn_world_fx(&mut commands, resolved, at)
                        }
                        (None, None) => {
                            let at = game
                                .world
                                .unit(PLAYER)
                                .map(|u| to_bevy(u.position))
                                .unwrap_or(Vec3::ZERO);
                            viewer_bodies::fx::spawn_world_fx(&mut commands, resolved, at)
                        }
                    };
                    let key = (
                        target
                            .or(source)
                            .unwrap_or_else(|| "player".into())
                            .to_ascii_lowercase(),
                        vfx.to_ascii_lowercase(),
                    );
                    active_vfx.entry(key).or_default().push(e);
                } else {
                    info!("hydra_vfx: Play Targeted VFX '{vfx}' {source:?} -> {target:?}");
                }
            }
            VfxCommand::StopCharacterVfx { vfx, target } => {
                let actor_key = target.as_deref().unwrap_or("player").to_ascii_lowercase();
                let stop_all = vfx.trim().is_empty() || vfx.trim().eq_ignore_ascii_case("all");
                let vfx_key = vfx.to_ascii_lowercase();
                active_vfx.retain(|(a, name), entities| {
                    let matches = *a == actor_key && (stop_all || *name == vfx_key);
                    if matches {
                        for &e in entities.iter() {
                            viewer_bodies::fx::stop_world_fx(&mut commands, e);
                        }
                        false
                    } else {
                        true
                    }
                });
                if stop_all
                    && let (Some(ent_id), _) = resolve_hydra_actor_entity(&game, target.as_deref())
                {
                    fx_stops.0.push((ent_id, None));
                }
            }
        }
    }

    // 2. Audio commands (looping Wwise start/stop, music, barks, ambient).
    let is_actor_phased_or_hidden =
        |game: &Game, target: Option<&str>, ent_id: Option<EntityId>| -> bool {
            if let Some(id) = ent_id
                && game.phased_units.iter().any(|u| u.id == id)
            {
                return true;
            }
            let Some(t) = target.map(str::trim).filter(|s| !s.is_empty()) else {
                return false;
            };
            if game.interactables.iter().any(|i| {
                i.phased_out
                    && (viewer_area::hydra_runner::actors::target_matches(&i.record, t)
                        || viewer_area::hydra_runner::actors::target_matches(&i.name, t))
            }) {
                return true;
            }
            if let Some(npc) = npc_named(game, t) {
                if npc.phased_out {
                    return true;
                }
                let npc_pos = to_bevy(npc.stands_at());
                if area_npcs
                    .iter()
                    .filter(|(_, tr, _)| tr.translation.distance_squared(npc_pos) <= 1.0)
                    .any(|(_, _, vis)| *vis == Visibility::Hidden)
                {
                    return true;
                }
            }
            false
        };
    for cmd in viewer_area::hydra_runner::take_audio_commands() {
        match cmd {
            AudioCommand::StartLoopingSound { event, target, pos } => {
                let (ent_id, resolved_pos) = resolve_hydra_actor_entity(&game, target.as_deref());
                if is_actor_phased_or_hidden(&game, target.as_deref(), ent_id) {
                    fx_sounds
                        .0
                        .push(viewer_bodies::fx::AttenuatedSoundEvent::stop_only_for(
                            event, 0.25, ent_id,
                        ));
                    continue;
                }
                let world_pos = pos.map(Vec3::from).or(resolved_pos);
                fx_sounds.0.push(viewer_bodies::fx::AttenuatedSoundEvent {
                    start_event: event,
                    stop_event: String::new(),
                    gain: 1.0,
                    fade_in: 0.1,
                    fade_out: 0.2,
                    is_3d: world_pos.is_some(),
                    world_pos,
                    source_entity: ent_id,
                    min_distance: 8.0,
                    max_distance: 45.0,
                    cutoff_distance: 55.0,
                    volume_outside_cones: 1.0,
                    delay: 0.0,
                    always_play: true,
                    owner: None,
                });
            }
            AudioCommand::StopLoopingSound { event, target } => {
                let (ent_id, _) = resolve_hydra_actor_entity(&game, target.as_deref());
                fx_sounds
                    .0
                    .push(viewer_bodies::fx::AttenuatedSoundEvent::stop_only_for(
                        event, 0.25, ent_id,
                    ));
            }
            AudioCommand::PlayMusic { track } => {
                if let Some(m) = music.as_deref_mut()
                    && !track.trim().is_empty()
                {
                    m.pending_cue = Some(track);
                }
            }
            AudioCommand::PlayBark { bark, speaker } => {
                let (ent_id, world_pos) = resolve_hydra_actor_entity(&game, speaker.as_deref());
                if is_actor_phased_or_hidden(&game, speaker.as_deref(), ent_id) {
                    continue;
                }
                fx_sounds.0.push(viewer_bodies::fx::AttenuatedSoundEvent {
                    start_event: bark,
                    stop_event: String::new(),
                    gain: 1.0,
                    fade_in: 0.0,
                    fade_out: 0.1,
                    is_3d: world_pos.is_some(),
                    world_pos,
                    source_entity: ent_id,
                    min_distance: 6.0,
                    max_distance: 35.0,
                    cutoff_distance: 45.0,
                    volume_outside_cones: 1.0,
                    delay: 0.0,
                    always_play: true,
                    owner: None,
                });
            }
            AudioCommand::PlayTransmission { line, speaker } => {
                let Some((conversation, tag)) = viewer_talk::background::ambient_line(&line) else {
                    continue;
                };
                let (unit, _) = resolve_hydra_actor_entity(&game, speaker.as_deref());
                viewer_talk::background::ask(viewer_talk::background::SpeechAsk {
                    conversation: conversation.to_string(),
                    opening: viewer_talk::background::Opening::Transmission(tag),
                    unit: unit.filter(|id| *id != PLAYER),
                    target: speaker.map(|s| record_of(&s).to_string()),
                });
            }
            AudioCommand::PlayAmbient {
                ambient,
                target,
                is_cc,
            } => {
                let (ent_id, world_pos) = resolve_hydra_actor_entity(&game, target.as_deref());
                // The background speech system finds the speakers itself, and
                // waits for those whose bodies are not shown yet.
                if let Some((conversation, tag)) = viewer_talk::background::ambient_line(&ambient) {
                    info!(
                        "hydra_audio: ambient{} conversation '{ambient}' on {target:?}",
                        if is_cc { " CC" } else { "" }
                    );
                    viewer_talk::background::ask(viewer_talk::background::SpeechAsk {
                        conversation: conversation.to_string(),
                        opening: viewer_talk::background::Opening::Tag(tag),
                        unit: ent_id,
                        target: target.map(|t| record_of(&t).to_string()),
                    });
                } else if !is_actor_phased_or_hidden(&game, target.as_deref(), ent_id) {
                    fx_sounds.0.push(viewer_bodies::fx::AttenuatedSoundEvent {
                        start_event: ambient,
                        stop_event: String::new(),
                        gain: 0.85,
                        fade_in: 0.1,
                        fade_out: 0.2,
                        is_3d: world_pos.is_some(),
                        world_pos,
                        source_entity: ent_id,
                        min_distance: 8.0,
                        max_distance: 40.0,
                        cutoff_distance: 50.0,
                        volume_outside_cones: 1.0,
                        delay: 0.0,
                        always_play: true,
                        owner: None,
                    });
                }
            }
        }
    }

    // 3. Animation, weapon draw, and morph commands.
    for cmd in viewer_area::hydra_runner::take_anim_commands() {
        match cmd {
            AnimCommand::PlayAnimation { anim, target }
            | AnimCommand::PlayClassAnimation { anim, target }
            | AnimCommand::PlayWeaponTypeAnimation { anim, target }
            | AnimCommand::QueueAnimation { anim, target }
            | AnimCommand::PlayAppearance {
                appearance: anim,
                target,
            } => {
                if let (Some(who), _) = resolve_hydra_actor_entity(&game, target.as_deref()) {
                    driven::push_script_action(driven::ScriptAction {
                        who,
                        ability: play::AbilityId(0),
                        action: anim,
                        choices: Vec::new(),
                    });
                }
            }
            AnimCommand::PopWeaponOut { target } | AnimCommand::PopWeaponIn { target } => {
                if let (Some(who), _) = resolve_hydra_actor_entity(&game, target.as_deref()) {
                    asks.0
                        .push((who, driven::Ask::Holster, driven::Wait::Seconds(0.0)));
                }
            }
            AnimCommand::MorphApply { morph, target } => {
                info!("hydra_anim: Morph Apply '{morph}' on {target:?}");
                game.log.push(format!("Transformed: {morph}"));
            }
            AnimCommand::MorphRemove { target, .. } => {
                info!("hydra_anim: Morph Remove on {target:?}");
            }
        }
    }

    // 4. Camera shake commands.
    for cmd in viewer_area::hydra_runner::take_camera_shakes() {
        *shake_seed = shake_seed.wrapping_add(1);
        camera_shake
            .active
            .push(viewer_bodies::fx::ActiveShake::new(
                cmd.magnitude,
                cmd.duration,
                0.0,
                2,
                *shake_seed,
            ));
    }

    // 5. Screen overlay fade state (`Fade to Overlay` / `Fade from Overlay`).
    let fade = viewer_area::hydra_runner::fade_state();
    if fade.overlay != *active_overlay {
        if let Some(prev) = active_overlay.take() {
            game.overlay_requests.push(viewer::OverlayRequest {
                overlay: swtor_story::overlays::OverlayScreen {
                    kind: 1,
                    priority: 1,
                    cinematic: false,
                    swf: prev,
                },
                on: false,
                seconds: 0.5,
            });
        }
        if let Some(next) = fade.overlay.clone() {
            let ov = swtor_story::overlays::OverlayScreen {
                kind: 1,
                priority: 1,
                cinematic: false,
                swf: next.clone(),
            };
            game.overlay_preload.push(ov.clone());
            game.overlay_requests.push(viewer::OverlayRequest {
                overlay: ov,
                on: true,
                seconds: 0.5,
            });
            *active_overlay = Some(next);
        }
    }

    // 6. World/encounter/inventory state commands.
    for cmd in viewer_area::hydra_runner::take_world_commands() {
        match cmd {
            WorldCommand::ResetEncounter { encounter } => {
                let restored = reset_encounter(
                    &mut game,
                    ledger.as_deref_mut(),
                    walk.as_deref_mut(),
                    phase_state.as_deref_mut(),
                    &encounter,
                );
                viewer_area::hydra_runner::set_encounter_cleared(&encounter, false);
                if let (Some(install), Some(catalog)) =
                    (shared_install.as_deref(), shared_catalog.as_deref())
                    && let Some(script) =
                        hydra_script_ref_on(&install.0, &catalog.0, &encounter, ENC_HYDRA_SCRIPT)
                {
                    let ctx = viewer_area::hydra_runner::ActorContext {
                        self_actor: Some(encounter.clone()),
                        object_self: Some(encounter.clone()),
                        instigator: Some("player".to_string()),
                        phase_owner: Some("player".to_string()),
                        ..Default::default()
                    };
                    viewer_area::hydra_runner::enqueue_event(
                        &script,
                        "On Encounter Reset",
                        area_id,
                        false,
                        ctx,
                    );
                }
                info!("hydra_world: Reset Encounter '{encounter}' ({restored} unit(s))");
            }
            WorldCommand::ResetPlaceable { placeable } => {
                viewer_area::hydra_runner::clear_placeable_state(&placeable);
                for item in &mut game.interactables {
                    if viewer_area::hydra_runner::actors::target_matches(&item.record, &placeable)
                        || viewer_area::hydra_runner::actors::target_matches(&item.name, &placeable)
                    {
                        item.closed = false;
                        item.restricted = false;
                    }
                }
                info!("hydra_world: Reset Placeable '{placeable}'");
            }
            WorldCommand::DeactivateDispensedEncounter { encounter } => {
                // The command also turns its spawners off in `PhaseState`, so
                // phasing hides the bodies.
                park_encounter(&mut game, walk.as_deref_mut(), &encounter);
                info!("hydra_world: Deactivate Dispensed Encounter '{encounter}'");
            }
            WorldCommand::SetAttackWave { encounter, wave } => {
                if let Ok(wave_num) = wave.trim().parse::<i64>() {
                    let mut updated = 0usize;
                    let one = unit_of_one(&encounter);
                    let Game {
                        world,
                        foe_spawners,
                        foe_records,
                        ..
                    } = &mut *game;
                    for u in &mut world.units {
                        // The command names an encounter or one NPC of it.
                        let post = foe_spawners.get(&u.id);
                        let names = [
                            post.and_then(|(_, e)| e.as_deref()),
                            post.map(|(s, _)| s.as_str()),
                            foe_records.get(&u.id).map(String::as_str),
                        ];
                        let matches = match one {
                            Some(one) => one == Some(u.id),
                            None => {
                                encounter.is_empty()
                                    || names.into_iter().flatten().any(|name| {
                                        viewer_area::hydra_runner::actors::target_matches(
                                            name, &encounter,
                                        )
                                    })
                            }
                        };
                        if matches && let Some(b) = &mut u.brain {
                            b.active_wave = Some(wave_num);
                            updated += 1;
                        }
                    }
                    info!(
                        "hydra_world: Set Attack Wave '{wave}' on '{encounter}' ({updated} unit(s))"
                    );
                } else {
                    info!("hydra_world: Set Attack Wave '{wave}' on '{encounter}'");
                }
            }
            WorldCommand::SetFaction { target, faction } => {
                let trimmed = faction.trim();
                let loadout = game.menu.gameplay.loadout;
                let empire_player = crate::armory::empire_player(
                    input::options::LOADOUTS[loadout.min(input::options::LOADOUTS.len() - 1)].0,
                );
                let pkg = armory.as_deref().and_then(|a| a.factions.by_name(trimmed));
                let faction_id = pkg.map(|p| p.id);
                let is_hostile = if let Some(p) = pkg {
                    armory
                        .as_deref()
                        .is_some_and(|a| a.factions.is_hostile_to(p.id, empire_player))
                } else {
                    let lower = trimmed.to_ascii_lowercase();
                    let h = lower.contains("hostile")
                        || lower.contains("enemy")
                        || lower.contains("aggro");
                    let f = lower.contains("friendly") || lower.contains("neutral");
                    h && !f
                };
                if let (Some(id), _) = resolve_hydra_actor_entity(&game, target.as_deref())
                    && id != PLAYER
                {
                    change_side(&mut game, id, is_hostile, faction_id);
                } else if let Some(wanted) =
                    target.as_deref().map(str::trim).filter(|s| !s.is_empty())
                    && let Some(pe) = pending_enemies.as_deref_mut()
                {
                    let mut promoted = false;
                    let place = owners::record_and_place(wanted).1;
                    if let Some(idx) = pe.dormant.iter().position(|(_, spn, names)| {
                        if let Some(place) = place {
                            return area_stream::move_points::NpcPlace::of(spn).0 == place
                                && target_matches(&spn.fqn, wanted);
                        }
                        viewer_area::hydra_runner::actors::target_matches(&spn.fqn, wanted)
                            || names.iter().any(|n| {
                                !n.is_empty()
                                    && viewer_area::hydra_runner::actors::target_matches(n, wanted)
                            })
                    }) {
                        let (ent, spn, _) = pe.dormant.swap_remove(idx);
                        queue_to_arm(pe, ent, spn, is_hostile, faction_id);
                        promoted = true;
                    }
                    let named = npc_named(&game, wanted)
                        .filter(|_| !promoted)
                        .map(|n| (n.name.clone(), n.record.clone(), to_bevy(n.stands_at())));
                    if let Some((name, record, npc_pos)) = named {
                        // Their own body if it is there, and the nearest one
                        // if not. An enemy may have walked over to the post.
                        let owner = |e: Entity| owners.get(e).unwrap_or((None, None));
                        let rank = |e: Entity, at: &Transform| {
                            let other = owner(e).0.is_some_and(|home| home.0 != record);
                            (other, at.translation.distance_squared(npc_pos))
                        };
                        let nearest = area_npcs
                            .iter()
                            .map(|(e, at, _)| (e, rank(e, at)))
                            .min_by(|(_, a), (_, b)| a.0.cmp(&b.0).then(a.1.total_cmp(&b.1)));
                        // The scene takes the bodies it made itself away when
                        // it ends, and a unit would fight on without one.
                        let of_scene = nearest.is_some_and(|(e, _)| {
                            owner(e).0.is_none()
                                && cutscene
                                    .as_deref()
                                    .is_some_and(|scene| is_scene_body(scene, e))
                        });
                        if of_scene {
                            warn!("foes: {record} has only a scene's body, so it changes no side");
                        }
                        if let Some((ent, _)) = nearest.filter(|_| !of_scene) {
                            // One who has a unit changes sides with it.
                            let armed = owner(ent).1.is_some_and(|body| {
                                change_side(&mut game, body.0, is_hostile, faction_id)
                            });
                            if !armed {
                                let spn = viewer::model::Spawner {
                                    name,
                                    path: String::new(),
                                    fqn: record.clone(),
                                    kind: swtor_world::spawners::SpawnerKind::Creature,
                                    encounter: None,
                                    encounter_instance: None,
                                    idle: None,
                                    position: npc_pos.to_array(),
                                    rotation: fmt_swtor::math::Quat::default(),
                                };
                                queue_to_arm(pe, ent, spn, is_hostile, faction_id);
                            }
                        }
                    }
                }
            }
            WorldCommand::StartPhaseTimedRun { arg } => {
                game.log.push(format!("Timed run started ({arg})"));
            }
            WorldCommand::SetActiveAndOwned { target, owner } => {
                info!("hydra_world: Set Active and Owned '{target}' owner={owner:?}");
            }
            WorldCommand::ContactUpdate { op, contact, arg } => {
                info!("hydra_world: Contact {op} on '{contact}' ({arg})");
            }
            WorldCommand::RollLootPackage { package } => match shared_catalog.as_deref() {
                Some(catalog) => give_package(&game, &catalog.0, &package),
                None => warn!("hydra_world: loot package {package}: the game files are not read"),
            },
            WorldCommand::ForceLeash { target } => {
                let mut sent = 0usize;
                for id in enemies_named(&game, &target) {
                    sent += usize::from(sim::defeat::send_home(&mut game.world, id));
                }
                info!("hydra_world: Force Leash '{target}' ({sent} unit(s) sent home)");
            }
            WorldCommand::SetMedCenterEnable { spawner, enabled } => {
                let placed = placed.as_deref().map_or(&[][..], |p| p.0.as_slice());
                let found =
                    switch_medical_centers(&mut game.med_centers, placed, &spawner, enabled);
                info!("hydra_world: Set MedCenter Enable '{spawner}' {enabled} ({found} found)");
            }
            WorldCommand::JumpToMedcenter => {
                jump_to_medical_center(&mut game, walk.as_deref_mut());
            }
            WorldCommand::ToggleExhaustionVolume { volumes, on } => {
                let found = parsed_area.as_deref().map_or(0, |parsed| {
                    crate::exhaustion::toggle(&parsed.0, &volumes, on)
                });
                info!("hydra_world: Toggle Exhaustion Volume {volumes:?} {on} ({found} found)");
            }
        }
    }

    // 7. Space-combat commands (explicitly documented out-of-scope until space rail-shooter mode exists).
    for cmd in viewer_area::hydra_runner::take_space_commands() {
        match cmd {
            SpaceCommand::VoLine { line } => {
                info!(
                    "hydra_space: [out-of-scope: no space combat mode] Space Combat VO Line '{line}'"
                );
            }
            SpaceCommand::ChangeSpacedust { arg } => {
                info!(
                    "hydra_space: [out-of-scope: no space combat mode] Space Combat Change Spacedust '{arg}'"
                );
            }
        }
    }

    // Fallback drain for GUI commands when compiled without `flash_hud`.
    if !openhero_state::hooks().flash_hud_compiled {
        for cmd in viewer_area::hydra_runner::take_gui_commands() {
            game.log.push(format!("Hydra UI: {cmd:?}"));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_body_that_a_scene_made_is_known() {
        let mut world = bevy::prelude::World::new();
        let (own, scene_body) = (world.spawn_empty().id(), world.spawn_empty().id());
        let mut scene = viewer::state::CutsceneState::default();
        scene.spawned_cast.push(("npc.a".into(), scene_body));
        assert!(is_scene_body(&scene, scene_body));
        assert!(!is_scene_body(&scene, own));
    }

    #[test]
    fn a_closed_medical_center_is_out_until_it_opens() {
        let _guard = viewer_area::hydra_runner::test_guard();
        let placed = [swtor_story::cutscene::PlacedStage {
            fqn: "spn.test.medcenter.near".into(),
            room: String::new(),
            position: [10.0, 0.0, -20.0],
            rotation: fmt_swtor::math::Quat::IDENTITY,
        }];
        let mut centers = vec![[1_000, 2_000, 0], [9_000, 0, 0]];
        let near = "spn.test.medcenter.near";
        assert_eq!(
            switch_medical_centers(&mut centers, &placed, near, false),
            1
        );
        assert_eq!(centers, [[9_000, 0, 0]]);
        assert!(travel_requests::closed_center_near(
            [10.0, 0.0, -18.0],
            15.0
        ));
        assert_eq!(switch_medical_centers(&mut centers, &placed, near, true), 1);
        assert_eq!(centers.len(), 2);
        assert!(!travel_requests::closed_center_near(
            [10.0, 0.0, -18.0],
            15.0
        ));
        assert_eq!(
            switch_medical_centers(&mut centers, &placed, "spn.test.other", false),
            0
        );
    }

    #[test]
    fn a_loot_package_gives_one_item_near_the_player_s_level() {
        let names = [
            "itm.eq.random.chest.medium.premium.level_010",
            "itm.eq.random.chest.medium.premium.level_050",
        ];
        let mut tables = LootTables::from_names(names);
        assert_eq!(tables.gear.len(), 2);
        // Every roll asks for the quality these two have.
        tables.config.rarity_weights = [[0, 1, 0]; 6];
        let player = PlayerGear::of_class("jedi_knight");
        for seed in 1..20 {
            assert_eq!(
                roll_package(&tables, &player, 12, seed).as_deref(),
                Some(names[0])
            );
        }
        assert_eq!(roll_package(&LootTables::default(), &player, 12, 1), None);
    }

    #[test]
    fn force_leash_finds_an_enemy_by_its_npc_record() {
        let mut g = openhero_state::new_game(false);
        let id = EntityId(900);
        g.world
            .units
            .push(sim::Unit::new(id, 1_000, [0, 0, 0], true));
        let record = "npc.alliance.galactic_threads.tatooine.mercenary_leader";
        g.foe_records.insert(id, record.into());
        assert_eq!(enemies_named(&g, record), [id]);
        assert!(enemies_named(&g, "npc.test.other").is_empty());
    }

    #[test]
    fn a_reset_encounter_sends_its_whole_limit_again() {
        use crate::spawn_ledger::{Fall, PostRules};
        let mut g = openhero_state::new_game(false);
        let id = EntityId(900);
        let mut foe = sim::Unit::new(id, 1_000, [0, 0, 0], true);
        foe.hp = 0;
        g.world.units.push(foe);
        g.foe_spawners
            .insert(id, ("spn.test.wave".into(), Some("enc.test.wave".into())));
        let rules = PostRules {
            limit: Some(2),
            refill_ms: Some(5_000),
            respawn_ms: None,
        };
        let mut ledger = SpawnLedger::default();
        ledger.arm(id, "post", rules, 1);
        // The reset comes during the five seconds before the second one.
        assert_eq!(ledger.fell(id, false), Fall::Refill(5_000));
        g.respawn.push((id, 5_000));
        g.foe_died_at.insert(id, 0);
        assert_eq!(
            reset_encounter(&mut g, Some(&mut ledger), None, None, "enc.test.wave"),
            1
        );
        assert!(g.world.unit(id).expect("the foe").alive());
        assert!(g.respawn.is_empty() && g.foe_died_at.is_empty());
        assert_eq!(ledger.refilling().count(), 0);
        // Two come again, as before the reset.
        assert_eq!(ledger.fell(id, false), Fall::Refill(5_000));
        ledger.revived(id);
        assert_eq!(ledger.fell(id, false), Fall::Encounter(None));
    }

    /// A game with one foe of `enc.test.wave` 30 m from its post, and its body.
    fn encounter_away() -> (Game, Walk, EntityId) {
        let mut g = openhero_state::new_game(false);
        let id = EntityId(900);
        let mut foe = sim::Unit::new(id, 1_000, [3_500, 0, 0], true);
        let home = [500, 0, 0];
        foe.brain = Some(sim::ai::Brain::swtor(home, vec![], 300, 1_000, None));
        g.world.units.push(foe);
        g.foe_spawners
            .insert(id, ("spn.test.wave".into(), Some("enc.test.wave".into())));
        let mut walk = Walk::default();
        let mut body = FoeWalk::default();
        body.motion.feet = bevy_to_area(Vec3::new(35.0, 0.0, 0.0));
        walk.foes.insert(id, body);
        (g, walk, id)
    }

    fn body_at(walk: &Walk, id: EntityId) -> Vec3 {
        area_to_bevy(walk.foes[&id].motion.feet)
    }

    #[test]
    fn a_reset_encounter_takes_its_bodies_along() {
        let home = Vec3::new(5.0, 0.0, 0.0);
        let (mut g, mut walk, id) = encounter_away();
        reset_encounter(&mut g, None, Some(&mut walk), None, "enc.test.wave");
        assert_eq!(g.world.unit(id).expect("the foe").position, [500, 0, 0]);
        assert_eq!(body_at(&walk, id), home);

        // One that was out of the world, with nothing that decides about it.
        let (mut g, mut walk, id) = encounter_away();
        park_encounter(&mut g, Some(&mut walk), "enc.test.wave");
        assert!(g.world.unit(id).is_none() && g.phased_units.len() == 1);
        assert!(!walk.foes[&id].active);
        reset_encounter(&mut g, None, Some(&mut walk), None, "enc.test.wave");
        assert!(g.world.unit(id).is_some() && g.phased_units.is_empty());
        assert!(walk.foes[&id].active);
        assert_eq!(body_at(&walk, id), home);
    }

    #[test]
    fn a_reset_leaves_it_to_phasing_who_comes_back() {
        let (mut g, mut walk, id) = encounter_away();
        g.world.units.iter_mut().for_each(|u| {
            if u.id == id {
                u.hp = 0;
            }
        });
        park_encounter(&mut g, Some(&mut walk), "enc.test.wave");
        let mut phases = openhero_state::phases::PhaseState::new();
        let epoch = phases.0.dirty_epoch;
        let reset = reset_encounter(
            &mut g,
            None,
            Some(&mut walk),
            Some(&mut phases),
            "enc.test.wave",
        );
        assert_eq!(reset, 1);
        assert!(g.world.unit(id).is_none(), "it would fight unseen");
        let foe = &g.phased_units[0];
        assert_eq!((foe.hp, foe.position), (foe.max_hp, [500, 0, 0]));
        assert!(!walk.foes[&id].active);
        assert_eq!(body_at(&walk, id), Vec3::new(5.0, 0.0, 0.0));
        assert!(phases.0.dirty_epoch > epoch);
        // Nobody out of the world means nothing to look at.
        let (mut g, mut walk, id) = encounter_away();
        let epoch = phases.0.dirty_epoch;
        let all = (Some(&mut walk), Some(&mut phases));
        reset_encounter(&mut g, None, all.0, all.1, "enc.test.wave");
        assert!(g.world.unit(id).is_some());
        assert_eq!(phases.0.dirty_epoch, epoch);
    }

    #[test]
    fn an_npc_waits_only_once_to_be_armed() {
        let spawner = viewer::model::Spawner {
            name: "guard".into(),
            path: String::new(),
            fqn: "spn.test.guard".into(),
            kind: swtor_world::spawners::SpawnerKind::Creature,
            encounter: None,
            encounter_instance: None,
            idle: None,
            position: [0.0; 3],
            rotation: fmt_swtor::math::Quat::IDENTITY,
        };
        let entity = bevy::prelude::World::new().spawn_empty().id();
        let mut pending = PendingAreaEnemies::default();
        let names = [String::new(), String::new(), String::new()];
        pending.dormant.push((entity, spawner.clone(), names));
        queue_to_arm(&mut pending, entity, spawner.clone(), false, None);
        queue_to_arm(&mut pending, entity, spawner, true, Some(7));
        assert_eq!(pending.queue.len(), 1);
        assert!(pending.dormant.is_empty() && pending.forced.contains(&entity));
        assert_eq!(pending.faction_overrides.get(&entity), Some(&7));
    }

    #[test]
    fn a_new_side_reaches_a_unit_in_and_out_of_the_world() {
        let (mut g, _, id) = encounter_away();
        assert!(change_side(&mut g, id, false, Some(3)));
        let foe = g.world.unit(id).expect("the foe");
        assert!(!foe.hostile && foe.faction_id == Some(3));
        park_encounter(&mut g, None, "enc.test.wave");
        assert!(change_side(&mut g, id, true, None));
        let foe = &g.phased_units[0];
        assert!(foe.hostile && foe.faction_id == Some(3));
        assert_eq!(g.npc_attitudes.get("spn.test.wave"), Some(&(true, true)));
        assert!(!change_side(&mut g, EntityId(901), true, None));
    }

    #[test]
    fn a_jump_moves_the_player_or_returns_the_defeated() {
        let _guard = viewer_area::hydra_runner::test_guard();
        let mut g = openhero_state::new_game(false);
        g.med_centers = vec![[5_000, 0, 0]];
        let mut walk = Walk::default();
        let _ = take_return();
        jump_to_medical_center(&mut g, Some(&mut walk));
        let at = g.world.unit(PLAYER).expect("the player").position;
        assert_eq!((at[0], at[1]), (5_000, 0));
        assert!(!take_return());
        g.defeat = Some(sim::defeat::Defeat::start(PLAYER, 0, [0; 3]));
        jump_to_medical_center(&mut g, Some(&mut walk));
        assert!(take_return());
    }
}
