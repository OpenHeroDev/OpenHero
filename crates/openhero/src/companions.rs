//! Companion entity spawn, kit/stat wiring, and `sim::Unit` sync for the viewer.

use crate::armory::Armory;
use crate::{
    Game, PLAYER, SharedCatalog, SharedInstall, TestBodyBuilder, Walk, bevy_to_area, spawner,
    to_bevy,
};
use bevy::prelude::*;
use play::{AbilityId, EntityId};
use sim::Alignment;
use sim::ai::{CompanionBrain, CompanionStance};
use sim::companion_ai::trailing_spot;
use sim::companions::CompanionRole;
use std::path::Path;
use std::sync::Arc;
use swtor_world::companions::{
    AffectionRankThreshold, CompanionScaling, KitRole, build_kit_abilities, rank_for_affection,
    read_affection_rank_map, resolve_kit_for_install,
};

/// Tracks the currently spawned companion unit and Bevy entity in the viewer.
#[derive(Resource, Default)]
pub(crate) struct ActiveCompanion {
    pub spec_id: Option<u64>,
    pub unit_id: Option<EntityId>,
    pub entity: Option<Entity>,
    pub role: CompanionRole,
    /// The level it was last set for: the player's, held to the area's limit.
    pub level: u8,
    /// The influence rank its stats were last worked out at.
    pub rank: u32,
    pub stance: CompanionStance,
    pub roster: Option<swtor_world::companions::Roster>,
    pub rank_map: Vec<AffectionRankThreshold>,
    pub scaling: Option<CompanionScaling>,
    /// The record and the ability package whose scripts the effect runner was
    /// last given.
    pub scripts_for: Option<(String, u64)>,
}

