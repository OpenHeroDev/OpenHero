//! Area-loading background prefetch workers (spawner walks, NPC look
//! pre-fetches, and area geometry/terrain/stage builds).

use super::*;

/// Each of an area's spawners' conversation (as `area_spawners_from` lists
/// them), looked up on a worker during the loading screen: the walk took
/// seconds of `show_area`'s frame.
#[derive(Resource)]
pub struct SpawnerWalk {
    pub area_id: String,
    pub conversations: Vec<Option<String>>,
    /// Each spawner's on-screen NPC name, in the same order.
    pub screen_names: Vec<Option<String>>,
    /// Each spawner's vendor packages (`npcVendorPackages`), in the same order.
    pub vendor_packages: Vec<Vec<String>>,
    /// Whether each spawner offers equipment repair (`npcVendorRepair`), in the same order.
    pub vendor_repair: Vec<bool>,
    /// The spawners and encounters that are not there from the start
    /// ([`crate::area_stream::dormant`]).
    pub dormant: Vec<crate::area_stream::dormant::WaitingGroup>,
    /// The creature spawners' heads, resolved on the worker too.
    pub heads: std::sync::Arc<viewer::appearance::Heads>,
    /// The music bank and the area's zone music (by the area's name), read
    /// on the worker too; the build takes them.
    pub music: std::sync::Mutex<Option<PrefetchedMusic>>,
}

/// The music bank and an area's zone music, read on a worker.
pub struct PrefetchedMusic {
    pub area_name: String,
    pub bank: Result<swtor_world::music::MusicBank, String>,
    pub zone: Option<swtor_world::music::ZoneMusic>,
}

/// The on-screen names of the NPCs `spawners` place, in order: each string
/// table they use read once.
pub fn screen_names(
    catalog: &swtor_world::catalog::PrototypeCatalog,
    install: &tor_vfs::Install,
    spawners: &[viewer::model::Spawner],
) -> Vec<Option<String>> {
    let refs: Vec<Option<(String, u64)>> = spawners
        .iter()
        .map(|s| catalog.screen_name_ref_for_spawner(install, s))
        .collect();
    let lang = viewer_talk::active_lang();
    let mut names = vec![None; refs.len()];
    let mut by_table: std::collections::HashMap<&str, Vec<(usize, u64)>> =
        std::collections::HashMap::new();
    for (at, r) in refs.iter().enumerate() {
        if let Some((table, id)) = r {
            by_table.entry(table.as_str()).or_default().push((at, *id));
        }
    }
    for (table, wanted) in by_table {
        let t = table.strip_prefix("str.").unwrap_or(table);
        let Some(Ok(bytes)) = install.read(&fmt_swtor::stb::path(&lang, t)) else {
            continue;
        };
        // Every look-up goes through all lines that were read. So only the
        // lines of these names are read, and not the whole table.
        let mut strings: Vec<u64> = wanted.iter().map(|(_, id)| id >> 32).collect();
        strings.sort_unstable();
        let is_wanted = |id: u64| strings.binary_search(&(id >> 32)).is_ok();
        let Ok(entries) = fmt_swtor::stb::read_where(&bytes, is_wanted) else {
            continue;
        };
        for (at, id) in wanted {
            names[at] = fmt_swtor::stb::lookup(&entries, id)
                .first()
                .map(|e| e.text.to_string())
                .filter(|t| !t.trim().is_empty());
        }
    }
    names
}

/// Reads vendor package names and repair capability for a single spawner from its
/// spawned NPC or placeable record.
pub fn spawner_vendor_info(
    catalog: &swtor_world::catalog::PrototypeCatalog,
    install: &tor_vfs::Install,
    spawner: &viewer::model::Spawner,
) -> (Vec<String>, bool) {
    use swtor_world::catalog::PrototypeSource;
    if let Ok(records) = catalog.spawned_records(install, spawner) {
        for (_, fields) in records {
            let npc = fmt_swtor::gom::known::Npc::from_fields(&fields);
            if !npc.vendor_packages.is_empty() || npc.vendor_repair {
                return (npc.vendor_packages, npc.vendor_repair);
            }
        }
    }
    if spawner.kind == viewer::model::SpawnerKind::Placeable {
        let source = swtor_world::catalog::InstallSource { catalog, install };
        if let Ok(spawner_fields) = swtor_world::catalog::spawner_fields_from(&source, spawner)
            && let Some(rows_val) =
                swtor_world::catalog::field(&spawner_fields, swtor_world::catalog::SPAWNER_ROWS)
        {
            for row in swtor_world::catalog::rows(rows_val) {
                let Some(record_name) =
                    swtor_world::catalog::object_field(row, swtor_world::catalog::SPAWNED_FQN)
                        .and_then(swtor_world::catalog::as_text)
                        .filter(|name| name.starts_with("npc."))
                else {
                    continue;
                };
                let record_id =
                    swtor_world::catalog::object_field(row, swtor_world::catalog::SPAWNED_ID)
                        .and_then(swtor_world::catalog::as_id);
                let fields = match record_id {
                    Some(id) if id != 0 => source
                        .fields_by_id(id)
                        .or_else(|_| source.fields_by_name(record_name)),
                    _ => source.fields_by_name(record_name),
                };
                if let Ok(fields) = fields {
                    let npc = fmt_swtor::gom::known::Npc::from_fields(&fields);
                    if !npc.vendor_packages.is_empty() || npc.vendor_repair {
                        return (npc.vendor_packages, npc.vendor_repair);
                    }
                }
            }
        }
    }
    (Vec::new(), false)
}

/// Writes what the next start of the game needs to the cache folder (see
/// [`swtor_world::catalog::PrototypeCatalog::keep_for_next_start`]). Call it
/// whenever a loading screen goes. Only the first call does something, because
/// the start of the game is over then.
///
/// When the list of records came from the cache folder, this start has not read
/// the archives' buckets. The loading of a planet needs records from nearly all
/// of them. So they are read from the drive here, while the player chooses a
/// character.
pub fn keep_records_for_next_start(world: &mut bevy::ecs::world::World) {
    static STARTED: std::sync::Once = std::sync::Once::new();
    let (Some(catalog), Some(install)) = (
        world.get_resource::<viewer::SharedCatalog>(),
        world.get_resource::<viewer::SharedInstall>(),
    ) else {
        return;
    };
    STARTED.call_once(|| {
        let (catalog, install) = (catalog.0.clone(), install.0.clone());
        // A thread of its own, because it waits for the drive for seconds.
        std::thread::spawn(move || {
            tor_vfs::priority::background();
            let started = std::time::Instant::now();
            if let Err(error) = catalog.keep_for_next_start(&install) {
                warn!("the list of the game's records was not written: {error}");
            }
            let kept_ms = started.elapsed().as_secs_f64() * 1000.0;
            if catalog.from_cache_folder() {
                install.read_ahead(catalog.buckets());
            }
            info!(
                "perf: records kept for the next start in {kept_ms:.0} ms, and the archives' \
                 buckets read ahead in {:.0} ms",
                started.elapsed().as_secs_f64() * 1000.0 - kept_ms
            );
        });
    });
}

