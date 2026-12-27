//! Runtime addon catalog, restart-required tracking, and live model/texture
//! hot-reload pipeline.
//!
//! Bridges `tor_vfs::Install` with the docked Addon Manager UI and every
//! runtime asset cache (`AreaMaterials`, `PendingAreaNpcs`, `TestBodyBuilder`,
//! `CreatorScreen`, `FxTextureCache`, `PropChunks`, `worn_look`, and
//! `area_switch`).

use std::collections::{HashMap, HashSet};

use bevy::prelude::*;
use tor_vfs::package::{AddonFormat, Affects, Package};

/// Player-facing snapshot of one discovered addon package.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AddonView {
    pub id: String,
    pub name: String,
    pub version: String,
    pub author: String,
    pub description: String,
    pub format: AddonFormat,
    pub affects: Affects,
    pub enabled: bool,
    pub live_reloadable: bool,
    pub requires_restart: bool,
    pub restart_required_pending: bool,
    pub file_count: usize,
    pub notices: Vec<String>,
}

/// Top-of-panel status or restart-required banner message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AddonBanner {
    pub text: String,
    pub is_warning: bool,
}

/// Synchronized addon list and status read by the Addon Manager UI.
#[derive(Resource, Default, Debug, Clone)]
pub struct AddonCatalog {
    pub entries: Vec<AddonView>,
    pub notices: Vec<String>,
    pub revision: u64,
    pub last_banner: Option<AddonBanner>,
}

impl AddonCatalog {
    /// Names of every restart-required addon whose enabled state currently
    /// differs from its state when the game booted.
    pub fn pending_restart_names(&self) -> Vec<String> {
        self.entries
            .iter()
            .filter(|e| e.restart_required_pending)
            .map(|e| e.name.clone())
            .collect()
    }
}

/// UI request to enable or disable an addon by its identifier.
#[derive(Message, Debug, Clone)]
pub struct AddonToggleRequest {
    pub id: String,
    pub enabled: bool,
}

/// UI request to rescan the override folder for added, removed, or modified
/// addon packages and apply any live model or texture changes.
#[derive(Message, Debug, Clone, Default)]
pub struct AddonRescanRequest;

/// Outcome emitted after processing an [`AddonToggleRequest`].
#[derive(Message, Debug, Clone)]
#[allow(dead_code)]
pub struct AddonToggleOutcome {
    pub id: String,
    pub name: String,
    pub enabled: bool,
    pub applied_live: bool,
    pub restart_required: bool,
    pub error: Option<String>,
}

/// Internal runtime state tracking the boot-time enabled state of every
/// restart-required addon.
#[derive(Resource, Default)]
struct AddonRuntimeState {
    initialized: bool,
    boot_restart_state: HashMap<String, bool>,
}

/// Registers the addon catalog resource, toggle/rescan messages, and runtime
/// hot-reload systems.
pub struct AddonRuntimePlugin;

impl Plugin for AddonRuntimePlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<AddonCatalog>()
            .init_resource::<AddonRuntimeState>()
            .add_message::<AddonToggleRequest>()
            .add_message::<AddonRescanRequest>()
            .add_message::<AddonToggleOutcome>()
            .add_systems(
                Update,
                (sync_initial_catalog, process_addon_requests)
                    .chain()
                    .in_set(viewer::Stage::World),
            );
    }
}

fn build_addon_view(
    pkg: &Package,
    enabled: bool,
    boot_restart_state: &HashMap<String, bool>,
    all_notices: &[String],
) -> AddonView {
    let id = pkg.id().to_string();
    let restart_required_pending =
        pkg.requires_restart && (enabled != boot_restart_state.get(&id).copied().unwrap_or(false));
    let notices: Vec<String> = all_notices
        .iter()
        .filter(|line| line.contains(&id))
        .cloned()
        .collect();
    AddonView {
        id,
        name: pkg.manifest.name.clone(),
        version: pkg.version.clone(),
        author: pkg.author.clone(),
        description: pkg.description.clone(),
        format: pkg.format,
        affects: pkg.manifest.affects,
        enabled,
        live_reloadable: pkg.live_reloadable,
        requires_restart: pkg.requires_restart,
        restart_required_pending,
        file_count: pkg.file_count,
        notices,
    }
}