/// Synchronizes `game.world.companions().summoned()` with a live `sim::Unit`,
/// `FoeWalk` capsule, and dressed Bevy entity.
#[allow(clippy::too_many_arguments)]
pub(crate) fn sync_summoned_companion(
    mut commands: Commands,
    mut game: ResMut<Game>,
    mut walk: ResMut<Walk>,
    mut active: ResMut<ActiveCompanion>,
    shared_install: Option<Res<SharedInstall>>,
    shared_catalog: Option<Res<SharedCatalog>>,
    armory: Option<Res<Armory>>,
    mut builder: Option<ResMut<TestBodyBuilder>>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    mut images: ResMut<Assets<Image>>,
    loading: Query<(), With<crate::LoadingScreen>>,
    entities: Query<()>,
) {
    // An area clears its units and bodies as it loads: the companion is put
    // beside the player once it is ready.
    if !loading.is_empty() || builder.is_none() {
        return;
    }
    let summoned = game.world.companions().summoned().cloned();
    let Some(state) = summoned else {
        despawn_active(&mut commands, &mut game, &mut walk, &mut active);
        return;
    };

    // If already spawned for this spec and role, just keep stance synced. It
    // fights at the player's level and under the area's same limit, so a new
    // level or influence rank sets it again, once it is out of the fight.
    let level = game.combat_level();
    let fighting = active
        .unit_id
        .and_then(|id| game.world.unit(id))
        .is_some_and(|u| u.in_combat);
    let here = active
        .unit_id
        .is_some_and(|id| game.world.unit(id).is_some())
        && active.entity.is_none_or(|body| entities.contains(body));
    if here
        && active.spec_id == Some(state.spec_id)
        && active.role == state.role
        && (fighting
            || (active.level == level
                && active.rank == rank_for_affection(&active.rank_map, state.influence)))
    {
        if let Some(uid) = active.unit_id
            && let Some(u) = game.world.units.iter_mut().find(|u| u.id == uid)
            && let Some(cb) = &mut u.companion_brain
        {
            cb.stance = active.stance;
            if !cb
                .switched_off
                .iter()
                .map(|a| a.0)
                .eq(state.switched_off_now())
            {
                cb.switched_off = state.switched_off_now().map(AbilityId).collect();
            }
        }
        return;
    }

    despawn_active(&mut commands, &mut game, &mut walk, &mut active);

    let (Some(install_res), Some(catalog_res)) =
        (shared_install.as_deref(), shared_catalog.as_deref())
    else {
        return;
    };
    let install = &install_res.0;
    let catalog = &catalog_res.0;

    if active.roster.is_none() {
        active.roster = Some(swtor_world::companions::read(install, catalog, "en-us"));
        let source = swtor_world::catalog::InstallSource { catalog, install };
        if let Ok(map) = read_affection_rank_map(&source) {
            active.rank_map = map;
        }
        active.scaling = Some(CompanionScaling::load(Path::new(
            "data/combat/companions.txt",
        )));
    }

    let Some(comp) = active
        .roster
        .as_ref()
        .and_then(|r| r.companions.iter().find(|c| c.spec == state.spec_id))
        .cloned()
    else {
        return;
    };

    let rank = rank_for_affection(&active.rank_map, state.influence);
    let scaling = active.scaling.as_ref().cloned().unwrap_or_default();
    let kit_role = KitRole::from(state.role);
    let stats = scaling.stats_for(kit_role, comp.stat_pkg_for(kit_role), level, rank);

    let mut ability_ids = Vec::new();
    let mut chances = Vec::new();
    let mut priorities = Vec::new();
    let mut thresholds = Vec::new();
    let mut target_thresholds = Vec::new();
    let mut reach = 400;

    if let (Some(arm), Some(kit)) = (
        armory.as_deref(),
        resolve_kit_for_install(install, catalog, &comp, kit_role, None),
    ) {
        name_kit(install, &kit);
        let scripts = (comp.record.clone(), kit.package_id);
        if active.scripts_for.as_ref() != Some(&scripts) {
            give_kit_scripts(install, catalog, arm, &comp.record, &kit);
            active.scripts_for = Some(scripts);
        }
        let built = build_kit_abilities(&kit, &arm.tables, &arm.keys, level, &stats);
        for (def, entry) in built {
            if def.range > reach {
                reach = def.range;
            }
            let id = def.id;
            if game.world.ability(id).is_none() {
                game.world.abilities.push(def);
            }
            ability_ids.push(id);
            chances.push(entry.chance_weight());
            priorities.push(entry.priority.unwrap_or(0));
            let thresh = match entry.health_threshold {
                Some(t) if (1..=100).contains(&t) => t as u32,
                _ => 0,
            };
            thresholds.push(thresh);
            target_thresholds.push(thresh > 0 && state.role != CompanionRole::Heal);
        }
    }

    let (player_pos, player_facing) = game
        .world
        .unit(PLAYER)
        .map_or(([0, 0, 0], 0), |p| (p.position, p.facing_deg));
    let spawn_pos = trailing_spot(player_pos, player_facing, 250);

    let id = spawner::free_id(&game.world);
    let mut unit = sim::Unit::new(id, stats.max_hp, spawn_pos, false);
    unit.alignment = Alignment::Player;
    unit.level = level;
    unit.toughness = 8;
    unit.master = Some(PLAYER);
    unit.speed = 18;
    unit.stats.defence = stats.defense_per_mille;
    unit.stats.armour = stats.armor_per_mille;
    if let Ok(record) = catalog.fields_by_name(install, &comp.record) {
        let source = swtor_world::catalog::InstallSource { catalog, install };
        unit.body_radius = crate::armory::body_radius_cm(&source, &record);
    }
    let mut cb = CompanionBrain::new(PLAYER, state.role, ability_ids, reach);
    cb.stance = active.stance;
    cb.switched_off = state.switched_off_now().map(AbilityId).collect();
    cb.chances = chances;
    cb.priorities = priorities;
    cb.thresholds = thresholds;
    cb.target_thresholds = target_thresholds;
    unit.companion_brain = Some(cb);

    game.world.units.push(unit);
    if let Some(name) = &comp.display {
        game.foe_names.insert(id, name.clone());
    }
    game.companion_records.insert(id, comp.record.clone());
    if let Some(p) = game.world.units.iter_mut().find(|u| u.id == PLAYER) {
        p.companion = Some(id);
    }

    walk.foes.insert(
        id,
        viewer::FoeWalk {
            motion: viewer::collision::Motion {
                feet: bevy_to_area(to_bevy(spawn_pos)),
                ..Default::default()
            },
            moving: false,
            ..Default::default()
        },
    );

    let entity = builder.as_deref_mut().and_then(|b| {
        viewer::appearance::appearance_for_record(install, &b.catalog, &comp.record)
            .ok()
            .and_then(|appearance| {
                viewer_bodies::dress_unit(
                    &mut commands,
                    &mut game,
                    install,
                    &b.catalog,
                    &mut b.sets,
                    &mut b.clip_names,
                    &mut b.library,
                    &mut meshes,
                    &mut materials,
                    &mut images,
                    &comp.record,
                    &appearance,
                    id,
                )
            })
    });

    active.spec_id = Some(state.spec_id);
    active.unit_id = Some(id);
    active.entity = entity;
    active.role = state.role;
    active.level = level;
    active.rank = rank;
}