#[derive(Resource)]
pub struct SpawnerWalkBuild(pub bevy::tasks::Task<SpawnerWalk>);

/// The workers that make an area's models and look its spawners up.
struct Workers {
    parsed: std::sync::Arc<swtor_world::areas::ParsedArea>,
    /// Without what the player walks on, which [`add_walk`] makes.
    geometry: bevy::tasks::Task<AreaGeometry>,
    walk: bevy::tasks::Task<SpawnerWalk>,
    /// Held until the models are made or given up.
    making: std::sync::Weak<()>,
}

impl Workers {
    fn start(
        parsed: std::sync::Arc<swtor_world::areas::ParsedArea>,
        catalog: std::sync::Arc<swtor_world::catalog::PrototypeCatalog>,
        install: std::sync::Arc<tor_vfs::Install>,
    ) -> Self {
        let records = std::sync::Arc::new(std::sync::OnceLock::new());
        let held = std::sync::Arc::new(());
        let making = std::sync::Arc::downgrade(&held);
        let geometry = {
            let (parsed, catalog, install) = (parsed.clone(), catalog.clone(), install.clone());
            let records = records.clone();
            viewer::loaders::pool().spawn(async move {
                let _held = held;
                build_area_geometry(&parsed, &catalog, &install, &records)
            })
        };
        let walked = parsed.clone();
        let walk = viewer::loaders::pool()
            .spawn(async move { walk_spawners(&walked, &catalog, &install, &records) });
        Self {
            parsed,
            geometry,
            walk,
            making,
        }
    }
}

/// The workers of a loading that began as soon as the area was read. Its
/// start-up work takes them over, which waits for the abilities too. This is
/// empty while the area is being read.
#[derive(Resource, Clone, Default)]
pub struct WorkersAhead(std::sync::Arc<std::sync::Mutex<Option<Workers>>>);

impl WorkersAhead {
    fn held(&self) -> std::sync::MutexGuard<'_, Option<Workers>> {
        self.0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    pub fn start(
        &self,
        parsed: std::sync::Arc<swtor_world::areas::ParsedArea>,
        catalog: std::sync::Arc<swtor_world::catalog::PrototypeCatalog>,
        install: std::sync::Arc<tor_vfs::Install>,
    ) {
        *self.held() = Some(Workers::start(parsed, catalog, install));
    }

    /// The area that the workers began with.
    #[cfg(test)]
    pub fn area(&self) -> Option<std::sync::Arc<swtor_world::areas::ParsedArea>> {
        self.held().as_ref().map(|workers| workers.parsed.clone())
    }
}

/// Looks up what `show_area` has to know of each spawner.
fn walk_spawners(
    parsed: &swtor_world::areas::ParsedArea,
    catalog: &swtor_world::catalog::PrototypeCatalog,
    install: &tor_vfs::Install,
    records: &std::sync::OnceLock<()>,
) -> SpawnerWalk {
    let started = std::time::Instant::now();
    let spawners = swtor_world::spawners::area_spawners_from(parsed).1;
    read_records_once(records, catalog, install, &spawners);
    let records_ms = started.elapsed().as_secs_f64() * 1000.0;
    let conversations = spawners
        .iter()
        .map(|s| catalog.conversation_spec_for_spawner(install, s).ok())
        .collect();
    let screen_names = screen_names(catalog, install, &spawners);
    let mut vendor_packages = Vec::with_capacity(spawners.len());
    let mut vendor_repair = Vec::with_capacity(spawners.len());
    for s in &spawners {
        let (pkgs, repair) = spawner_vendor_info(catalog, install, s);
        vendor_packages.push(pkgs);
        vendor_repair.push(repair);
    }
    let dormant =
        crate::area_stream::dormant::dormant_spawners(parsed, catalog, install, &spawners);
    let head_index = viewer::appearance::head_index(install);
    let heads = std::sync::Arc::new(viewer::appearance::creature_heads(
        install,
        catalog,
        head_index.as_ref().ok(),
        &spawners,
    ));
    info!(
        "perf: spawner walk ({} spawners) took {:.0} ms on a worker (records {records_ms:.0} ms)",
        spawners.len(),
        started.elapsed().as_secs_f64() * 1000.0
    );
    // The bank is read and the zone's music found here (~35 ms of the
    // arrival's frame otherwise).
    let music = viewer_music::music_enabled().then(|| {
        let area_name = parsed.area.name.clone();
        let bank = swtor_world::music::MusicBank::load(install);
        let zone = bank.as_ref().ok().and_then(|bank| {
            swtor_world::music::zone_music_for_area(install, catalog, &area_name, bank)
        });
        PrefetchedMusic {
            area_name,
            bank,
            zone,
        }
    });
    SpawnerWalk {
        area_id: parsed.area_id.clone(),
        conversations,
        screen_names,
        vendor_packages,
        vendor_repair,
        dormant,
        heads,
        music: std::sync::Mutex::new(music),
    }
}

pub fn start_spawner_walk(
    mut commands: Commands,
    parsed: Option<Res<ParsedAreaCache>>,
    catalog: Option<Res<viewer::SharedCatalog>>,
    install: Option<Res<viewer::SharedInstall>>,
    area_play: Option<Res<AreaPlay>>,
    area_lighting: Option<Res<AreaLighting>>,
    ahead: Option<Res<WorkersAhead>>,
) {
    let ahead = ahead.and_then(|ahead| ahead.held().take());
    commands.remove_resource::<WorkersAhead>();
    let (Some(parsed), Some(catalog), Some(install)) = (parsed, catalog, install) else {
        return;
    };
    let sky: Vec<String> = area_lighting
        .as_deref()
        .map(|l| l.sky_anchors.keys().cloned().collect())
        .unwrap_or_default();
    let (parsed, catalog, install) = (parsed.0.clone(), catalog.0.clone(), install.0.clone());
    let Workers {
        geometry,
        walk,
        making: models,
        ..
    } = ahead
        .filter(|ahead| std::sync::Arc::ptr_eq(&ahead.parsed, &parsed))
        .unwrap_or_else(|| Workers::start(parsed.clone(), catalog.clone(), install.clone()));
    let files = install.clone();
    let geometry = viewer::loaders::pool().spawn(async move {
        let mut geometry = geometry.await;
        add_walk(&mut geometry, &files, sky);
        geometry
    });
    commands.insert_resource(AreaGeometryBuild(geometry));
    commands.insert_resource(SpawnerWalkBuild(walk));
    // The looks of the NPCs by the arrival point, and their materials, beside
    // the models. They come last, because they may wait for memory, and a small
    // machine has only two threads for all three.
    if let Some(arrival) = area_play
        .as_deref()
        .and_then(|play| {
            play.area
                .arrival()
                .and_then(|p| p.points.first())
                .map(|p| p.position)
        })
        .filter(|_| std::env::var("OPENHERO_LOOKS").map_or(true, |v| v != "0"))
    {
        start_look_prefetch(
            &mut commands,
            parsed,
            catalog,
            install,
            Vec3::from(arrival) * viewer::model::GR2_TO_METRES,
            models,
        );
    }
}

