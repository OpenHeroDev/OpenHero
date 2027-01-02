//! Runtime addon catalog, restart-required tracking, and live model/texture
//! hot-reload pipeline.
//!
//! Bridges `tor_vfs::Install` with the docked Addon Manager UI and every
//! runtime asset cache (`AreaMaterials`, `PendingAreaNpcs`, `TestBodyBuilder`,
//! `CreatorScreen`, `FxTextureCache`, `PropChunks`, `worn_look`, and
//! `area_switch`).

use std::collections::{HashMap, HashSet};

use bevy::prelude::*;
use bevy::tasks::{AsyncComputeTaskPool, Task, block_on, poll_once};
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
    pub node_override_count: usize,
    pub wem_override_count: usize,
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

/// Snapshot of one queued toggle request's metadata captured on the main thread
/// before the disk scan runs on [`AsyncComputeTaskPool`].
struct ToggleJob {
    id: String,
    name: String,
    enabled: bool,
    requires_restart: bool,
    live_reloadable: bool,
    boot_on: bool,
}

/// Result produced by the background addon toggle/rescan task.
struct AddonTaskResult {
    combined_diff: tor_vfs::ReloadDiff,
    outcomes: Vec<AddonToggleOutcome>,
    banner: Option<AddonBanner>,
}

/// In-flight background fetch of area spawners for a character addon reload.
struct PendingNpcReload {
    area_id: String,
    area_gen: u32,
    /// `Some(hashes)` when only NPCs referencing those hashes should respawn;
    /// `None` when indirect texture/shader/skeleton changes require respawning all.
    changed_hashes: Option<HashSet<u64>>,
    task: Task<Option<Vec<viewer::model::Spawner>>>,
}

/// Internal runtime state tracking the boot-time enabled state of every
/// restart-required addon and any in-flight background reload tasks.
#[derive(Resource, Default)]
struct AddonRuntimeState {
    initialized: bool,
    boot_restart_state: HashMap<String, bool>,
    queued_toggles: Vec<AddonToggleRequest>,
    queued_rescan: bool,
    pending_task: Option<Task<AddonTaskResult>>,
    pending_npc_reload: Option<PendingNpcReload>,
    pending_area_reload: bool,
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
        node_override_count: pkg.node_override_count,
        wem_override_count: pkg.wem_override_count,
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