/// Remembers the name and icon of each of a kit's abilities, for the
/// companion's quickbar and the combat log.
fn name_kit(install: &tor_vfs::Install, kit: &swtor_world::companions::CompanionKit) {
    let refs: Vec<_> = kit
        .abilities
        .iter()
        .filter_map(|(a, _)| Some((a.id, a.name_ref.clone()?)))
        .collect();
    let mut english = swtor_world::abilities::english_names(install, &refs);
    if let Ok(mut icons) = crate::armory::ABILITY_ICONS.lock() {
        icons.get_or_insert_with(Default::default).extend(
            kit.abilities
                .iter()
                .filter_map(|(a, _)| Some((a.id, a.numbers.animation.clone()?))),
        );
    }
    for (a, _) in &kit.abilities {
        let label = english
            .remove(&a.id)
            .unwrap_or_else(|| swtor_world::arsenal::display_name(&a.name));
        crate::armory::remember_name(a.id, label);
    }
}

/// Gives the effect runner the scripts and clips of a companion's abilities,
/// for the weapon in the companion's record. Its shots then fire from its own
/// weapon, as an enemy's do. The scripts are read beside the frame, because
/// reading a kit's scripts can take longer than a frame.
fn give_kit_scripts(
    install: &Arc<tor_vfs::Install>,
    catalog: &Arc<swtor_world::catalog::PrototypeCatalog>,
    armory: &Armory,
    record: &str,
    kit: &swtor_world::companions::CompanionKit,
) {
    let Some(table) = armory.actions.clone() else {
        return;
    };
    let (install, catalog) = (install.clone(), catalog.clone());
    let record = record.to_string();
    let abilities: Vec<(AbilityId, String)> = kit
        .abilities
        .iter()
        .map(|(a, _)| (a.id, a.name.clone()))
        .collect();
    bevy::tasks::AsyncComputeTaskPool::get()
        .spawn(async move {
            tor_vfs::priority::background();
            let weapons = catalog
                .fields_by_name(&install, &record)
                .map(|fields| {
                    viewer::appearance::weapon_meshes_for_record(&install, &catalog, &fields, "bmf")
                })
                .unwrap_or_default();
            let source = swtor_world::catalog::InstallSource {
                catalog: &catalog,
                install: &install,
            };
            crate::armory::register_kit_clips(
                &install,
                &catalog,
                &source,
                &table,
                abilities.iter().map(|(id, name)| (*id, name.as_str())),
                crate::armory::script_weapon(&weapons),
                crate::armory::KitOwner::Other,
            );
        })
        .detach();
}

fn despawn_active(
    commands: &mut Commands,
    game: &mut Game,
    walk: &mut Walk,
    active: &mut ActiveCompanion,
) {
    if let Some(uid) = active.unit_id.take() {
        game.world.units.retain(|u| u.id != uid);
        game.world
            .auras
            .retain(|a| a.target != uid && a.source != uid);
        walk.foes.remove(&uid);
        game.foe_names.remove(&uid);
        game.companion_records.remove(&uid);
    }
    if let Some(p) = game.world.units.iter_mut().find(|u| u.id == PLAYER) {
        p.companion = None;
    }
    if let Some(ent) = active.entity.take() {
        commands.entity(ent).try_despawn();
    }
    active.spec_id = None;
}