fn rebuild_catalog(
    install: &tor_vfs::Install,
    state: &AddonRuntimeState,
    catalog: &mut AddonCatalog,
) {
    let notices: Vec<String> = install
        .override_notices()
        .into_iter()
        .map(|n| n.describe())
        .collect();

    let mut entries = Vec::new();
    for pkg in install.packages() {
        entries.push(build_addon_view(
            &pkg,
            true,
            &state.boot_restart_state,
            &notices,
        ));
    }
    for pkg in install.packages_off() {
        entries.push(build_addon_view(
            &pkg,
            false,
            &state.boot_restart_state,
            &notices,
        ));
    }
    entries.sort_by(|a, b| {
        a.name
            .to_ascii_lowercase()
            .cmp(&b.name.to_ascii_lowercase())
            .then_with(|| a.id.cmp(&b.id))
    });

    catalog.entries = entries;
    catalog.notices = notices;
    catalog.revision = catalog.revision.wrapping_add(1);
}

fn sync_initial_catalog(
    install: Option<Res<viewer::SharedInstall>>,
    mut state: ResMut<AddonRuntimeState>,
    mut catalog: ResMut<AddonCatalog>,
) {
    if state.initialized {
        return;
    }
    let Some(install) = install else {
        return;
    };
    state.boot_restart_state.clear();
    for pkg in install.0.packages() {
        if pkg.requires_restart {
            state.boot_restart_state.insert(pkg.id().to_string(), true);
        }
    }
    for pkg in install.0.packages_off() {
        if pkg.requires_restart {
            state.boot_restart_state.insert(pkg.id().to_string(), false);
        }
    }
    state.initialized = true;
    rebuild_catalog(&install.0, &state, &mut catalog);
}