    let mut entries = install.visit_packages(|enabled, disabled| {
        let mut out = Vec::with_capacity(enabled.len() + disabled.len());
        for pkg in enabled {
            out.push(build_addon_view(
                pkg,
                true,
                &state.boot_restart_state,
                &notices,
            ));
        }
        for pkg in disabled {
            out.push(build_addon_view(
                pkg,
                false,
                &state.boot_restart_state,
                &notices,
            ));
        }
        out
    });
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

/// The addons `install` has on and off, for a window outside the game.
#[cfg(feature = "flash_hud")]
pub(crate) fn catalog_of(install: &tor_vfs::Install) -> AddonCatalog {
    let mut catalog = AddonCatalog::default();
    rebuild_catalog(install, &AddonRuntimeState::default(), &mut catalog);
    catalog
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
    install.0.visit_packages(|enabled, disabled| {
        for pkg in enabled {
            if pkg.requires_restart {
                state.boot_restart_state.insert(pkg.id().to_string(), true);
            }
        }
        for pkg in disabled {
            if pkg.requires_restart {
                state.boot_restart_state.insert(pkg.id().to_string(), false);
            }
        }
    });
    state.initialized = true;
    rebuild_catalog(&install.0, &state, &mut catalog);
}

fn process_addon_requests(world: &mut World) {
    let Some(install) = world
        .get_resource::<viewer::SharedInstall>()
        .map(|s| s.0.clone())
    else {
        return;
    };

    // 1. Poll any in-flight background area-spawner fetch for character reloads.
    let finished_npc_reload = world
        .get_resource_mut::<AddonRuntimeState>()
        .and_then(|mut st| {
            let pending = st.pending_npc_reload.as_mut()?;
            let spawners = block_on(poll_once(&mut pending.task))?;
            let finished = st.pending_npc_reload.take()?;
            Some((finished.area_id, finished.area_gen, finished.changed_hashes, spawners))
        });
    if let Some((area_id, area_gen, changed_hashes, Some(all_spawners))) = finished_npc_reload {
        let same_area = world
            .get_resource::<viewer::AreaPlay>()
            .is_some_and(|a| a.id == area_id);
        let same_gen = world
            .get_resource::<crate::area_switch::AreaGeneration>()
            .map_or(0, |g| g.0)
            == area_gen;
        if same_area && same_gen && !is_cutscene_or_loading(world) {
            finish_requeue_live_area_npcs(world, &install, all_spawners, changed_hashes.as_ref());
        }
    }

    // 1b. Flush any area reload that was deferred while in a cutscene or loading screen.
    if !is_cutscene_or_loading(world)
        && world
            .get_resource::<AddonRuntimeState>()
            .is_some_and(|st| st.pending_area_reload)
    {
        if let Some(mut st) = world.get_resource_mut::<AddonRuntimeState>() {
            st.pending_area_reload = false;
        }
        if let Some(area_id) = world
            .get_resource::<viewer::AreaPlay>()
            .map(|a| a.id.clone())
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

    // 2. Drain any newly arrived UI toggle/rescan messages into the queue.
    let new_toggles: Vec<AddonToggleRequest> = world
        .get_resource_mut::<Messages<AddonToggleRequest>>()
        .map(|mut msgs| msgs.drain().collect())
        .unwrap_or_default();
    let new_rescan = world
        .get_resource_mut::<Messages<AddonRescanRequest>>()
        .is_some_and(|mut msgs| msgs.drain().next().is_some());
    if (!new_toggles.is_empty() || new_rescan)
        && let Some(mut st) = world.get_resource_mut::<AddonRuntimeState>()
    {
        st.queued_toggles.extend(new_toggles);
        st.queued_rescan |= new_rescan;
    }

    // 3. Poll any in-flight background toggle/rescan task.
    let completed = world
        .get_resource_mut::<AddonRuntimeState>()
        .and_then(|mut st| {
            let task = st.pending_task.as_mut()?;
            let result = block_on(poll_once(task))?;
            st.pending_task = None;
            Some(result)
        });
    if let Some(mut result) = completed {
        world.resource_scope(|world, state: Mut<AddonRuntimeState>| {
            if let Some(mut catalog) = world.get_resource_mut::<AddonCatalog>() {
                rebuild_catalog(&install, &state, &mut catalog);
                if let Some(b) = result.banner.take() {
                    catalog.last_banner = Some(b);
                }
            }
        });
        if !result.outcomes.is_empty()
            && let Some(mut writer) = world.get_resource_mut::<Messages<AddonToggleOutcome>>()
        {
            for outcome in result.outcomes {
                writer.write(outcome);
            }
        }
        if !result.combined_diff.is_empty() {
            apply_reload_diff(world, &install, &result.combined_diff);
        }
    }

    // 4. If idle and queued work exists, dispatch it off the main Update thread.
    let to_dispatch = world
        .get_resource_mut::<AddonRuntimeState>()
        .and_then(|mut st| {
            if st.pending_task.is_some() || (st.queued_toggles.is_empty() && !st.queued_rescan) {
                return None;
            }
            let toggles = std::mem::take(&mut st.queued_toggles);
            let rescan = std::mem::take(&mut st.queued_rescan);
            Some((toggles, rescan))
        });

    if let Some((toggle_requests, rescan_requested)) = to_dispatch {
        let jobs: Vec<ToggleJob> = toggle_requests
            .into_iter()
            .map(|req| {
                let existing = world
                    .get_resource::<AddonCatalog>()
                    .and_then(|c| c.entries.iter().find(|e| e.id == req.id).cloned());
                let name = existing
                    .as_ref()
                    .map(|e| e.name.clone())
                    .unwrap_or_else(|| req.id.clone());
                let requires_restart = existing.as_ref().is_some_and(|e| e.requires_restart);
                let live_reloadable = existing.as_ref().is_some_and(|e| e.live_reloadable);
                let boot_on = world
                    .get_resource::<AddonRuntimeState>()
                    .and_then(|st| st.boot_restart_state.get(&req.id).copied())
                    .unwrap_or(false);
                ToggleJob {
                    id: req.id,
                    name,
                    enabled: req.enabled,
                    requires_restart,
                    live_reloadable,
                    boot_on,
                }
            })
            .collect();

        let install_bg = install.clone();
        let task = AsyncComputeTaskPool::get().spawn(async move {
            let mut combined_diff = tor_vfs::ReloadDiff::default();
            let mut outcomes: Vec<AddonToggleOutcome> = Vec::new();
            let mut banner: Option<AddonBanner> = None;

            for job in jobs {
                let res = if job.requires_restart {
                    install_bg
                        .set_addon_on_restart(&job.id, job.enabled)
                        .map(|()| tor_vfs::ReloadDiff::default())
                } else {
                    install_bg.set_addon_on(&job.id, job.enabled)
                };
                match res {
                    Ok(diff) => {
                        if job.requires_restart || !job.live_reloadable {
                            let pending = job.enabled != job.boot_on;
                            let text = if !pending {
                                format!(
                                    "{} is back to the state it started in, so no restart is needed for it.",
                                    job.name
                                )
                            } else if job.enabled {
                                format!(
                                    "{} is enabled and will take effect after you restart the game.",
                                    job.name
                                )
                            } else {
                                format!(
                                    "{} is disabled and will finish unloading after you restart the game.",
                                    job.name
                                )
                            };
                            banner = Some(AddonBanner {
                                text,
                                is_warning: pending,
                            });
                            outcomes.push(AddonToggleOutcome {
                                id: job.id,
                                name: job.name,
                                enabled: job.enabled,
                                applied_live: false,
                                restart_required: pending,
                                error: None,
                            });
                        } else {
                            let will_reload_area = diff.affects_world_models || diff.affects_world_area;
                            merge_diff(&mut combined_diff, &diff);
                            let text = match (job.enabled, will_reload_area) {
                                (true, true) => format!(
                                    "{} is enabled, and the current area is reloading to apply its model changes.",
                                    job.name
                                ),
                                (false, true) => format!(
                                    "{} is disabled, and the current area is reloading to restore the original models.",
                                    job.name
                                ),
                                (true, false) => format!(
                                    "{} is enabled and its model and texture changes are now active.",
                                    job.name
                                ),
                                (false, false) => format!(
                                    "{} is disabled and the original models and textures have been restored.",
                                    job.name
                                ),
                            };
                            banner = Some(AddonBanner {
                                text,
                                is_warning: false,
                            });
                            outcomes.push(AddonToggleOutcome {
                                id: job.id,
                                name: job.name,
                                enabled: job.enabled,
                                applied_live: true,
                                restart_required: false,
                                error: None,
                            });
                        }
                    }
                    Err(err) => {
                        banner = Some(AddonBanner {
                            text: format!("Could not save the setting for {}: {err}.", job.name),
                            is_warning: true,
                        });
                        outcomes.push(AddonToggleOutcome {
                            id: job.id,
                            name: job.name,
                            enabled: job.enabled,
                            applied_live: false,
                            restart_required: job.requires_restart,
                            error: Some(err.to_string()),
                        });
                    }
                }
            }

            if rescan_requested {
                let diff = install_bg.rescan_overrides();
                let had_changes = !diff.is_empty();
                merge_diff(&mut combined_diff, &diff);
                let (enabled_count, disabled_count) = install_bg.package_counts();
                let count = enabled_count + disabled_count;
                banner = Some(AddonBanner {
                    text: if had_changes {
                        format!(
                            "Rescanned addons ({count} found) and reloaded the changed models and textures."
                        )
                    } else {
                        format!(
                            "Rescanned addons ({count} found). No live model or texture files changed."
                        )
                    },
                    is_warning: false,
                });
            }

            AddonTaskResult {
                combined_diff,
                outcomes,
                banner,
            }
        });

        if let Some(mut st) = world.get_resource_mut::<AddonRuntimeState>() {
            st.pending_task = Some(task);
        }
    }
}

fn merge_diff(target: &mut tor_vfs::ReloadDiff, other: &tor_vfs::ReloadDiff) {
    for &h in &other.changed_hashes {
        if !target.changed_hashes.contains(&h) {
            target.changed_hashes.push(h);
        }
    }
    for node in &other.changed_nodes {
        if !target.changed_nodes.contains(node) {
            target.changed_nodes.push(node.clone());
        }
    }
    for &wem in &other.changed_wems {
        if !target.changed_wems.contains(&wem) {
            target.changed_wems.push(wem);
        }
    }
    target.affects_characters |= other.affects_characters;
    target.affects_world_textures |= other.affects_world_textures;
    target.affects_world_models |= other.affects_world_models;
    target.affects_fx |= other.affects_fx;
    target.affects_audio |= other.affects_audio;
    target.affects_nodes |= other.affects_nodes;
    target.affects_world_area |= other.affects_world_area;
    target.affects_ui |= other.affects_ui;
}

/// Executes the full runtime cache invalidation and live rebuild chain for a
/// non-empty [`tor_vfs::ReloadDiff`].
fn apply_reload_diff(
    world: &mut World,
    install: &std::sync::Arc<tor_vfs::Install>,
    diff: &tor_vfs::ReloadDiff,
) {
    info!(
        "addon hot-reload: {} changed hash(es), {} node(s), {} wem(s) (characters={}, world_textures={}, world_models={}, fx={}, audio={}, nodes={}, world_area={}, ui={})",
        diff.changed_hashes.len(),
        diff.changed_nodes.len(),
        diff.changed_wems.len(),
        diff.affects_characters,
        diff.affects_world_textures,
        diff.affects_world_models,
        diff.affects_fx,
        diff.affects_audio,
        diff.affects_nodes,
        diff.affects_world_area,
        diff.affects_ui,
    );

    let affects_world = diff.affects_world_textures || diff.affects_world_models;
    let affects_characters = diff.affects_characters;

    // 1. Bump AreaGeneration so NpcRoomMaterialCache clears its cached handles
    //    when world or character visuals changed. Keep any in-flight
    //    PendingNpcReload for the current area synchronized with the new gen.
    if (affects_world || affects_characters)
        && let Some(mut area_gen) =
            world.get_resource_mut::<crate::area_switch::AreaGeneration>()
    {
        area_gen.0 = area_gen.0.wrapping_add(1);
        let new_gen = area_gen.0;
        let current_area = world
            .get_resource::<viewer::AreaPlay>()
            .map(|a| a.id.clone());
        if let Some(current_area) = current_area
            && let Some(mut st) = world.get_resource_mut::<AddonRuntimeState>()
            && let Some(pending) = st.pending_npc_reload.as_mut()
            && pending.area_id == current_area
        {
            pending.area_gen = new_gen;
        }
    }

    // 2. Gate each subsystem's cache clear on its matching diff.affects_* flag.
    if diff.affects_nodes
        && let Some(catalog) = world.get_resource::<viewer::SharedCatalog>()
    {
        catalog.0.clear_caches();
    }
    if affects_world
        && let Some(mut area_mats) = world.get_resource_mut::<viewer::AreaMaterials>()
    {
        area_mats.library.clear_all();
        area_mats.decoding.clear();
        area_mats.decoded.clear();
        area_mats.reported = 0;
    }
    if affects_characters {
        if let Some(mut pending_npcs) =
            world.get_resource_mut::<crate::area_stream::PendingAreaNpcs>()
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
    }

    // 3. Weapon effects, and VFX textures and models.
    if diff.affects_fx {
        viewer_bodies::fx::forget_weapon_fx();
        if let Some(mut fx_cache) = world.get_resource_mut::<viewer_fx::fx::FxTextureCache>() {
            fx_cache.clear_for_reload();
        }
    }

    // 3b. Audio banks and decoded WEM caches.
    if diff.affects_audio {
        if let Some(sfx_banks) = world.get_resource::<viewer_music::sfx::SfxBanks>() {
            sfx_banks.clear_media_cache();
        }
        if let Some(mut ability_sounds) =
            world.get_resource_mut::<viewer_music::sfx::AbilitySounds>()
        {
            ability_sounds.clear_all();
        }
        if let Some(mut music_player) = world.get_resource_mut::<viewer_music::MusicPlayer>() {
            music_player.clear_cache();
        }
        swtor_world::music::clear_music_media_cache();
    }

    if diff.affects_ui {
        info!(
            "addon hot-reload: UI and string-table (.swf/.gfx/.stb) changes take effect after restarting the game"
        );
    }

    let busy = is_cutscene_or_loading(world);

    // 4. World `.gr2` model or area changes: reload the current area preserving
    //    the player's world position and facing. Trigger player redress first if
    //    character assets also changed.
    if diff.affects_world_models || diff.affects_world_area {
        if diff.affects_characters {
            #[cfg(feature = "flash_hud")]
            crate::flash::worn_look::request_redress();
        }
        if let Some(area_id) = world
            .get_resource::<viewer::AreaPlay>()
            .map(|a| a.id.clone())
        {
            if !busy {
                if let Some(mut st) = world.get_resource_mut::<AddonRuntimeState>() {
                    st.pending_area_reload = false;
                }
                let spawn = current_player_spawn(world);
                crate::area_switch::switch_area(
                    world,
                    crate::area_stream::AreaChoice { id: area_id, spawn },
                    None,
                );
                return;
            }
            if let Some(mut st) = world.get_resource_mut::<AddonRuntimeState>() {
                st.pending_area_reload = true;
            }
        }
    }

    // 5. Character & NPC models/textures.
    if affects_characters {
        let changed_set: HashSet<u64> = diff.changed_hashes.iter().copied().collect();
        // When every changed hash is a direct non-skeleton `.gr2`, we can evict
        // only matching outfit meshes and respawn only NPCs whose look
        // references a changed hash. `.mat` / `.dds` / shader / skeleton /
        // unnamed / GOM node changes fall back to respawning all live NPCs
        // because GR2-embedded material paths and node overrides are not
        // tracked in NpcAssetHashes.
        let direct_only = !diff.affects_nodes
            && !changed_set.is_empty()
            && changed_set.iter().all(|&h| {
                install.name(h).is_some_and(|name| {
                    let lower = name.to_ascii_lowercase();
                    lower.ends_with(".gr2")
                        && !lower.contains("/skeletons/")
                        && !lower.ends_with("_skeleton.gr2")
                })
            });
        let any_mesh_or_cloth = changed_set.iter().any(|&h| match install.name(h) {
            None => true,
            Some(name) => {
                let lower = name.to_ascii_lowercase();
                lower.ends_with(".gr2") || lower.ends_with(".clo")
            }
        });
        if let Some(mut pending_npcs) =
            world.get_resource_mut::<crate::area_stream::PendingAreaNpcs>()
        {
            if direct_only {
                pending_npcs.mesh_cache.evict_hashes(&changed_set);
            } else if any_mesh_or_cloth {
                pending_npcs.mesh_cache.clear();
            }
            pending_npcs.reading.clear();
            pending_npcs.read.clear();
            pending_npcs.prepared.clear();
            if !direct_only {
                pending_npcs.placed_looks.clear();
            }
        }
        #[cfg(feature = "flash_hud")]
        crate::flash::worn_look::request_redress();

        if !busy {
            queue_live_area_npcs_reload(
                world,
                install,
                if direct_only { Some(changed_set) } else { None },
            );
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
            && !busy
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

fn is_cutscene_or_loading(world: &World) -> bool {
    let in_cutscene = world
        .get_resource::<viewer::CutsceneState>()
        .is_some_and(|c| c.active);
    let loading = world.contains_resource::<crate::area_stream::AreaLoad>()
        || world.contains_resource::<crate::area_stream::PendingAreaBuild>()
        || world.contains_resource::<crate::area_stream::RevealArea>();
    in_cutscene || loading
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

fn queue_live_area_npcs_reload(
    world: &mut World,
    install: &std::sync::Arc<tor_vfs::Install>,
    changed_hashes: Option<HashSet<u64>>,
) {
    let Some(area_id) = world
        .get_resource::<viewer::AreaPlay>()
        .map(|a| a.id.clone())
    else {
        return;
    };

    let has_matching_npcs = {
        let mut query = world.query_filtered::<(
            &viewer_bodies::NpcSpawner,
            Option<&viewer_bodies::NpcAssetHashes>,
        ), With<viewer_bodies::AreaNpc>>();
        query.iter(world).any(|(_, hashes)| match (&changed_hashes, hashes) {
            (Some(changed), Some(npc_hashes)) => {
                npc_hashes.0.iter().any(|h| changed.contains(h))
            }
            _ => true,
        })
    };
    if !has_matching_npcs {
        return;
    }

    let area_gen = world
        .get_resource::<crate::area_switch::AreaGeneration>()
        .map_or(0, |g| g.0);
    if let Some(mut st) = world.get_resource_mut::<AddonRuntimeState>()
        && let Some(existing) = st.pending_npc_reload.as_mut()
        && existing.area_id == area_id
    {
        existing.area_gen = area_gen;
        existing.changed_hashes = match (existing.changed_hashes.take(), changed_hashes) {
            (Some(mut a), Some(b)) => {
                a.extend(b);
                Some(a)
            }
            _ => None,
        };
        return;
    }
    let install_bg = install.clone();
    let area_id_bg = area_id.clone();
    let task = AsyncComputeTaskPool::get().spawn(async move {
        swtor_world::spawners::area_spawners(&install_bg, &area_id_bg).ok()
    });
    if let Some(mut st) = world.get_resource_mut::<AddonRuntimeState>() {
        st.pending_npc_reload = Some(PendingNpcReload {
            area_id,
            area_gen,
            changed_hashes,
            task,
        });
    }
}

fn finish_requeue_live_area_npcs(
    world: &mut World,
    install: &std::sync::Arc<tor_vfs::Install>,
    all_spawners: Vec<viewer::model::Spawner>,
    changed_hashes: Option<&HashSet<u64>>,
) {
    let mut dressed: Vec<(Entity, String)> = Vec::new();
    {
        let mut query = world.query_filtered::<(
            Entity,
            &viewer_bodies::NpcSpawner,
            Option<&viewer_bodies::NpcAssetHashes>,
        ), With<viewer_bodies::AreaNpc>>();
        for (entity, spawner, hashes) in query.iter(world) {
            let affected = match (changed_hashes, hashes) {
                (Some(changed), Some(npc_hashes)) => {
                    npc_hashes.0.iter().any(|h| changed.contains(h))
                }
                _ => true,
            };
            if affected {
                dressed.push((entity, spawner.0.clone()));
            }
        }
    }
    if dressed.is_empty() {
        return;
    }

    let names: HashSet<String> = dressed.iter().map(|(_, name)| name.clone()).collect();
    for (entity, _) in dressed {
        if let Ok(entity_mut) = world.get_entity_mut(entity) {
            entity_mut.despawn();
        }
    }

    let mut requeued: Vec<viewer::model::Spawner> = all_spawners
        .into_iter()
        .filter(|s| names.contains(&s.name) || names.contains(&s.fqn))
        .collect();
    if requeued.is_empty() {
        return;
    }

    if let Some(mut pending) = world.get_resource_mut::<crate::area_stream::PendingAreaNpcs>() {
        let requeued_names: HashSet<&str> = requeued.iter().map(|s| s.name.as_str()).collect();
        pending
            .placed_looks
            .retain(|(_, _, name)| !requeued_names.contains(name.as_str()));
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