/// NPC looks read and their materials decoded on a worker for the creature
/// spawners within the NPC stream radius (and 10 m more) of the arrival
/// point: a superset of the ones `show_area` dresses up front.
#[derive(Resource)]
pub struct LookPrefetch {
    pub area_id: String,
    pub looks: std::collections::HashMap<String, Result<viewer_bodies::AreaLook, String>>,
    pub libraries: Vec<(swtor_world::materials::Library, usize)>,
    pub jobs: usize,
    /// The looks' heads and hands, painted on the worker.
    pub skins: Vec<viewer::materials::PreparedSkin>,
    /// The images for the libraries' maps, mips and all.
    pub images: Vec<((usize, bool), Image)>,
    /// The images for the maps the libraries left compressed for the GPU.
    pub gpu_images: Vec<((usize, bool), Image)>,
    /// Worker-built skinned meshes, cloth simulations, and weapon meshes for
    /// the arrival's looks, keyed by spawner name.
    pub prepared: std::collections::HashMap<String, viewer_bodies::PreparedNpcGeometry>,
    /// The player's materials, skins, images and meshes: the saved
    /// character's, or the default model's until there is one.
    pub player: Option<viewer_bodies::PlayerPrefetch>,
}

#[derive(Resource)]
pub struct LookPrefetchBuild(pub bevy::tasks::Task<LookPrefetch>);

/// How much memory must be free before the looks go on beside the area's
/// models, in KiB.
const ROOM_FOR_BOTH_KB: u64 = 3 * 1024 * 1024;

/// Waits until the area's models are made, or until `free_kb` is enough for
/// them and the looks at the same time. Where the system does not tell how
/// much memory is free, the looks wait for the models. `making` is held by the
/// worker that makes the models. Answers how long it waited, in milliseconds.
fn wait_for_memory(making: &std::sync::Weak<()>, free_kb: impl Fn() -> Option<u64>) -> f64 {
    let started = std::time::Instant::now();
    while making.strong_count() > 0 && free_kb().is_none_or(|free| free < ROOM_FOR_BOTH_KB) {
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    started.elapsed().as_secs_f64() * 1000.0
}

/// Reads what every one of `spawners` spawns, shared between the cores, so
/// that the catalog has the records in memory. The models and the walk both
/// need them. The first of the two to ask reads them, and the other one waits
/// for that.
fn read_records_once(
    read: &std::sync::OnceLock<()>,
    catalog: &swtor_world::catalog::PrototypeCatalog,
    install: &tor_vfs::Install,
    spawners: &[viewer::model::Spawner],
) {
    read.get_or_init(|| {
        let mut seen = std::collections::HashSet::new();
        let each: Vec<&viewer::model::Spawner> = spawners
            .iter()
            .filter(|s| {
                let slot = s.encounter.as_ref().map(|e| (&e.fqn, &e.slot));
                seen.insert((&s.fqn, slot))
            })
            .collect();
        each_on_a_core(each, |spawner| {
            let _ = catalog.spawned_records(install, spawner);
        });
    });
}

/// Runs `work` on every item, the items shared between the cores at this
/// thread's own priority. The results come back in no set order.
pub fn each_on_a_core<T: Send, R: Send>(items: Vec<T>, work: impl Fn(T) -> R + Sync) -> Vec<R> {
    let workers = std::thread::available_parallelism()
        .map_or(4, |n| n.get())
        .min(items.len());
    let queue = std::sync::Mutex::new(items.into_iter());
    let prio = tor_vfs::priority::Inherit::here();
    std::thread::scope(|scope| {
        let handles: Vec<_> = (0..workers)
            .map(|_| {
                scope.spawn(|| {
                    tor_vfs::priority::inherit(prio);
                    let mut done = Vec::new();
                    loop {
                        let next = queue.lock().unwrap_or_else(|e| e.into_inner()).next();
                        let Some(item) = next else {
                            break done;
                        };
                        done.push(work(item));
                    }
                })
            })
            .collect();
        handles
            .into_iter()
            .filter_map(|h| h.join().ok())
            .flatten()
            .collect()
    })
}

/// Runs `first` on a thread of its own and `second` on this one, both at this
/// thread's priority, and answers once both are done.
pub(crate) fn beside<A: Send, B>(
    first: impl FnOnce() -> A + Send,
    second: impl FnOnce() -> B,
) -> (A, B) {
    let prio = tor_vfs::priority::Inherit::here();
    std::thread::scope(|scope| {
        let first = scope.spawn(move || {
            tor_vfs::priority::inherit(prio);
            first()
        });
        let second = second();
        let first = first
            .join()
            .unwrap_or_else(|panic| std::panic::resume_unwind(panic));
        (first, second)
    })
}

/// The first of `spawners` for each look, in their order, with the look's key.
fn first_of_each_look<'s>(
    spawners: impl IntoIterator<Item = &'s viewer::model::Spawner>,
) -> Vec<(String, &'s viewer::model::Spawner)> {
    let mut seen = std::collections::HashSet::new();
    spawners
        .into_iter()
        .map(|spawner| (crate::area_stream::spawner_look_key(spawner), spawner))
        .filter(|(key, _)| seen.insert(key.clone()))
        .collect()
}

/// Reads the look of each spawner, by its key, with the looks shared between
/// the cores.
///
/// The first look is read alone, because it reads the tables that all looks
/// share, and every core would otherwise read them at the same time. Looks of
/// placeables are read one after another in their order. Reading one also
/// notes which animations its body type plays, and the last one read decides
/// when two of them share a body type.
fn read_each_look<R: Send>(
    wanted: Vec<(String, &viewer::model::Spawner)>,
    read: impl Fn(&viewer::model::Spawner) -> R + Sync,
) -> std::collections::HashMap<String, R> {
    let (placeables, characters): (Vec<_>, Vec<_>) = wanted
        .into_iter()
        .partition(|(_, spawner)| spawner.fqn.starts_with("plc."));
    let mut characters = characters.into_iter();
    let mut looks: std::collections::HashMap<String, R> = characters
        .next()
        .into_iter()
        .chain(placeables)
        .map(|(key, spawner)| (key, read(spawner)))
        .collect();
    looks.extend(each_on_a_core(characters.collect(), |(key, spawner)| {
        (key, read(spawner))
    }));
    looks
}