fn process_addon_requests(world: &mut World) {
    let toggle_requests: Vec<AddonToggleRequest> = world
        .get_resource_mut::<Messages<AddonToggleRequest>>()
        .map(|mut msgs| msgs.drain().collect())
        .unwrap_or_default();
    let rescan_requested = world
        .get_resource_mut::<Messages<AddonRescanRequest>>()
        .is_some_and(|mut msgs| msgs.drain().next().is_some());

    if toggle_requests.is_empty() && !rescan_requested {
        return;
    }

    let Some(install) = world
        .get_resource::<viewer::SharedInstall>()
        .map(|s| s.0.clone())
    else {
        return;
    };

    let mut combined_diff = tor_vfs::ReloadDiff::default();
    let mut outcomes: Vec<AddonToggleOutcome> = Vec::new();
    let mut banner: Option<AddonBanner> = None;

    for req in toggle_requests {
        let existing = world
            .get_resource::<AddonCatalog>()
            .and_then(|c| c.entries.iter().find(|e| e.id == req.id).cloned());
        let name = existing
            .as_ref()
            .map(|e| e.name.clone())
            .unwrap_or_else(|| req.id.clone());
        let requires_restart = existing.as_ref().is_some_and(|e| e.requires_restart);
        let live_reloadable = existing.as_ref().is_some_and(|e| e.live_reloadable);

        match install.set_addon_on(&req.id, req.enabled) {
            Ok(diff) => {
                if requires_restart || !live_reloadable {
                    let boot_on = world
                        .get_resource::<AddonRuntimeState>()
                        .and_then(|st| st.boot_restart_state.get(&req.id).copied())
                        .unwrap_or(false);
                    let pending = req.enabled != boot_on;
                    let text = if !pending {
                        format!(
                            "{name} is back to the state it started in, so no restart is needed for it."
                        )
                    } else if req.enabled {
                        format!(
                            "{name} is enabled and will take effect after you restart the game."
                        )
                    } else {
                        format!(
                            "{name} is disabled and will finish unloading after you restart the game."
                        )
                    };
                    banner = Some(AddonBanner {
                        text,
                        is_warning: pending,
                    });
                    outcomes.push(AddonToggleOutcome {
                        id: req.id,
                        name,
                        enabled: req.enabled,
                        applied_live: false,
                        restart_required: pending,
                        error: None,
                    });
                } else {
                    let will_reload_area = diff.affects_world_models;
                    merge_diff(&mut combined_diff, &diff);
                    let text = match (req.enabled, will_reload_area) {
                        (true, true) => format!(
                            "{name} is enabled, and the current area is reloading to apply its model changes."
                        ),
                        (false, true) => format!(
                            "{name} is disabled, and the current area is reloading to restore the original models."
                        ),
                        (true, false) => format!(
                            "{name} is enabled and its model and texture changes are now active."
                        ),
                        (false, false) => format!(
                            "{name} is disabled and the original models and textures have been restored."
                        ),
                    };
                    banner = Some(AddonBanner {
                        text,
                        is_warning: false,
                    });
                    outcomes.push(AddonToggleOutcome {
                        id: req.id,
                        name,
                        enabled: req.enabled,
                        applied_live: true,
                        restart_required: false,
                        error: None,
                    });
                }
            }
            Err(err) => {
                banner = Some(AddonBanner {
                    text: format!("Could not save the setting for {name}: {err}."),
                    is_warning: true,
                });
                outcomes.push(AddonToggleOutcome {
                    id: req.id,
                    name,
                    enabled: req.enabled,
                    applied_live: false,
                    restart_required: requires_restart,
                    error: Some(err.to_string()),
                });
            }
        }
    }

    if rescan_requested {
        let diff = install.rescan_overrides();
        let had_changes = !diff.is_empty();
        merge_diff(&mut combined_diff, &diff);
        let count = install.packages().len() + install.packages_off().len();
        banner = Some(AddonBanner {
            text: if had_changes {
                format!(
                    "Rescanned addons ({count} found) and reloaded the changed models and textures."
                )
            } else {
                format!("Rescanned addons ({count} found). No live model or texture files changed.")
            },
            is_warning: false,
        });
    }

    // Refresh the AddonCatalog resource from the updated Install state.
    world.resource_scope(|world, state: Mut<AddonRuntimeState>| {
        if let Some(mut catalog) = world.get_resource_mut::<AddonCatalog>() {
            rebuild_catalog(&install, &state, &mut catalog);
            if let Some(b) = banner.take() {
                catalog.last_banner = Some(b);
            }
        }
    });

    // Emit toggle outcome messages for any listeners.
    if !outcomes.is_empty()
        && let Some(mut writer) = world.get_resource_mut::<Messages<AddonToggleOutcome>>()
    {
        for outcome in outcomes {
            writer.write(outcome);
        }
    }

    if !combined_diff.is_empty() {
        apply_reload_diff(world, &install, &combined_diff);
    }
}

fn merge_diff(target: &mut tor_vfs::ReloadDiff, other: &tor_vfs::ReloadDiff) {
    for &h in &other.changed_hashes {
        if !target.changed_hashes.contains(&h) {
            target.changed_hashes.push(h);
        }
    }
    target.affects_characters |= other.affects_characters;
    target.affects_world_textures |= other.affects_world_textures;
    target.affects_world_models |= other.affects_world_models;
    target.affects_fx |= other.affects_fx;
}