/// Starts reading the looks by the `arrival` point. `making` is held while the
/// area's models are made (see [`wait_for_memory`]).
fn start_look_prefetch(
    commands: &mut Commands,
    parsed: std::sync::Arc<swtor_world::areas::ParsedArea>,
    catalog: std::sync::Arc<swtor_world::catalog::PrototypeCatalog>,
    install: std::sync::Arc<tor_vfs::Install>,
    arrival: Vec3,
    making: std::sync::Weak<()>,
) {
    let radius = npc_stream_radius() + 10.0;
    let task = viewer::loaders::pool().spawn(async move {
        let started = std::time::Instant::now();
        let spawners = swtor_world::spawners::area_spawners_from(&parsed).1;
        let near: Vec<&viewer::model::Spawner> = spawners
            .iter()
            .filter(|s| s.kind == viewer::model::SpawnerKind::Creature)
            .filter(|s| Vec3::from(s.position).distance_squared(arrival) <= radius * radius)
            .collect();
        let mut looks = read_each_look(first_of_each_look(near), |spawner| {
            viewer_bodies::read_area_look(&install, &catalog, spawner)
        });
        let looks_ms = started.elapsed().as_secs_f64() * 1000.0;
        // The animation sets the arrival needs, each on a worker of its own:
        // the player's body type and the nearby NPCs'. Built once for the
        // run, they cost the loading screen rather than the arrival's frame.
        let mut body_types: Vec<String> = looks
            .values()
            .filter_map(|l| l.as_ref().ok())
            .map(|look| look.outfit.body_type.clone())
            .collect();
        // The saved character, or the model shown until there is one.
        let mut player_plan = viewer_bodies::arriving_player_plan(&install, &catalog);
        body_types.extend(
            player_plan
                .iter()
                .map(|(_, look)| look.outfit.body_type.clone()),
        );
        body_types.sort();
        body_types.dedup();
        viewer_bodies::prefetch_body_sets(install.clone(), body_types);
        let jobs: Vec<_> = looks
            .values()
            .filter_map(|l| l.as_ref().ok())
            .flat_map(|look| look.material_jobs())
            .collect();
        let wait = || wait_for_memory(&making, viewer_bodies::free_memory_kb);
        let mut waited_ms = wait();
        let libraries = viewer_bodies::decode_look_materials(&install, &jobs);
        // Their heads and hands painted, and their maps' images built, here
        // too, as the streamer's worker does for the NPCs it reads: painting a
        // head took about 300 ms of the arrival's frame.
        // The skins are shared between the cores, a skin several looks share
        // is painted once, and all come from the textures just decoded.
        let read_ms = started.elapsed().as_secs_f64() * 1000.0;
        let mut painted = std::collections::HashSet::new();
        let to_paint: Vec<_> = looks
            .values()
            .filter_map(|l| l.as_ref().ok())
            .map(|look| viewer_bodies::LookSkins::of(look, &mut painted))
            .filter(|skins| !skins.is_empty())
            .collect();
        waited_ms += wait();
        let skins = viewer_bodies::paint_looks(&install, &to_paint, &libraries);
        let skins_ms = started.elapsed().as_secs_f64() * 1000.0;
        waited_ms += wait();
        let images = viewer::materials::prebuild_images(libraries.iter().map(|(lib, _)| lib));
        let gpu_images =
            viewer::materials::prebuild_gpu_images(libraries.iter().map(|(lib, _)| lib));
        let images_ms = started.elapsed().as_secs_f64() * 1000.0;
        waited_ms += wait();
        let empty_mesh_keys = std::collections::HashSet::new();
        // The player is prepared beside the NPCs' models. The two share only
        // the animation sets, which either one waits for when it needs them.
        let ((player, player_ms), prepared) = beside(
            || {
                let begun = std::time::Instant::now();
                let made = player_plan.as_mut().map(|(who, look)| {
                    viewer_bodies::prefetch_arriving_player(&install, who, look)
                });
                (made, begun.elapsed().as_secs_f64() * 1000.0)
            },
            || {
                each_on_a_core(
                    looks
                        .iter_mut()
                        .filter_map(|(key, l)| Some((key, l.as_mut().ok()?)))
                        .collect(),
                    |(key, look)| {
                        viewer_bodies::prefetch_look_models(&install, look);
                        let geo =
                            viewer_bodies::prepare_npc_geometry(&install, look, &empty_mesh_keys)
                                .ok()?;
                        Some((key.clone(), geo))
                    },
                )
                .into_iter()
                .flatten()
                .collect::<std::collections::HashMap<_, _>>()
            },
        );
        let all_ms = started.elapsed().as_secs_f64() * 1000.0;
        info!(
            "perf: {} NPC looks ({} prepared) and {} materials read in {all_ms:.0} ms on a worker \
             (looks {looks_ms:.0} ms, materials {:.0} ms, skins {:.0} ms, images {:.0} ms, models \
             and player {:.0} ms, of which the player {player_ms:.0} ms, {waited_ms:.0} ms of all \
             this waiting for memory)",
            looks.len(),
            prepared.len(),
            jobs.len(),
            read_ms - looks_ms,
            skins_ms - read_ms,
            images_ms - skins_ms,
            all_ms - images_ms,
        );
        LookPrefetch {
            area_id: parsed.area_id.clone(),
            looks,
            libraries,
            jobs: jobs.len(),
            skins,
            images,
            gpu_images,
            prepared,
            player,
        }
    });
    commands.insert_resource(LookPrefetchBuild(task));
}

pub fn finish_look_prefetch(mut commands: Commands, build: Option<ResMut<LookPrefetchBuild>>) {
    let Some(mut build) = build else { return };
    if let Some(done) = bevy::tasks::block_on(bevy::tasks::poll_once(&mut build.0)) {
        commands.insert_resource(done);
        commands.remove_resource::<LookPrefetchBuild>();
    }
}

pub fn finish_spawner_walk(mut commands: Commands, build: Option<ResMut<SpawnerWalkBuild>>) {
    let Some(mut build) = build else { return };
    if let Some(walk) = bevy::tasks::block_on(bevy::tasks::poll_once(&mut build.0)) {
        commands.insert_resource(walk);
        commands.remove_resource::<SpawnerWalkBuild>();
    }
}

/// An area's own models: the area, its placements, and the problems met.
pub type AreaModels = (
    fmt_swtor::area::Area,
    Vec<viewer::model::Placed>,
    Vec<String>,
);

/// The area's own models and its placeables' models, read, and every unique
/// model's meshes built (tangents and all), on a worker during the loading
/// screen. `show_area` takes them instead of building them in the arrival's
/// frame, which no frame then waits on.
#[derive(Resource, Default)]
pub struct AreaGeometry {
    pub area_id: String,
    pub models: Option<Result<AreaModels, String>>,
    pub placeables: Option<(Vec<viewer::model::Placed>, Vec<String>)>,
    pub placeable_placements: Option<Vec<swtor_story::placeables::PlaceablePlacement>>,
    /// Each unique model's meshes, by the model's address.
    pub submeshes:
        std::collections::HashMap<usize, Vec<crate::area_stream::model_work::PreparedMesh>>,
    /// What each unique model's file says about its levels of detail, by the
    /// model's address.
    pub levels: std::collections::HashMap<usize, swtor_world::models::ModelLevels>,
    /// The area's spawners and its placeables' records, read here so the
    /// arrival's frame does not read them again.
    pub spawners: Option<Vec<viewer::model::Spawner>>,
    pub infos: Option<Vec<swtor_story::placeables::PlaceableInfo>>,
    /// What these placeables lead to and hold.
    pub uses: Option<PlaceableUses>,
    /// The area's `.hms` terrain tiles, decoded.
    pub terrain: Option<TerrainTiles>,
    /// The terrain's material textures and layer arrays, decoded, when the
    /// area has terrain.
    pub terrain_pixels: Option<(
        crate::area_stream::TerrainMaterialPixels,
        Option<crate::area_stream::TerrainLayerPixels>,
    )>,
    /// The area's placed cutscene stages, read.
    pub stages: Option<Result<Vec<swtor_story::cutscene::PlacedStage>, String>>,
    /// The terrain tiles' meshes and splat weights, made.
    pub terrain_built: Option<Vec<crate::area_stream::BuiltTile>>,
    /// The placeables that travel a looping path, by where they stand.
    pub loops: Option<Vec<([f32; 3], swtor_story::placeables::PathLoop)>>,
    /// The lifts and moving platforms.
    pub platforms: Option<Vec<swtor_story::placeables::Platform>>,
    /// The creature patrol and ambient wander routes resolved for this area.
    pub patrols: Option<Vec<swtor_story::patrols::NpcPatrolRoute>>,
    /// The placements' parts and what the player walks on, made from the
    /// area's models followed by its placeables', as `show_area` places them.
    pub walk: Option<WalkMade>,
}