/// Executes the full runtime cache invalidation and live rebuild chain for a
/// non-empty [`tor_vfs::ReloadDiff`].
fn apply_reload_diff(
    world: &mut World,
    install: &std::sync::Arc<tor_vfs::Install>,
    diff: &tor_vfs::ReloadDiff,
) {
    info!(
        "addon hot-reload: {} changed hash(es) (characters={}, world_textures={}, world_models={}, fx={})",
        diff.changed_hashes.len(),
        diff.affects_characters,
        diff.affects_world_textures,
        diff.affects_world_models,
        diff.affects_fx,
    );

    // 1. Bump AreaGeneration so NpcRoomMaterialCache clears its cached handles.
    if let Some(mut area_gen) = world.get_resource_mut::<crate::area_switch::AreaGeneration>() {
        area_gen.0 = area_gen.0.wrapping_add(1);
    }

    // 2. Clear material libraries and background prop decode queues.
    if let Some(mut area_mats) = world.get_resource_mut::<viewer::AreaMaterials>() {
        area_mats.library.clear_all();
        area_mats.decoding.clear();
        area_mats.decoded.clear();
        area_mats.reported = 0;
    }
    if let Some(mut pending_npcs) = world.get_resource_mut::<crate::area_stream::PendingAreaNpcs>()
    {
        pending_npcs.look_library.clear_all();
    }
    if let Some(mut builder) = world.get_resource_mut::<viewer_bodies::TestBodyBuilder>() {
        builder.library.clear_all();
    }
    if let Some(mut creator) = world.get_resource_mut::<crate::creator::CreatorScreen>() {
        creator.clear_caches();
    }

    // The player's look kept between areas was made from the old files.
    viewer_bodies::clear_player_look_cache();

    // 3. VFX textures and models.
    if diff.affects_fx
        && let Some(mut fx_cache) = world.get_resource_mut::<viewer_fx::fx::FxTextureCache>()
    {
        fx_cache.clear_for_reload();
    }

    let in_cutscene = world
        .get_resource::<viewer::CutsceneState>()
        .is_some_and(|c| c.active);
    let loading = world.contains_resource::<crate::area_stream::AreaLoad>()
        || world.contains_resource::<crate::area_stream::PendingAreaBuild>()
        || world.contains_resource::<crate::area_stream::RevealArea>();

    // 4. World `.gr2` model changes: reload the current area preserving the
    //    player's world position and facing. Trigger player redress first if
    //    character assets also changed.
    if diff.affects_world_models {
        if diff.affects_characters {
            #[cfg(feature = "flash_hud")]
            crate::flash::worn_look::request_redress();
        }
        if let Some(area_id) = world
            .get_resource::<viewer::AreaPlay>()
            .map(|a| a.id.clone())
            && !in_cutscene
            && !loading
        {
            let spawn = current_player_spawn(world);
            crate::area_switch::switch_area(
                world,
                crate::area_stream::AreaChoice { id: area_id, spawn },
                None,
            );
            return;
        }
    }

    // 5. Character & NPC models/textures.
    if diff.affects_characters {
        if let Some(mut pending_npcs) =
            world.get_resource_mut::<crate::area_stream::PendingAreaNpcs>()
        {
            pending_npcs.mesh_cache.clear();
            pending_npcs.reading.clear();
            pending_npcs.read.clear();
            pending_npcs.prepared.clear();
            pending_npcs.placed_looks.clear();
        }
        #[cfg(feature = "flash_hud")]
        crate::flash::worn_look::request_redress();

        if !in_cutscene && !loading {
            requeue_live_area_npcs(world, install);
        }
    }

    // 6. World texture/material-only changes: re-queue visible AreaProp
    //    materials in place without a loading screen.
    if diff.affects_world_textures && !diff.affects_world_models {
        let mut to_reveal: Vec<(Entity, String)> = Vec::new();
        let has_chunks = world.contains_resource::<crate::area_stream::PropChunks>();
        if let Some(chunks) = world.get_resource::<crate::area_stream::PropChunks>() {
            collect_chunk_prop_materials(&chunks.regular, &mut to_reveal);
            collect_chunk_prop_materials(&chunks.large, &mut to_reveal);
        }
        if !to_reveal.is_empty() {
            if let Some(mut pending) =
                world.get_resource_mut::<crate::area_stream::PendingPropMaterials>()
            {
                pending.reveals.extend(to_reveal);
            }
        } else if !has_chunks
            && !in_cutscene
            && !loading
            && let Some(area_id) = world
                .get_resource::<viewer::AreaPlay>()
                .map(|a| a.id.clone())
        {
            // Small area without chunked prop blueprints: reload the area in
            // place so static prop materials pick up the new textures.
            let spawn = current_player_spawn(world);
            crate::area_switch::switch_area(
                world,
                crate::area_stream::AreaChoice { id: area_id, spawn },
                None,
            );
        }
    }
}