/// The parts of an area's placements and its walking collision, made on the
/// loading screen's worker.
pub struct WalkMade {
    /// How many placements they were made from.
    pub placed: usize,
    /// The skybox rooms left out of the collision (lower case).
    pub sky: Vec<String>,
    pub parts: Vec<swtor_world::areas::PlacedPart>,
    pub collision: viewer::collision::Collision,
    /// Exact `walkable` collider index in `collision.instance_map` for each
    /// placement index `0..placed`, or `None` if excluded/empty.
    pub collider_map: Vec<Option<usize>>,
    /// Whether the terrain's tiles are in the collision too.
    pub with_terrain: bool,
    /// The designers' occluder shapes among the area's own models. `None`
    /// when the run does not use them.
    pub walls: Option<swtor_world::occluder_walls::Walls>,
}

/// What `swtor_world::terrain::area_tiles_from` reads.
pub type TerrainTiles = Result<
    (
        fmt_swtor::area::Area,
        Vec<swtor_world::terrain::PlacedTile>,
        Vec<String>,
    ),
    String,
>;

#[derive(Resource)]
pub struct AreaGeometryBuild(pub bevy::tasks::Task<AreaGeometry>);

/// What an area's placeables lead to and hold.
pub struct PlaceableUses {
    /// The class of the player's character. The door of a class's hangar leads
    /// only this class to its ship.
    class: Option<String>,
    /// The placeables that lead out of the area, by their index.
    pub exits: Vec<(usize, crate::area_exits::Exit)>,
    /// The elevator panels, by the index of their placeable.
    pub panels: Vec<(usize, crate::elevators::Panel)>,
    /// The places that the scripts of the elevators go to, by name.
    pub markers: std::collections::HashMap<String, swtor_world::elevators::Marker>,
    /// Whether each placeable has loot data.
    pub loot: Vec<bool>,
}

impl PlaceableUses {
    /// Reads them for the placeables `infos` of area `here`. `parsed` is this
    /// area if it has been read already.
    pub fn read(
        install: &tor_vfs::Install,
        catalog: &swtor_world::catalog::PrototypeCatalog,
        here: &str,
        parsed: Option<&swtor_world::areas::ParsedArea>,
        class: Option<String>,
        infos: &[swtor_story::placeables::PlaceableInfo],
    ) -> Self {
        let (exits, ((panels, markers), loot)) = beside(
            || crate::area_exits::read(install, catalog, here, class.as_deref(), infos),
            || {
                beside(
                    || crate::elevators::read(install, catalog, here, parsed, infos),
                    || {
                        let source = swtor_world::catalog::InstallSource { catalog, install };
                        infos
                            .iter()
                            .map(|info| {
                                swtor_story::placeables::has_loot_data(&source, &info.record)
                            })
                            .collect()
                    },
                )
            },
        );
        Self {
            class,
            exits,
            panels,
            markers,
            loot,
        }
    }

    /// Whether they were read for a character of `class` and for as many
    /// placeables.
    pub fn fit(&self, class: Option<&str>, placeables: usize) -> bool {
        self.class.as_deref() == class && self.loot.len() == placeables
    }
}

/// An area's placeables, as the loading screen's worker reads them.
struct Placeables {
    models: Vec<viewer::model::Placed>,
    placements: Vec<swtor_story::placeables::PlaceablePlacement>,
    problems: Vec<String>,
    infos: Vec<swtor_story::placeables::PlaceableInfo>,
    uses: PlaceableUses,
    loops: Vec<([f32; 3], swtor_story::placeables::PathLoop)>,
    platforms: Vec<swtor_story::placeables::Platform>,
    patrols: Vec<swtor_story::patrols::NpcPatrolRoute>,
}

/// Reads the placeables that `spawners` place, and the routes of its NPCs.
fn read_placeables(
    parsed: &swtor_world::areas::ParsedArea,
    catalog: &swtor_world::catalog::PrototypeCatalog,
    install: &tor_vfs::Install,
    spawners: &[viewer::model::Spawner],
) -> Placeables {
    let source = || swtor_world::catalog::InstallSource { catalog, install };
    let paths = &parsed.area.paths;
    let ((mut models, placements, problems), ((infos, uses), (loops, platforms, patrols))) = beside(
        || swtor_story::placeables::placeable_models_with_placements(install, &source(), spawners),
        || {
            beside(
                || {
                    let infos = swtor_story::placeables::placeable_infos(&source(), spawners);
                    let class = viewer::run_env::var("OPENHERO_CLASS").ok();
                    let here = &parsed.area_id;
                    let uses =
                        PlaceableUses::read(install, catalog, here, Some(parsed), class, &infos);
                    (infos, uses)
                },
                || {
                    let source = source();
                    (
                        swtor_story::placeables::placeable_loops(&source, spawners, paths),
                        swtor_story::placeables::placeable_platforms(&source, spawners, paths),
                        swtor_story::patrols::area_npc_patrols(&source, spawners, paths),
                    )
                },
            )
        },
    );
    // What moves is not part of the fixed collision that is made later.
    swtor_story::placeables::mark_moving_models(&mut models, &placements, &loops, &platforms);
    Placeables {
        models,
        placements,
        problems,
        infos,
        uses,
        loops,
        platforms,
        patrols,
    }
}

/// An area's terrain, as the loading screen's worker reads and builds it.
struct Terrain {
    tiles: TerrainTiles,
    pixels: Option<(
        crate::area_stream::TerrainMaterialPixels,
        Option<crate::area_stream::TerrainLayerPixels>,
    )>,
    built: Option<Vec<crate::area_stream::BuiltTile>>,
}

fn read_terrain(parsed: &swtor_world::areas::ParsedArea, install: &tor_vfs::Install) -> Terrain {
    let tiles = swtor_world::terrain::area_tiles_from(parsed);
    let any = tiles.as_ref().is_ok_and(|(_, tiles, _)| !tiles.is_empty());
    let (pixels, built) = beside(
        || {
            any.then(|| {
                beside(
                    || crate::area_stream::terrain_material_pixels(install, &parsed.area_id),
                    || crate::area_stream::terrain_layer_pixels(install, &parsed.area_id),
                )
            })
        },
        // Half the cores, as the models' meshes.
        || {
            tiles.as_ref().ok().map(|(_, tiles, _)| {
                let workers = std::thread::available_parallelism()
                    .map(|p| p.get())
                    .unwrap_or(4);
                crate::area_stream::build_terrain_tiles(tiles, (workers / 2).max(1))
            })
        },
    );
    Terrain {
        tiles,
        pixels,
        built,
    }
}