fn current_player_spawn(world: &World) -> Option<swtor_world::areas::TaxiPoint> {
    let game = world.get_resource::<crate::Game>()?;
    let unit = game.world.unit(viewer::PLAYER)?;
    let feet = crate::to_bevy(unit.position);
    Some(swtor_world::areas::TaxiPoint {
        name: "current position".into(),
        position: [feet.x / 10.0, feet.y / 10.0, feet.z / 10.0],
        rotation: [0.0, game.facing.to_degrees(), 0.0],
    })
}

fn collect_chunk_prop_materials(
    tier: &crate::area_stream::PropChunkTier,
    out: &mut Vec<(Entity, String)>,
) {
    for (chunk_key, entities) in &tier.loaded {
        let Some(blueprints) = tier.chunks.get(chunk_key) else {
            continue;
        };
        for (&entity, bp) in entities.iter().zip(blueprints.iter()) {
            if let Some(name) = &bp.material_name {
                out.push((entity, name.clone()));
            }
        }
    }
}

fn requeue_live_area_npcs(world: &mut World, install: &std::sync::Arc<tor_vfs::Install>) {
    let Some(area_id) = world
        .get_resource::<viewer::AreaPlay>()
        .map(|a| a.id.clone())
    else {
        return;
    };

    let mut dressed: Vec<(Entity, String)> = Vec::new();
    {
        let mut query = world
            .query_filtered::<(Entity, &viewer_bodies::NpcSpawner), With<viewer_bodies::AreaNpc>>();
        for (entity, spawner) in query.iter(world) {
            dressed.push((entity, spawner.0.clone()));
        }
    }
    if dressed.is_empty() {
        return;
    }

    let Ok(all_spawners) = swtor_world::spawners::area_spawners(install, &area_id) else {
        return;
    };

    let names: HashSet<String> = dressed.iter().map(|(_, name)| name.clone()).collect();
    for (entity, _) in dressed {
        if let Ok(entity_mut) = world.get_entity_mut(entity) {
            entity_mut.despawn();
        }
    }

    let mut requeued: Vec<viewer::model::Spawner> = all_spawners
        .into_iter()
        .filter(|s| names.contains(&s.name))
        .collect();
    if requeued.is_empty() {
        return;
    }

    if let Some(mut pending) = world.get_resource_mut::<crate::area_stream::PendingAreaNpcs>() {
        let existing_keys: HashSet<String> = pending
            .pending
            .iter()
            .map(crate::area_stream::spawner_look_key)
            .collect();
        requeued.retain(|s| !existing_keys.contains(&crate::area_stream::spawner_look_key(s)));
        pending.pending.extend(requeued);
        return;
    }

    let catalog = world
        .get_resource::<viewer::SharedCatalog>()
        .map(|c| c.0.clone());
    let (sets, clip_names) = world
        .get_resource::<viewer_bodies::TestBodyBuilder>()
        .map(|b| (b.sets.clone(), b.clip_names.clone()))
        .unwrap_or_default();

    if let Some(catalog) = catalog {
        world.insert_resource(crate::area_stream::PendingAreaNpcs {
            install: install.clone(),
            catalog,
            pending: requeued,
            stream_radius: crate::area_stream::npc_stream_radius(),
            looks_enabled: true,
            sets,
            shared_clip_names: clip_names.clone().map(std::sync::Arc::new),
            clip_names,
            placed_looks: Vec::new(),
            look_library: viewer::materials::Library::default(),
            mesh_cache: viewer_bodies::OutfitMeshCache::default(),
            reading: Default::default(),
            read: Default::default(),
            prepared: Default::default(),
            first: Default::default(),
            arrival: Default::default(),
        });
    }
}