/// The models of an area and everything that is made from them, except for what
/// the player walks on.
fn build_area_geometry(
    parsed: &swtor_world::areas::ParsedArea,
    catalog: &swtor_world::catalog::PrototypeCatalog,
    install: &tor_vfs::Install,
    records: &std::sync::OnceLock<()>,
) -> AreaGeometry {
    let started = std::time::Instant::now();
    let ms = || started.elapsed().as_secs_f64() * 1000.0;
    let spawners = swtor_world::spawners::area_spawners_from(parsed).1;
    // The area's own models, its placeables and its terrain need nothing from
    // each other.
    let ((models, models_ms), ((read, placeables_ms), (terrain, terrain_ms))) = beside(
        || (swtor_world::areas::area_models_from(install, parsed), ms()),
        || {
            beside(
                || {
                    read_records_once(records, catalog, install, &spawners);
                    (read_placeables(parsed, catalog, install, &spawners), ms())
                },
                || (read_terrain(parsed, install), ms()),
            )
        },
    );
    let read_ms = ms();
    let Placeables {
        models: placeable_models,
        placements: placeable_placements,
        problems: placeable_problems,
        infos,
        uses,
        loops,
        platforms,
        patrols,
    } = read;
    let placeables = (placeable_models, placeable_problems);
    let Terrain {
        tiles: terrain,
        pixels: terrain_pixels,
        built: terrain_built,
    } = terrain;
    let stages = swtor_story::cutscene::area_stages_from(parsed);
    let mut seen = std::collections::HashSet::new();
    let unique: Vec<(std::sync::Arc<fmt_swtor::gr2::Model>, String)> = models
        .as_ref()
        .map(|(_, placed, _)| placed.iter())
        .into_iter()
        .flatten()
        .chain(placeables.0.iter())
        .filter(|p| seen.insert(std::sync::Arc::as_ptr(&p.model) as usize))
        .map(|p| (p.model.clone(), p.path.clone()))
        .collect();
    // Half the cores: the spawner walk, the looks and the loading screen
    // itself run beside it, and taking every core made the loading screen's
    // own frames slow.
    let workers = std::thread::available_parallelism()
        .map(|p| (p.get() / 2).max(1))
        .unwrap_or(2)
        .min(unique.len().max(1));
    let next = std::sync::atomic::AtomicUsize::new(0);
    let prio = tor_vfs::priority::Inherit::here();
    let submeshes = std::thread::scope(|scope| {
        let handles: Vec<_> = (0..workers)
            .map(|_| {
                scope.spawn(|| {
                    tor_vfs::priority::inherit(prio);
                    let mut out = Vec::new();
                    loop {
                        let i = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                        let Some((model, _)) = unique.get(i) else {
                            break;
                        };
                        out.push((
                            std::sync::Arc::as_ptr(model) as usize,
                            crate::area_stream::model_work::prepared_meshes(model),
                        ));
                    }
                    out
                })
            })
            .collect();
        handles
            .into_iter()
            .flat_map(|h| h.join().unwrap_or_default())
            .collect::<std::collections::HashMap<_, _>>()
    });
    let meshes_ms = ms();
    let paths: Vec<(&fmt_swtor::gr2::Model, &str)> = unique
        .iter()
        .map(|(model, path)| (&**model, path.as_str()))
        .collect();
    let levels: std::collections::HashMap<usize, swtor_world::models::ModelLevels> = unique
        .iter()
        .map(|(model, _)| std::sync::Arc::as_ptr(model) as usize)
        .zip(crate::area_stream::read_model_levels(
            install, &paths, workers,
        ))
        .collect();
    let levels_ms = ms();
    info!(
        "perf: area geometry ({} placeables, {} unique models) read and built in {:.0} ms on a worker \
         (side by side: models {models_ms:.0} ms, placeables {placeables_ms:.0} ms, terrain \
         {terrain_ms:.0} ms; then meshes {:.0} ms, levels of detail {:.0} ms)",
        placeables.0.len(),
        unique.len(),
        ms(),
        meshes_ms - read_ms,
        levels_ms - meshes_ms,
    );
    AreaGeometry {
        area_id: parsed.area_id.clone(),
        models: Some(models),
        placeables: Some(placeables),
        placeable_placements: Some(placeable_placements),
        submeshes,
        levels,
        spawners: Some(spawners),
        infos: Some(infos),
        uses: Some(uses),
        terrain: Some(terrain),
        terrain_pixels,
        stages: Some(stages),
        terrain_built,
        loops: Some(loops),
        platforms: Some(platforms),
        patrols: Some(patrols),
        walk: None,
    }
}

/// Makes the parts and the walking collision that `show_area` makes from the
/// area's models and then its placeables' (0.15-0.2 s of the arrival's frame).
/// `sky` has the skybox rooms in lower case, which the lighting names.
fn add_walk(geometry: &mut AreaGeometry, install: &tor_vfs::Install, sky: Vec<String>) {
    let started = std::time::Instant::now();
    let (Some(Ok((_, all, _))), Some((placeables, _))) =
        (&mut geometry.models, &mut geometry.placeables)
    else {
        return;
    };
    // The placeables join the area's placements for a moment, in the order
    // `show_area` puts them, and go back to their own list after.
    let own = all.len();
    all.append(placeables);
    let parts = viewer::model::placed_parts(install, all);
    let is_sky = |room: &str| sky.iter().any(|s| s.as_str() == room);
    let (mut collision, collider_map) =
        crate::area_stream::walk_collision(install, all, &parts, &is_sky);
    let mut with_terrain = false;
    if let Some(Ok((_, tiles, _))) = &geometry.terrain
        && !tiles.is_empty()
    {
        collision.add_terrain_tiles(tiles);
        with_terrain = true;
    }
    let placed = all.len();
    *placeables = all.split_off(own);
    // Placeables are left out, as `show_area` leaves them out.
    let walls = (viewer::occlusion_mode() == viewer::OcclusionMode::Walls).then(|| {
        crate::area_stream::model_work::area_walls(all, is_sky, |model| {
            geometry.levels.get(&(model as usize))
        })
    });
    geometry.walk = Some(WalkMade {
        placed,
        sky,
        parts,
        collision,
        collider_map,
        with_terrain,
        walls,
    });
    info!(
        "perf: collision of the area made in {:.0} ms on a worker",
        started.elapsed().as_secs_f64() * 1000.0
    );
}

pub fn finish_area_geometry(mut commands: Commands, build: Option<ResMut<AreaGeometryBuild>>) {
    let Some(mut build) = build else { return };
    if let Some(done) = bevy::tasks::block_on(bevy::tasks::poll_once(&mut build.0)) {
        commands.insert_resource(done);
        commands.remove_resource::<AreaGeometryBuild>();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spawner(name: &str, fqn: &str) -> viewer::model::Spawner {
        viewer::model::Spawner {
            name: name.into(),
            path: fqn.into(),
            fqn: fqn.into(),
            kind: viewer::model::SpawnerKind::Creature,
            encounter: None,
            encounter_instance: None,
            idle: None,
            position: [0.0; 3],
            rotation: fmt_swtor::math::Quat::IDENTITY,
        }
    }

    #[test]
    fn looks_read_on_several_cores_are_the_ones_read_in_a_row() {
        let mut spawners: Vec<viewer::model::Spawner> = (0..60)
            .map(|i| spawner(&format!("npc{i}"), &format!("spn.npc{i}")))
            .collect();
        spawners.insert(7, spawner("plc_b", "plc.b"));
        spawners.insert(30, spawner("plc_a", "plc.a"));
        // The same spawner again gives no second look.
        spawners.push(spawners[3].clone());
        let read = |s: &viewer::model::Spawner| format!("look of {}", s.fqn);
        let mut old = std::collections::HashMap::new();
        for s in &spawners {
            old.entry(crate::area_stream::spawner_look_key(s))
                .or_insert_with(|| read(s));
        }
        let order = std::sync::Mutex::new(Vec::new());
        let new = read_each_look(first_of_each_look(&spawners), |s| {
            order.lock().unwrap().push(s.fqn.clone());
            read(s)
        });
        assert_eq!(new, old);
        let order = order.into_inner().unwrap();
        assert_eq!(order.len(), old.len(), "each look is read once");
        let placeables: Vec<&String> = order.iter().filter(|f| f.starts_with("plc.")).collect();
        assert_eq!(placeables, ["plc.b", "plc.a"]);
        assert!(read_each_look(Vec::new(), read).is_empty());
    }

    #[test]
    fn work_done_side_by_side_answers_both_results() {
        let mut left = 1;
        let mut right = vec![2];
        let (a, b) = beside(
            || {
                left += 1;
                left
            },
            || {
                right.push(3);
                right.len()
            },
        );
        assert_eq!((a, b), (2, 2));
    }

    #[test]
    fn looks_wait_for_the_models_only_while_memory_is_short() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        use std::sync::{Arc, Mutex};

        // How often the looks ask for the free memory before they go on.
        // `answers` is what they are told. Once it has no more answers, the
        // models are made.
        let asked = |answers: &[Option<u64>]| {
            let held = Mutex::new(Some(Arc::new(())));
            let making = Arc::downgrade(held.lock().unwrap().as_ref().unwrap());
            let asked = AtomicUsize::new(0);
            wait_for_memory(&making, || {
                let at = asked.fetch_add(1, Ordering::SeqCst);
                let answer = answers.get(at).copied();
                if answer.is_none() {
                    held.lock().unwrap().take();
                }
                answer.unwrap_or(Some(0))
            });
            asked.into_inner()
        };
        assert_eq!(asked(&[Some(ROOM_FOR_BOTH_KB)]), 1, "enough memory");
        let short = Some(ROOM_FOR_BOTH_KB - 1);
        assert_eq!(asked(&[short, Some(ROOM_FOR_BOTH_KB)]), 2, "enough later");
        assert_eq!(asked(&[short, short]), 3, "never enough");
        assert_eq!(asked(&[None, None]), 3, "the system does not tell");

        // The models are made already, or nobody makes them any more.
        let gone = Arc::downgrade(&Arc::new(()));
        wait_for_memory(&gone, || panic!("nothing to wait for"));
    }

    #[test]
    fn an_area_loads_while_the_shared_threads_are_busy() {
        use std::sync::Arc;
        use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
        use std::time::{Duration, Instant};

        let root = std::env::temp_dir().join(format!("openhero-busy-{}", std::process::id()));
        let (parsed, install) = area_with_a_talker_and_a_door(&root);
        let (parsed, install) = (Arc::new(parsed), Arc::new(install));
        let catalog = Arc::new(swtor_world::catalog::PrototypeCatalog::new(&install));

        // Something else holds every shared thread.
        let shared = bevy::tasks::AsyncComputeTaskPool::get_or_init(bevy::tasks::TaskPool::new);
        let (held, go_on) = (
            Arc::new(AtomicUsize::new(0)),
            Arc::new(AtomicBool::new(false)),
        );
        let holding: Vec<_> = (0..shared.thread_num())
            .map(|_| {
                let (held, go_on) = (held.clone(), go_on.clone());
                shared.spawn(async move {
                    held.fetch_add(1, Ordering::SeqCst);
                    while !go_on.load(Ordering::SeqCst) {
                        std::thread::sleep(Duration::from_millis(1));
                    }
                })
            })
            .collect();
        let begun = Instant::now();
        while held.load(Ordering::SeqCst) < holding.len() {
            assert!(begun.elapsed() < Duration::from_secs(20));
            std::thread::sleep(Duration::from_millis(1));
        }

        let mut app = App::new();
        app.insert_resource(ParsedAreaCache(parsed))
            .insert_resource(viewer::SharedCatalog(catalog))
            .insert_resource(viewer::SharedInstall(install))
            .add_systems(Startup, start_spawner_walk)
            .add_systems(Update, (finish_spawner_walk, finish_area_geometry));
        let begun = Instant::now();
        let made = loop {
            app.update();
            let world = app.world();
            if world.contains_resource::<SpawnerWalk>() && world.contains_resource::<AreaGeometry>()
            {
                break true;
            }
            if begun.elapsed() > Duration::from_secs(5) {
                break false;
            }
            std::thread::sleep(Duration::from_millis(1));
        };
        go_on.store(true, Ordering::SeqCst);
        let _ = std::fs::remove_dir_all(&root);
        assert!(made, "the area waits for a shared thread");

        // The walk and the models both have what the records say, and the
        // spawners are in the same order.
        let walk = app.world().resource::<SpawnerWalk>();
        assert_eq!(walk.conversations, [None, Some("cnv.made_up".to_string())]);
        assert_eq!(walk.vendor_repair, [false, false]);
        assert_eq!(walk.screen_names, [None, Some("Somebody".to_string())]);
        let geometry = app.world().resource::<AreaGeometry>();
        let spawners: Vec<&str> = geometry
            .spawners
            .iter()
            .flatten()
            .map(|s| &*s.fqn)
            .collect();
        assert_eq!(spawners, ["spn.door", "spn.talker"]);
        let infos: Vec<&str> = geometry
            .infos
            .iter()
            .flatten()
            .map(|i| &*i.record)
            .collect();
        assert_eq!(infos, ["plc.galaxy_map_door"]);
        let uses = geometry.uses.as_ref().unwrap();
        let exit = crate::area_exits::Exit {
            id: 0,
            record: "plc.galaxy_map_door".into(),
            leads: crate::area_exits::Leads::GalaxyMap,
        };
        assert_eq!(uses.exits, [(0, exit)]);
        assert!(uses.panels.is_empty());
        assert_eq!(uses.loot, [true]);
        let class = viewer::run_env::var("OPENHERO_CLASS").ok();
        assert!(uses.fit(class.as_deref(), 1));
        assert!(!uses.fit(class.as_deref(), 2));
        assert!(!uses.fit(Some("another class"), 1));
        let (placed, problems) = geometry.placeables.as_ref().unwrap();
        assert!(placed.is_empty());
        assert!(problems[0].contains("art/door.gr2"), "{problems:?}");
    }

    #[test]
    fn a_loading_takes_over_the_workers_that_began_ahead_of_it() {
        use std::sync::{Arc, Mutex};
        use std::time::{Duration, Instant};

        let root = std::env::temp_dir().join(format!("openhero-ahead-{}", std::process::id()));
        let (parsed, install) = area_with_a_talker_and_a_door(&root);
        let (parsed, install) = (Arc::new(parsed), Arc::new(install));
        let catalog = Arc::new(swtor_world::catalog::PrototypeCatalog::new(&install));

        // Loads the area as it was read for `loading`, and answers who made the
        // models and who walked the spawners. The workers that began ahead
        // belong to `parsed`.
        let load = |loading: &Arc<swtor_world::areas::ParsedArea>| {
            let (area, walked) = (parsed.area.clone(), parsed.clone());
            let (catalog_too, install_too) = (catalog.clone(), install.clone());
            let ahead = Workers {
                parsed: parsed.clone(),
                geometry: viewer::loaders::pool().spawn(async move {
                    AreaGeometry {
                        area_id: "ahead".into(),
                        models: Some(Ok((area, vec![], vec![]))),
                        placeables: Some((vec![], vec![])),
                        ..default()
                    }
                }),
                walk: viewer::loaders::pool().spawn(async move {
                    SpawnerWalk {
                        area_id: "ahead".into(),
                        ..walk_spawners(&walked, &catalog_too, &install_too, &default())
                    }
                }),
                making: std::sync::Weak::new(),
            };
            let mut app = App::new();
            app.insert_resource(ParsedAreaCache(loading.clone()))
                .insert_resource(viewer::SharedCatalog(catalog.clone()))
                .insert_resource(viewer::SharedInstall(install.clone()))
                .insert_resource(WorkersAhead(Arc::new(Mutex::new(Some(ahead)))))
                .add_systems(Startup, start_spawner_walk)
                .add_systems(Update, (finish_spawner_walk, finish_area_geometry));
            let begun = Instant::now();
            loop {
                app.update();
                let world = app.world();
                assert!(!world.contains_resource::<WorkersAhead>());
                if let (Some(geometry), Some(walk)) = (
                    world.get_resource::<AreaGeometry>(),
                    world.get_resource::<SpawnerWalk>(),
                ) {
                    assert!(geometry.walk.is_some(), "nothing to walk on");
                    break (geometry.area_id.clone(), walk.area_id.clone());
                }
                assert!(begun.elapsed() < Duration::from_secs(20));
                std::thread::sleep(Duration::from_millis(1));
            }
        };
        assert_eq!(load(&parsed), ("ahead".into(), "ahead".into()));
        // The area was read again in the meantime.
        let again = Arc::new(area_with_a_talker_and_a_door(&root).0);
        assert_eq!(load(&again), ("made_up".into(), "made_up".into()));
        let _ = std::fs::remove_dir_all(&root);
    }

    /// An area with a person who talks and a door, and the install with their
    /// records. The door leads to the galaxy map and has loot. Its model is not
    /// in the install. The table of names has the name of this person, and one
    /// of somebody else that cannot be read.
    fn area_with_a_talker_and_a_door(
        root: &std::path::Path,
    ) -> (swtor_world::areas::ParsedArea, tor_vfs::Install) {
        use fmt_swtor::area::{Area, Instance, POSITION, Prop};
        use fmt_swtor::cnv;
        use fmt_swtor::gom::fields::{Field, Fields, Value};
        use fmt_swtor::gom::write::{bucket_of, bucket_record};
        use swtor_world::catalog::{CONVERSATION_NAME, SPAWNED_FQN, SPAWNER_ROWS};
        const PLC_MODEL: u64 = 0x4000_0000_28cf_6280;
        const PLC_LOOT_LEVEL: u64 = 0x4000_0005_8368_38f1;

        let field = |id: u64, value: Value| Field { id, kind: 0, value };
        let record = |id: u64, name: &str, fields: Vec<Field>| {
            let fields = Fields {
                header_ids: vec![],
                class: 5,
                fields,
            };
            bucket_record(0xe000_0000_0000_0000 + id, name, &fields)
        };
        let text = |text: &str| Value::Str(text.into());
        let spawns = |what: &str| {
            let row = Value::Object(vec![field(SPAWNED_FQN, text(what))]);
            vec![field(SPAWNER_ROWS, Value::List(vec![row]))]
        };
        const NAME: u64 = 7 << 32;
        let name = Value::Object(vec![
            field(cnv::LINE_TABLE, text("str.npc")),
            field(cnv::LINE_STRING, Value::Int(NAME as i64)),
        ]);
        let bucket = bucket_of(&[
            record(1, "spn.talker", spawns("npc.talker")),
            record(2, "spn.door", spawns("plc.galaxy_map_door")),
            record(
                3,
                "npc.talker",
                vec![
                    field(CONVERSATION_NAME, text("cnv.made_up")),
                    field(cnv::LINE, Value::Map(vec![(text("text"), name)])),
                ],
            ),
            record(
                4,
                "plc.galaxy_map_door",
                vec![
                    field(PLC_MODEL, text("/art/door.gr2")),
                    field(PLC_LOOT_LEVEL, Value::Int(4)),
                ],
            ),
        ]);
        let lines: [(u64, &[u8]); 2] = [(6 << 32, &[0xff]), (NAME, b"Somebody")];
        let mut names = vec![1, 0, 0];
        names.extend((lines.len() as u32).to_le_bytes());
        let mut at = 7 + 26 * lines.len();
        for (id, line) in lines {
            let length = (line.len() as u32).to_le_bytes();
            names.extend(id.to_le_bytes());
            names.extend([0; 6]);
            names.extend(length);
            names.extend((at as u32).to_le_bytes());
            names.extend(length);
            at += line.len();
        }
        names.extend(lines.iter().flat_map(|(_, line)| line.iter()));
        let hash = |path: &str| tor_vfs::hash::file_hash(path);
        let tor = tor_vfs::myp::build(&[
            (
                hash("/resources/systemgenerated/buckets/test_0.bkt"),
                &bucket,
                false,
            ),
            (hash("/resources/en-us/str/npc.stb"), &names, false),
        ]);
        std::fs::create_dir_all(root.join("Assets")).unwrap();
        std::fs::write(root.join("Assets/swtor_main_global_1.tor"), tor).unwrap();
        let install = tor_vfs::Install::open(root).unwrap();

        let at = |id, asset| Instance {
            id,
            asset,
            props: vec![(POSITION, Prop::Vec3([id as f32, 0.0, 0.0]))],
        };
        let area = swtor_world::areas::ParsedArea {
            area_id: "made_up".into(),
            area_bytes: vec![],
            area: Area {
                rooms: vec!["hall".into()],
                assets: vec![
                    (1, "\\spn\\talker.spn_c".into()),
                    (2, "\\spn\\door.spn_p".into()),
                ],
                paths: vec![],
                name: String::new(),
                id: 0,
            },
            rooms: vec![("hall".into(), Some(Ok(vec![at(1, 1), at(2, 2)])))],
            room_schemes: vec![None],
        };
        (area, install)
    }
}
