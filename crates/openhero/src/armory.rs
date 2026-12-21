//! Ability metadata, kit/weapon loading, background asset builders, and FX audio.

use super::*;

/// The on-screen names of the abilities the armory read, by id, so the log
/// and the bar can name a real ability.
pub(crate) static ABILITY_NAMES: std::sync::Mutex<
    Option<std::collections::HashMap<AbilityId, String>>,
> = std::sync::Mutex::new(None);

/// The game's own English name for each ability read, filled once by
/// [`arm`]. A name missing here falls back to the record name, tidied.
pub(crate) static GAME_NAMES: std::sync::Mutex<
    Option<std::collections::HashMap<AbilityId, String>>,
> = std::sync::Mutex::new(None);
/// Incremented whenever `GAME_NAMES`, `GAME_DESCRIPTIONS`, `ABILITY_ICONS`, or
/// `GAME_DESC_TOKENS` is updated so `flash_feed`'s bar cache invalidates cleanly
/// once background ability loading finishes.
pub(crate) static ABILITY_META_EPOCH: std::sync::atomic::AtomicU64 =
    std::sync::atomic::AtomicU64::new(0);

/// The game's own English tooltip description for each ability read, filled
/// once by [`arm`] from `str.abl` variant 1.
pub(crate) static GAME_DESCRIPTIONS: std::sync::Mutex<
    Option<std::collections::HashMap<AbilityId, String>>,
> = std::sync::Mutex::new(None);

/// Each read ability's icon, a file name in `/resources/gfx/icons/`, filled
/// by [`add_kit`] for the SWTOR HUD's bar.
pub(crate) static ABILITY_ICONS: std::sync::Mutex<
    Option<std::collections::HashMap<AbilityId, String>>,
> = std::sync::Mutex::new(None);

/// Parsed `ablDescriptionTokens` per ability, filled by [`add_kit`].
pub(crate) static GAME_DESC_TOKENS: std::sync::Mutex<
    Option<std::collections::HashMap<AbilityId, Vec<swtor_world::abilities::DescriptionToken>>>,
> = std::sync::Mutex::new(None);

pub(crate) fn desc_tokens_of(id: AbilityId) -> Vec<swtor_world::abilities::DescriptionToken> {
    GAME_DESC_TOKENS
        .lock()
        .ok()
        .and_then(|map| map.as_ref().and_then(|m| m.get(&id).cloned()))
        .unwrap_or_default()
}

pub(crate) fn icon_of(id: AbilityId) -> Option<String> {
    ABILITY_ICONS
        .lock()
        .ok()
        .and_then(|icons| icons.as_ref().and_then(|i| i.get(&id).cloned()))
}

pub(crate) fn game_name(id: AbilityId) -> Option<String> {
    GAME_NAMES
        .lock()
        .ok()
        .and_then(|names| names.as_ref().and_then(|n| n.get(&id).cloned()))
}

pub(crate) fn game_description(id: AbilityId) -> String {
    GAME_DESCRIPTIONS
        .lock()
        .ok()
        .and_then(|descs| descs.as_ref().and_then(|d| d.get(&id).cloned()))
        .unwrap_or_default()
}

pub(crate) fn remember_name(id: AbilityId, label: String) {
    if let Ok(mut names) = ABILITY_NAMES.lock() {
        names.get_or_insert_with(Default::default).insert(id, label);
    }
    // The effect text and bar caches keep what they formatted, so a new name
    // has to invalidate them.
    ABILITY_META_EPOCH.fetch_add(1, std::sync::atomic::Ordering::Release);
}

/// An effect's name, tooltip and icon, formatted once per ability and kept
/// until the ability tables change, so the per-frame HUD feed hands out
/// references instead of formatting text and locking the tables again.
#[derive(Clone)]
pub(crate) struct EffectText {
    pub(crate) name: std::sync::Arc<str>,
    pub(crate) description: std::sync::Arc<str>,
    pub(crate) icon: std::sync::Arc<str>,
}

thread_local! {
    static EFFECT_TEXT: std::cell::RefCell<(u64, std::collections::HashMap<u64, EffectText>)> =
        std::cell::RefCell::new((u64::MAX, std::collections::HashMap::new()));
}

pub(crate) fn effect_text(id: AbilityId) -> EffectText {
    EFFECT_TEXT.with(|cell| {
        let mut cache = cell.borrow_mut();
        let epoch = ABILITY_META_EPOCH.load(std::sync::atomic::Ordering::Acquire);
        if cache.0 != epoch {
            cache.1.clear();
            cache.0 = epoch;
        }
        cache
            .1
            .entry(id.0)
            .or_insert_with(|| EffectText {
                name: name_of(id).into(),
                description: game_description(id).into(),
                icon: icon_of(id).unwrap_or_default().into(),
            })
            .clone()
    })
}

pub(crate) fn name_of(a: AbilityId) -> String {
    if let Some(name) = ABILITY_NAMES
        .lock()
        .ok()
        .and_then(|names| names.as_ref().and_then(|n| n.get(&a).cloned()))
    {
        return name;
    }
    DEMO_SLOTS
        .iter()
        .chain(&[BASIC_ATTACK, FOE_SLASH, FOE_HEAVY, FOE_BOLT, FOE_ZAP])
        .find(|n| ability(n) == a)
        .map_or_else(|| format!("{:x}", a.0), |n| n.to_string())
}

/// Names, tooltips and icons for a kit's buffs and debuffs, from the
/// install's string tables: the HUD's effect trays and the combat log read
/// them by the aura's id as they do an ability's.
pub(crate) fn register_aura_texts(
    install: &tor_vfs::Install,
    texts: &[swtor_world::auras::AuraText],
) {
    if texts.is_empty() {
        return;
    }
    let lang = active_lang();
    let name_refs: Vec<_> = texts
        .iter()
        .filter_map(|t| t.name.clone().map(|r| (t.id, r)))
        .collect();
    let desc_refs: Vec<_> = texts
        .iter()
        .filter_map(|t| t.description.clone().map(|r| (t.id, r)))
        .collect();
    let names = swtor_world::abilities::localized_names(install, &lang, &name_refs);
    let descs = swtor_world::abilities::localized_names(install, &lang, &desc_refs);
    for t in texts {
        remember_name(
            t.id,
            names
                .get(&t.id)
                .cloned()
                .unwrap_or_else(|| t.fallback.clone()),
        );
    }
    if let Ok(mut d) = GAME_DESCRIPTIONS.lock() {
        d.get_or_insert_with(Default::default).extend(descs);
    }
    if let Ok(mut icons) = ABILITY_ICONS.lock() {
        let icons = icons.get_or_insert_with(Default::default);
        for t in texts {
            if let Some(icon) = &t.icon {
                icons.insert(t.id, icon.clone());
            }
        }
    }
    ABILITY_META_EPOCH.fetch_add(1, std::sync::atomic::Ordering::Release);
}

/// Asks for the player's weapon and ability bar to be rebuilt for the
/// loadout the options screen chose.
#[derive(Resource)]
pub(crate) struct LoadoutRequest;

/// Asks for the player's body model to be swapped to `g.menu.player`.
#[derive(Resource)]
pub(crate) struct PlayerModelRequest;

/// Asks for the viewer to restart in the Bounty Hunter ship test area.
#[derive(Resource)]
pub(crate) struct TestAreaRequest;

/// Active install language for localized ability names and descriptions
/// (`OPENHERO_LANG`, defaulting to `"en-us"`).
pub(crate) fn active_lang() -> String {
    std::env::var("OPENHERO_LANG")
        .ok()
        .map(|s| s.trim().to_ascii_lowercase())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "en-us".to_string())
}

/// The abilities read from the install for this fight: the player's kit for
/// each class and discipline, keyed by the class's settings name and the
/// discipline's, and the kit, rank and pull radius of each record the
/// practice foes fight as.
#[derive(Resource)]
pub(crate) struct Armory {
    /// The player's kits, built the first time a loadout asks for one.
    /// Reading every class and discipline took 1.8 s of the launch, and a
    /// player only ever has one bar.
    pub(crate) player: std::sync::Mutex<
        std::collections::HashMap<
            (&'static str, String, u8, [u8; 8]),
            std::sync::Arc<swtor_world::arsenal::Kit>,
        >,
    >,
    pub(crate) foes: std::collections::HashMap<String, (swtor_world::arsenal::NpcFight, i32)>,
    pub(crate) practice: swtor_world::arsenal::Practice,
    /// What an enemy placed later needs for its kit and clips.
    pub(crate) tables: swtor_world::combat::Tables,
    pub(crate) keys: swtor_world::combat::Keys,
    pub(crate) actions: Option<fmt_swtor::aam::ActionTable>,
    /// The catalog with the ability names indexed, which the generic NPC
    /// attacks are looked up by.
    pub(crate) catalog: std::sync::Arc<swtor_world::catalog::PrototypeCatalog>,
    /// Authoritative NPC faction attitude table from `chrFactionPackagesPrototype`.
    pub(crate) factions: fmt_swtor::gom::known::FactionTable,
    /// Cached combat specs for live area enemies, keyed by
    /// `(npc_fqn, empire_player, story_mode_flashpoint)`.
    /// `None` means the record is friendly/non-hostile or has no playable combat kit.
    pub(crate) area_enemies: std::sync::Mutex<
        std::collections::HashMap<(String, bool, bool), Option<std::sync::Arc<AreaEnemySpec>>>,
    >,
    /// Cached encounter facts, keyed by `enc.*` FQN: the pull delay in
    /// milliseconds, whether its units respawn (a world mob encounter), and
    /// optional `max_alive` cap.
    pub(crate) encounter_delays:
        std::sync::Mutex<std::collections::HashMap<String, (Option<u64>, bool, Option<i64>)>>,
    /// Cached encounter music cues (`spnEncounterMusicCombat*`), keyed by `enc.*` FQN.
    pub(crate) encounter_music: std::sync::Mutex<
        std::collections::HashMap<String, swtor_world::music::EncounterMusicSpec>,
    >,
    /// Cached attitude of an NPC record to the player's side, keyed like
    /// `area_enemies`: (hostile, aggressive).
    pub(crate) attitudes: std::sync::Mutex<std::collections::HashMap<(String, bool), (bool, bool)>>,
}

/// Whether the player is on the Empire's side: their origin story's
/// (`OPENHERO_CLASS`, the character played), not their combat style's, so a
/// Jedi Knight fighting in a Sith style is still a Republic character the
/// Jedi do not attack. With no character, the class loadout decides.
fn empire_player(loadout: &str) -> bool {
    let origin = viewer::run_env::var("OPENHERO_CLASS").ok();
    let side = origin.as_deref().and_then(|class| match class {
        "jedi_consular" => Some("republic"),
        "sith_inquisitor" | "agent" | "imperial_agent" => Some("empire"),
        other => fmt_swtor::cnv::class_faction(other),
    });
    match side {
        Some(side) => side == "empire",
        None => swtor_world::arsenal::class_kit(loadout).is_empire(),
    }
}

/// Cached combat specification for one live area enemy `npc.*` record.
pub(crate) struct AreaEnemySpec {
    pub(crate) fight: swtor_world::arsenal::NpcFight,
    pub(crate) aggro_cm: i32,
    pub(crate) friend_aggro_cm: i32,
    pub(crate) reach_cm: i32,
    pub(crate) dual_wielding: bool,
    /// The melee weapon the enemy carries, for how it avoids attacks.
    pub(crate) blade: sim::Blade,
}

/// The melee weapon a set of weapon meshes holds, for how its holder
/// avoids attacks. A melee item with a blade colour, or whose model is a
/// lightsaber, counts as a lightsaber.
pub(crate) fn blade_of_meshes(weapons: &swtor_world::appearance::WeaponMeshes) -> sim::Blade {
    match &weapons.melee {
        Some(path) if weapons.blade.is_some() || path.to_ascii_lowercase().contains("saber") => {
            sim::Blade::Lightsaber
        }
        Some(_) => sim::Blade::Melee,
        None => sim::Blade::None,
    }
}

/// The melee weapon a class's weapon setup holds.
pub(crate) fn blade_of_class(weapon: swtor_world::arsenal::Weapon) -> sim::Blade {
    use swtor_world::arsenal::Weapon as W;
    match weapon {
        W::Lightsaber | W::DualLightsabers | W::DoubleBladedLightsaber => sim::Blade::Lightsaber,
        _ => sim::Blade::None,
    }
}

/// Placed area NPC entities awaiting hostility check and `Brain::swtor` wiring.
#[derive(Resource, Default)]
pub(crate) struct PendingAreaEnemies {
    pub(crate) queue: Vec<(Entity, viewer::model::Spawner)>,
    pub(crate) encounter_groups: std::collections::HashMap<u64, u32>,
    pub(crate) next_group: u32,
    pub(crate) armed_count: usize,
    pub(crate) logged_summary: bool,
    /// Placed NPCs a mission has the player defeat that stand peaceful
    /// until then (their faction is friendly), with the names a kill task
    /// may give them (spawner, encounter, NPC record): Callef, who talks
    /// first. [`wake_mission_targets`] arms one when its task comes up.
    pub(crate) dormant: Vec<(Entity, viewer::model::Spawner, [String; 3])>,
    /// Queued again by [`wake_mission_targets`]: armed as a mission's
    /// target whatever their faction, and set on the player at once.
    pub(crate) forced: std::collections::HashSet<Entity>,
}

impl PendingAreaEnemies {
    pub(crate) fn group_for(&mut self, encounter_instance: Option<u64>) -> Option<u32> {
        let inst = encounter_instance?;
        if let Some(&group) = self.encounter_groups.get(&inst) {
            return Some(group);
        }
        self.next_group = self.next_group.saturating_add(1).max(1);
        let group = self.next_group;
        self.encounter_groups.insert(inst, group);
        Some(group)
    }
}

impl Armory {
    /// The player's kit for a class and discipline, read the first time one is
    /// asked for: its abilities, the string table's names for them, and the
    /// clips their own effect scripts name. `None` when it was built before.
    pub(crate) fn player_kit(
        &self,
        install: &tor_vfs::Install,
        class: swtor_world::arsenal::ClassKit,
        discipline: &str,
        level: u8,
        utilities: Option<[u8; 8]>,
    ) -> Option<std::sync::Arc<swtor_world::arsenal::Kit>> {
        // `255` in every tier marks the callers that keep every utility, so
        // they share one cache entry rather than colliding with a picked set.
        let key = (
            class.advanced,
            discipline.to_string(),
            level,
            utilities.unwrap_or([255; 8]),
        );
        if let Ok(kits) = self.player.lock()
            && let Some(kit) = kits.get(&key)
        {
            return Some(kit.clone());
        }
        let source = swtor_world::catalog::InstallSource {
            catalog: &self.catalog,
            install,
        };
        let kit = std::sync::Arc::new(swtor_world::arsenal::player_kit_with_utilities(
            &source,
            &self.tables,
            &self.keys,
            class,
            Some(discipline),
            level,
            utilities.as_ref(),
        ));
        register_aura_texts(install, &kit.aura_texts);
        let refs: Vec<_> = kit.name_refs.to_vec();
        let lang = active_lang();
        if let Ok(mut names) = GAME_NAMES.lock() {
            names.get_or_insert_with(Default::default).extend(
                swtor_world::abilities::localized_names(install, &lang, &refs),
            );
        }
        if let Ok(mut descs) = GAME_DESCRIPTIONS.lock() {
            descs.get_or_insert_with(Default::default).extend(
                swtor_world::abilities::localized_descriptions(install, &lang, &refs),
            );
        }
        ABILITY_META_EPOCH.fetch_add(1, std::sync::atomic::Ordering::Release);
        if let Some(table) = &self.actions {
            register_kit_clips(
                install,
                &self.catalog,
                &source,
                table,
                &kit,
                weapon_of(class),
            );
        }
        if let Ok(mut kits) = self.player.lock() {
            kits.insert(key, kit.clone());
        }
        Some(kit)
    }
}

/// The action table's weapon value for a class's kit (`Saber`, `DualSaber`,
/// `Polearm`, `Rifle`, `BFG`, `Pistol`, `DualPistol`).
pub(crate) fn weapon_of(class: swtor_world::arsenal::ClassKit) -> &'static str {
    use swtor_world::arsenal::Weapon;
    match class.weapon {
        Weapon::Lightsaber => "Saber",
        Weapon::DualLightsabers => "DualSaber",
        Weapon::DoubleBladedLightsaber => "Polearm",
        Weapon::BlasterRifle | Weapon::SniperRifle => "Rifle",
        Weapon::AssaultCannon => "BFG",
        Weapon::BlasterPistol => "Pistol",
        Weapon::DualBlasterPistols => "DualPistol",
    }
}

/// Gives the effect runner each of a kit's abilities' scripts, with the
/// clips their caster animations can play, and gives the body driver the
/// ability's stun and knockdown animations. Answers how many abilities have
/// a caster clip.
pub(crate) fn register_kit_clips(
    install: &tor_vfs::Install,
    catalog: &swtor_world::catalog::PrototypeCatalog,
    source: &swtor_world::catalog::InstallSource,
    table: &fmt_swtor::aam::ActionTable,
    kit: &swtor_world::arsenal::Kit,
    weapon: &str,
) -> usize {
    let mut named = 0;
    for (def, name) in &kit.abilities {
        // Extract `PlayStunAnim` and knockdown actions from the ability's `epp`
        // scripts so stuns and knockdowns play their authored SWTOR animations.
        if let Ok(rec_fields) = catalog.fields_by_name(install, name) {
            let ability = swtor_world::abilities::Ability::from_record(name, &rec_fields)
                .with_effects(source);
            let scripts: Vec<String> = ability_script_selection(&rec_fields.fields, &ability, source)
                .into_iter()
                .map(|(s, _, _)| s)
                .collect();
            'script_scan: for script_name in &scripts {
                let Ok(sfields) = catalog.fields_by_name(install, script_name) else {
                    continue;
                };
                let parsed = fmt_swtor::gom::epp::read(&sfields.fields);
                for act in &parsed.actions {
                    let low = act.action.to_ascii_lowercase();
                    if low.contains("knockdown") || low.contains("knock_down") {
                        viewer_bodies::driven::set_ability_knockdown(def.id);
                    }
                    if let Some(kind) =
                        swtor_world::clipset::IncapKind::from_action_name(&act.action)
                    {
                        viewer_bodies::driven::set_ability_stun(def.id, kind);
                        break 'script_scan;
                    }
                }
            }
        }
        if register_script_plans(install, catalog, source, Some(table), def.id, name, weapon) {
            named += 1;
        }
    }
    named
}

/// A file from `data/combat`, found in the working folder or beside the
/// program.
pub(crate) fn combat_setting(name: &str) -> Option<String> {
    let path = swtor_world::preset::beside_program(std::path::PathBuf::from(format!(
        "data/combat/{name}"
    )));
    std::fs::read_to_string(path).ok()
}

#[derive(Resource, Clone)]
pub(crate) struct ParsedAreaCache(pub(crate) std::sync::Arc<swtor_world::areas::ParsedArea>);

/// Named times inside one loading step, printed as one `perf:` line at its
/// end. A step whose total is surprising then says which phase grew, instead
/// of leaving it inside the total.
pub(crate) struct Marks {
    pub(crate) started: std::time::Instant,
    pub(crate) last: std::time::Instant,
    pub(crate) parts: Vec<(&'static str, f64)>,
}

impl Marks {
    pub(crate) fn new() -> Self {
        let now = std::time::Instant::now();
        Self {
            started: now,
            last: now,
            parts: Vec::new(),
        }
    }

    /// Records the time since the previous mark under this name.
    pub(crate) fn mark(&mut self, name: &'static str) {
        let now = std::time::Instant::now();
        self.parts
            .push((name, now.duration_since(self.last).as_secs_f64() * 1000.0));
        self.last = now;
    }

    pub(crate) fn line(&self, what: &str) -> String {
        let parts: Vec<String> = self
            .parts
            .iter()
            .map(|(name, ms)| format!("{name} {ms:.0} ms"))
            .collect();
        format!(
            "perf: {what} took {:.0} ms in all ({})",
            self.started.elapsed().as_secs_f64() * 1000.0,
            parts.join(", ")
        )
    }
}

pub(crate) fn open_or_shared_install(
    commands: &mut Commands,
    shared: Option<&viewer::SharedInstall>,
) -> Option<std::sync::Arc<tor_vfs::Install>> {
    if let Some(shared) = shared {
        return Some(shared.0.clone());
    }
    let started = std::time::Instant::now();
    let root = tor_vfs::Install::find()?;
    let install = std::sync::Arc::new(tor_vfs::Install::open(&root).ok()?);
    info!(
        "perf: Install::open took {:.1} ms",
        started.elapsed().as_secs_f64() * 1000.0
    );
    commands.insert_resource(viewer::SharedInstall(install.clone()));
    Some(install)
}

/// Logs how long each step of an area's start-up took (marks 0..5 between
/// `load_animations`, `load_area_play` + `arm`, `prepare_missions`, `setup`
/// and `show_model`).
pub(crate) fn perf_mark<const N: usize>(
    mut last: Local<Option<std::time::Instant>>,
    mut since: bevy::ecs::system::ResMut<StartupClock>,
) {
    let _ = &mut last;
    let now = std::time::Instant::now();
    if N > 0
        && let Some(t) = since.0
    {
        let step = [
            "",
            "load_animations",
            "load_area_play + arm",
            "prepare_missions",
            "setup",
            "show_model",
        ][N];
        info!(
            "perf: start-up step {step} took {:.0} ms",
            (now - t).as_secs_f64() * 1000.0
        );
    }
    since.0 = Some(now);
}

/// When the last start-up step ended (`perf_mark`).
#[derive(Resource, Default)]
pub(crate) struct StartupClock(pub(crate) Option<std::time::Instant>);

/// The record catalog being built on a worker (`start_catalog_build`). While
/// it is present, an area's start-up waits for it with the loading screen
/// drawing, instead of building it again on the main thread.
#[derive(Resource)]
pub(crate) struct CatalogBuild(
    pub(crate) bevy::tasks::Task<std::sync::Arc<swtor_world::catalog::PrototypeCatalog>>,
);

pub(crate) fn start_catalog_build(
    commands: &mut Commands,
    install: std::sync::Arc<tor_vfs::Install>,
) {
    let task = bevy::tasks::AsyncComputeTaskPool::get().spawn(async move {
        let started = std::time::Instant::now();
        let catalog = std::sync::Arc::new(swtor_world::catalog::PrototypeCatalog::with_abilities(
            &install,
        ));
        info!(
            "perf: PrototypeCatalog::with_abilities took {:.1} ms (on a worker)",
            started.elapsed().as_secs_f64() * 1000.0
        );
        catalog
    });
    commands.insert_resource(CatalogBuild(task));
}

pub(crate) type ClipsTask =
    bevy::tasks::Task<Option<(Result<viewer_bodies::PreparedClips, String>, Vec<String>)>>;

/// The run's clips being read on a worker (`viewer_bodies::prepare_clips`).
#[derive(Resource)]
pub(crate) struct ClipsBuild(pub(crate) ClipsTask);

/// Hands the clips to `load_animations` once their worker is done.
pub(crate) fn finish_clips_build(mut commands: Commands, build: Option<ResMut<ClipsBuild>>) {
    let Some(mut build) = build else { return };
    if let Some(answer) = bevy::tasks::block_on(bevy::tasks::poll_once(&mut build.0)) {
        info!("perf: ClipsBuild finished on worker");
        commands.insert_resource(viewer_bodies::PreparedAnimations(answer));
        commands.remove_resource::<ClipsBuild>();
    }
}

/// Ability sounds read on a worker: the banks, the layers of each script
/// sound event, and every sound file's Ogg bytes (or `None` where it could
/// not be read).
pub(crate) struct SoundsRead {
    pub(crate) banks: std::sync::Arc<swtor_world::sfx::SoundBanks>,
    pub(crate) events: Vec<(String, Vec<swtor_world::sfx::EventLayer>)>,
    pub(crate) combat_events: Vec<(String, Vec<swtor_world::sfx::SoundRef>)>,
    pub(crate) files: Vec<(swtor_world::sfx::SoundRef, Option<Vec<u8>>)>,
    pub(crate) started: std::time::Instant,
}

#[derive(Resource)]
pub(crate) struct SoundsBuild(pub(crate) bevy::tasks::Task<Result<SoundsRead, String>>);

/// The abilities whose sounds are read once the area is up.
#[derive(Resource)]
pub(crate) struct PendingSounds {
    pub(crate) install: std::sync::Arc<tor_vfs::Install>,
    pub(crate) catalog: std::sync::Arc<swtor_world::catalog::PrototypeCatalog>,
    pub(crate) wanted: Vec<(play::AbilityId, String)>,
}

/// Starts the sound worker when no area is loading.
pub(crate) fn start_pending_sounds(
    mut commands: Commands,
    pending: Option<Res<PendingSounds>>,
    ui_banks: (
        Option<Res<crate::ui_sound::UiBanksLoad>>,
        Option<Res<viewer_music::sfx::SfxBanks>>,
    ),
    loading: (
        Option<Res<AreaLoad>>,
        Option<Res<PendingAreaBuild>>,
        Option<Res<RevealArea>>,
    ),
) {
    let Some(pending) = pending else { return };
    // The start-up bank read is still running: wait for it, and then reuse it.
    if ui_banks.0.is_some() {
        return;
    }
    if loading.0.is_some() || loading.1.is_some() || loading.2.is_some() {
        return;
    }
    start_sounds_build(
        &mut commands,
        pending.install.clone(),
        pending.catalog.clone(),
        pending.wanted.clone(),
        ui_banks.1.map(|b| b.0.clone()),
    );
    commands.remove_resource::<PendingSounds>();
}

pub(crate) fn start_sounds_build(
    commands: &mut Commands,
    install: std::sync::Arc<tor_vfs::Install>,
    catalog: std::sync::Arc<swtor_world::catalog::PrototypeCatalog>,
    wanted: Vec<(play::AbilityId, String)>,
    shared_banks: Option<std::sync::Arc<swtor_world::sfx::SoundBanks>>,
) {
    let task = bevy::tasks::AsyncComputeTaskPool::get().spawn(async move {
        let started = std::time::Instant::now();
        let banks = match shared_banks {
            Some(banks) => banks,
            None => std::sync::Arc::new(swtor_world::sfx::SoundBanks::load_from_install(
                install.clone(),
            )?),
        };
        let source = swtor_world::catalog::InstallSource {
            catalog: &catalog,
            install: &install,
        };
        let mut events = Vec::new();
        let mut seen_ability = std::collections::HashSet::new();
        let mut seen_event = std::collections::HashSet::new();
        let mut seen_file = std::collections::HashSet::new();
        let mut files = Vec::new();
        for (id, name) in wanted {
            if !seen_ability.insert(id) {
                continue;
            }
            for event in ability_sound_events(&install, &catalog, &source, &name) {
                let key = event.to_ascii_lowercase();
                if !seen_event.insert(key.clone()) {
                    continue;
                }
                let layers = decode_fx_plan(banks.event_layers(&event));
                for l in &layers {
                    for s in &l.choices {
                        if seen_file.insert(*s) {
                            files.push((*s, banks.ogg(&install, *s).ok()));
                        }
                    }
                }
                events.push((key, layers));
            }
        }
        // Preload verified built-in combat and footstep Wwise events (up to 16
        // variants each) so clashes, deflections, saber ignite/hum/extinguish,
        // bodyfalls, and footsteps have full SWTOR variation with zero decode hitch.
        let mut combat_events = Vec::new();
        for &ev_name in swtor_world::combat_audio::ALL_COMBAT_EVENTS {
            let mut refs = Vec::new();
            for s in banks.event(ev_name).into_iter().flatten().take(16) {
                if !refs.contains(&s) {
                    refs.push(s);
                }
                if seen_file.insert(s) {
                    files.push((s, banks.ogg(&install, s).ok()));
                }
            }
            if !refs.is_empty() {
                combat_events.push((ev_name.to_ascii_lowercase(), refs));
            }
        }
        Ok(SoundsRead {
            banks,
            events,
            combat_events,
            files,
            started,
        })
    });
    commands.insert_resource(SoundsBuild(task));
}

/// Turns the worker's sound files into audio sources and gives each ability
/// its sounds, once the worker is done.
pub(crate) fn finish_sounds_build(
    mut commands: Commands,
    build: Option<ResMut<SoundsBuild>>,
    mut sounds: ResMut<viewer_music::sfx::AbilitySounds>,
    mut audio: ResMut<Assets<AudioSource>>,
    mut game: ResMut<Game>,
) {
    let _slow = SlowSystem::new("finish_sounds_build");
    let Some(mut build) = build else { return };
    let Some(answer) = bevy::tasks::block_on(bevy::tasks::poll_once(&mut build.0)) else {
        return;
    };
    commands.remove_resource::<SoundsBuild>();
    let read = match answer {
        Ok(read) => read,
        Err(error) => return game.log.push(format!("sounds: {error}")),
    };
    for (s, ogg) in read.files {
        if sounds.files.contains_key(&s) {
            continue;
        }
        let handle = match ogg {
            Some(ogg) => Some(audio.add(AudioSource { bytes: ogg.into() })),
            None => {
                sounds.failed += 1;
                None
            }
        };
        sounds.files.insert(s, handle);
    }
    for (key, layers) in read.events {
        if sounds.fx_layers.contains_key(&key) {
            continue;
        }
        let fx_layers: Vec<viewer_music::sfx::CachedFxLayer> = layers
            .into_iter()
            .filter_map(|meta| {
                let choices: Vec<Handle<AudioSource>> = meta
                    .choices
                    .into_iter()
                    .filter_map(|s| sounds.files.get(&s).cloned().flatten())
                    .collect();
                (!choices.is_empty()).then(|| viewer_music::sfx::CachedFxLayer {
                    path: meta.path,
                    choices,
                    repeat: meta.repeat,
                    delay: meta.delay_ms as f32 / 1000.0,
                    fade_in: meta.fade_in_ms as f32 / 1000.0,
                })
            })
            .collect();
        sounds.fx_layers.insert(key, fx_layers);
    }
    for (ev_key, refs) in read.combat_events {
        let handles: Vec<Handle<AudioSource>> = refs
            .into_iter()
            .filter_map(|s| sounds.files.get(&s).cloned().flatten())
            .collect();
        if !handles.is_empty() {
            sounds.by_event.insert(ev_key, handles);
        }
    }
    let voiced = sounds.fx_layers.values().filter(|l| !l.is_empty()).count();
    let line = format!(
        "sounds: {voiced} script sound events, {} sound files read in {:.1} s on a worker{}",
        sounds.files.values().filter(|h| h.is_some()).count(),
        read.started.elapsed().as_secs_f32(),
        if sounds.failed > 0 {
            format!(", {} could not be read", sounds.failed)
        } else {
            String::new()
        }
    );
    println!("{line}");
    game.log.push(line);
    commands.insert_resource(viewer_music::sfx::SfxBanks(read.banks));
}

/// Each of an area's spawners' conversation (as `area_spawners_from` lists
/// them), looked up on a worker during the loading screen: the walk took
/// seconds of `show_area`'s frame.
#[derive(Resource)]
pub(crate) struct SpawnerWalk {
    pub(crate) area_id: String,
    pub(crate) conversations: Vec<Option<String>>,
    /// Each spawner's on-screen NPC name, in the same order.
    pub(crate) screen_names: Vec<Option<String>>,
    /// Each spawner's vendor packages (`npcVendorPackages`), in the same order.
    pub(crate) vendor_packages: Vec<Vec<String>>,
    /// Whether each spawner offers equipment repair (`npcVendorRepair`), in the same order.
    pub(crate) vendor_repair: Vec<bool>,
    /// The creature spawners' heads, resolved on the worker too.
    pub(crate) heads: std::sync::Arc<viewer::appearance::Heads>,
    /// The music bank and the area's zone music (by the area's name), read
    /// on the worker too; the build takes them.
    pub(crate) music: std::sync::Mutex<Option<PrefetchedMusic>>,
}

/// The music bank and an area's zone music, read on a worker.
pub(crate) struct PrefetchedMusic {
    pub(crate) area_name: String,
    pub(crate) bank: Result<swtor_world::music::MusicBank, String>,
    pub(crate) zone: Option<swtor_world::music::ZoneMusic>,
}

/// The on-screen names of the NPCs `spawners` place, in order: each string
/// table they use read once.
pub(crate) fn screen_names(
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
        let Ok(entries) = fmt_swtor::stb::read(&bytes) else {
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
pub(crate) fn spawner_vendor_info(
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

#[derive(Resource)]
pub(crate) struct SpawnerWalkBuild(pub(crate) bevy::tasks::Task<SpawnerWalk>);

pub(crate) fn start_spawner_walk(
    mut commands: Commands,
    parsed: Option<Res<ParsedAreaCache>>,
    catalog: Option<Res<viewer::SharedCatalog>>,
    install: Option<Res<viewer::SharedInstall>>,
    area_play: Option<Res<AreaPlay>>,
    area_lighting: Option<Res<AreaLighting>>,
) {
    let (Some(parsed), Some(catalog), Some(install)) = (parsed, catalog, install) else {
        return;
    };
    let sky: Vec<String> = area_lighting
        .as_deref()
        .map(|l| l.sky_anchors.keys().cloned().collect())
        .unwrap_or_default();
    let (parsed, catalog, install) = (parsed.0.clone(), catalog.0.clone(), install.0.clone());
    // The looks of the NPCs by the arrival point, and their materials,
    // wait until `AreaGeometryBuild` finishes (`PendingLookPrefetch`) so
    // the two heavy workers do not spike RAM and I/O at the same time.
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
        commands.insert_resource(PendingLookPrefetch {
            parsed: parsed.clone(),
            catalog: catalog.clone(),
            install: install.clone(),
            arrival: Vec3::from(arrival) * viewer::model::GR2_TO_METRES,
        });
    }
    // The area's models and meshes, on a worker of their own.
    {
        let (parsed, catalog, install) = (parsed.clone(), catalog.clone(), install.clone());
        let task = bevy::tasks::AsyncComputeTaskPool::get()
            .spawn(async move { build_area_geometry(&parsed, &catalog, &install, sky) });
        commands.insert_resource(AreaGeometryBuild(task));
    }
    let area_name = area_play
        .as_deref()
        .map(|play| play.area.name.clone())
        .filter(|_| viewer_music::music_enabled());
    let task = bevy::tasks::AsyncComputeTaskPool::get().spawn(async move {
        let started = std::time::Instant::now();
        let spawners = swtor_world::spawners::area_spawners_from(&parsed).1;
        let conversations = spawners
            .iter()
            .map(|s| catalog.conversation_spec_for_spawner(&install, s).ok())
            .collect();
        let screen_names = screen_names(&catalog, &install, &spawners);
        let mut vendor_packages = Vec::with_capacity(spawners.len());
        let mut vendor_repair = Vec::with_capacity(spawners.len());
        for s in &spawners {
            let (pkgs, repair) = spawner_vendor_info(&catalog, &install, s);
            vendor_packages.push(pkgs);
            vendor_repair.push(repair);
        }
        let head_index = viewer::appearance::head_index(&install);
        let heads = std::sync::Arc::new(viewer::appearance::creature_heads(
            &install,
            &catalog,
            head_index.as_ref().ok(),
            &spawners,
        ));
        info!(
            "perf: spawner walk ({} spawners) took {:.0} ms on a worker",
            spawners.len(),
            started.elapsed().as_secs_f64() * 1000.0
        );
        // The bank is read and the zone's music found here (~35 ms of the
        // arrival's frame otherwise).
        let music = area_name.map(|area_name| {
            let bank = swtor_world::music::MusicBank::load(&install);
            let zone = bank.as_ref().ok().and_then(|bank| {
                swtor_world::music::zone_music_for_area(&install, &catalog, &area_name, bank)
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
            heads,
            music: std::sync::Mutex::new(music),
        }
    });
    commands.insert_resource(SpawnerWalkBuild(task));
}

/// NPC looks read and their materials decoded on a worker for the creature
/// spawners within the NPC stream radius (and 10 m more) of the arrival
/// point: a superset of the ones `show_area` dresses up front.
#[derive(Resource)]
pub(crate) struct LookPrefetch {
    pub(crate) area_id: String,
    pub(crate) looks: std::collections::HashMap<String, Result<viewer_bodies::AreaLook, String>>,
    pub(crate) libraries: Vec<(swtor_world::materials::Library, usize)>,
    pub(crate) jobs: usize,
    /// The looks' heads and hands, painted on the worker.
    pub(crate) skins: Vec<viewer::materials::PreparedSkin>,
    /// The images for the libraries' maps, mips and all.
    pub(crate) images: Vec<((usize, bool), Image)>,
    /// Worker-built skinned meshes, cloth simulations, and weapon meshes for
    /// the arrival's looks, keyed by spawner name.
    pub(crate) prepared: std::collections::HashMap<String, viewer_bodies::PreparedNpcGeometry>,
    /// The saved character's materials, skins and images, for the player.
    pub(crate) player: Option<viewer_bodies::PlayerPrefetch>,
}

#[derive(Resource)]
pub(crate) struct LookPrefetchBuild(pub(crate) bevy::tasks::Task<LookPrefetch>);

/// Queued arguments for `start_look_prefetch`, held until `AreaGeometryBuild`
/// finishes so heavy geometry and NPC-look decoding do not spike RAM together.
#[derive(Resource)]
pub(crate) struct PendingLookPrefetch {
    pub(crate) parsed: std::sync::Arc<swtor_world::areas::ParsedArea>,
    pub(crate) catalog: std::sync::Arc<swtor_world::catalog::PrototypeCatalog>,
    pub(crate) install: std::sync::Arc<tor_vfs::Install>,
    pub(crate) arrival: Vec3,
}

/// Runs `work` on every item, the items shared between the cores at this
/// thread's own priority. The results come back in no set order.
fn each_on_a_core<T: Send, R: Send>(items: Vec<T>, work: impl Fn(T) -> R + Sync) -> Vec<R> {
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

pub(crate) fn start_look_prefetch(
    commands: &mut Commands,
    parsed: std::sync::Arc<swtor_world::areas::ParsedArea>,
    catalog: std::sync::Arc<swtor_world::catalog::PrototypeCatalog>,
    install: std::sync::Arc<tor_vfs::Install>,
    arrival: Vec3,
) {
    let radius = npc_stream_radius() + 10.0;
    let task = bevy::tasks::AsyncComputeTaskPool::get().spawn(async move {
        let started = std::time::Instant::now();
        let spawners = swtor_world::spawners::area_spawners_from(&parsed).1;
        let near: Vec<&viewer::model::Spawner> = spawners
            .iter()
            .filter(|s| s.kind == viewer::model::SpawnerKind::Creature)
            .filter(|s| Vec3::from(s.position).distance_squared(arrival) <= radius * radius)
            .collect();
        let mut looks = std::collections::HashMap::new();
        let mut near_by_key = std::collections::HashMap::new();
        for spawner in near {
            let key = crate::area_stream::spawner_look_key(spawner);
            near_by_key.entry(key.clone()).or_insert(spawner);
            looks
                .entry(key)
                .or_insert_with(|| viewer_bodies::read_area_look(&install, &catalog, spawner));
        }
        // The animation sets the arrival needs, each on a worker of its own:
        // the player's body type and the nearby NPCs'. Built once for the
        // run, they cost the loading screen rather than the arrival's frame.
        let mut body_types: Vec<String> = looks
            .values()
            .filter_map(|l| l.as_ref().ok())
            .map(|look| look.outfit.body_type.clone())
            .collect();
        body_types.extend(viewer_bodies::saved_player_body_type(&install));
        body_types.sort();
        body_types.dedup();
        viewer_bodies::prefetch_body_sets(install.clone(), body_types);
        let jobs: Vec<_> = looks
            .values()
            .filter_map(|l| l.as_ref().ok())
            .flat_map(|look| look.material_jobs())
            .collect();
        let libraries = viewer_bodies::decode_look_materials(&install, &jobs);
        // Their heads and hands painted, and their maps' images built, here
        // too, as the streamer's worker does for the NPCs it reads: painting a
        // head took about 300 ms of the arrival's frame.
        // Each look on a core of its own.
        let read_ms = started.elapsed().as_secs_f64() * 1000.0;
        let skins: Vec<_> = each_on_a_core(
            looks.values().filter_map(|l| l.as_ref().ok()).collect(),
            |look| viewer_bodies::prepare_look_skins(&install, look),
        )
        .into_iter()
        .flatten()
        .collect();
        let skins_ms = started.elapsed().as_secs_f64() * 1000.0;
        let maps: Vec<_> = libraries.iter().flat_map(|(lib, _)| lib.maps()).collect();
        let images = viewer::materials::prebuild_images(&maps);
        let player = viewer_bodies::prefetch_saved_player(&install, &catalog);
        let empty_mesh_keys = std::collections::HashSet::new();
        let player_ms = started.elapsed().as_secs_f64() * 1000.0;
        let prepared: std::collections::HashMap<_, _> = each_on_a_core(
            looks
                .iter_mut()
                .filter_map(|(key, l)| Some((key, l.as_mut().ok()?)))
                .collect(),
            |(key, look)| {
                viewer_bodies::prefetch_look_models(&install, look);
                let geo =
                    viewer_bodies::prepare_npc_geometry(&install, look, &empty_mesh_keys).ok()?;
                Some((key.clone(), geo))
            },
        )
        .into_iter()
        .flatten()
        .collect();
        drop(near_by_key);
        let all_ms = started.elapsed().as_secs_f64() * 1000.0;
        info!(
            "perf: {} NPC looks ({} prepared) and {} materials read in {all_ms:.0} ms on a worker \
             (looks and materials {read_ms:.0} ms, skins {:.0} ms, player and images {:.0} ms, \
             models {:.0} ms)",
            looks.len(),
            prepared.len(),
            jobs.len(),
            skins_ms - read_ms,
            player_ms - skins_ms,
            all_ms - player_ms,
        );
        LookPrefetch {
            area_id: parsed.area_id.clone(),
            looks,
            libraries,
            jobs: jobs.len(),
            skins,
            images,
            prepared,
            player,
        }
    });
    commands.insert_resource(LookPrefetchBuild(task));
}

pub(crate) fn finish_look_prefetch(
    mut commands: Commands,
    build: Option<ResMut<LookPrefetchBuild>>,
) {
    let Some(mut build) = build else { return };
    if let Some(done) = bevy::tasks::block_on(bevy::tasks::poll_once(&mut build.0)) {
        commands.insert_resource(done);
        commands.remove_resource::<LookPrefetchBuild>();
    }
}

pub(crate) fn finish_spawner_walk(mut commands: Commands, build: Option<ResMut<SpawnerWalkBuild>>) {
    let Some(mut build) = build else { return };
    if let Some(walk) = bevy::tasks::block_on(bevy::tasks::poll_once(&mut build.0)) {
        commands.insert_resource(walk);
        commands.remove_resource::<SpawnerWalkBuild>();
    }
}

/// An area's own models: the area, its placements, and the problems met.
pub(crate) type AreaModels = (
    fmt_swtor::area::Area,
    Vec<viewer::model::Placed>,
    Vec<String>,
);

/// The area's own models and its placeables' models, read, and every unique
/// model's meshes built (tangents and all), on a worker during the loading
/// screen. `show_area` takes them instead of building them in the arrival's
/// frame, which no frame then waits on.
#[derive(Resource, Default)]
pub(crate) struct AreaGeometry {
    pub(crate) area_id: String,
    pub(crate) models: Option<Result<AreaModels, String>>,
    pub(crate) placeables: Option<(Vec<viewer::model::Placed>, Vec<String>)>,
    pub(crate) placeable_placements: Option<Vec<swtor_world::placeables::PlaceablePlacement>>,
    /// Each unique model's meshes, by the model's address.
    pub(crate) submeshes: std::collections::HashMap<usize, Vec<viewer::model::ModelMesh>>,
    /// The area's spawners and its placeables' records, read here so the
    /// arrival's frame does not read them again.
    pub(crate) spawners: Option<Vec<viewer::model::Spawner>>,
    pub(crate) infos: Option<Vec<swtor_world::placeables::PlaceableInfo>>,
    /// The area's `.hms` terrain tiles, decoded.
    pub(crate) terrain: Option<TerrainTiles>,
    /// The terrain's material textures and layer arrays, decoded, when the
    /// area has terrain.
    pub(crate) terrain_pixels: Option<(
        crate::area_stream::TerrainMaterialPixels,
        Option<crate::area_stream::TerrainLayerPixels>,
    )>,
    /// The area's placed cutscene stages, read.
    pub(crate) stages: Option<Result<Vec<swtor_world::cutscene::PlacedStage>, String>>,
    /// The terrain tiles' meshes and splat weights, made.
    pub(crate) terrain_built: Option<Vec<crate::area_stream::BuiltTile>>,
    /// The placeables that travel a looping path, by where they stand.
    pub(crate) loops: Option<Vec<([f32; 3], swtor_world::placeables::PathLoop)>>,
    /// The creature patrol and ambient wander routes resolved for this area.
    pub(crate) patrols: Option<Vec<swtor_world::patrols::NpcPatrolRoute>>,
    /// The placements' parts and what the player walks on, made from the
    /// area's models followed by its placeables', as `show_area` places them.
    pub(crate) walk: Option<WalkMade>,
}

/// The parts of an area's placements and its walking collision, made on the
/// loading screen's worker.
pub(crate) struct WalkMade {
    /// How many placements they were made from.
    pub(crate) placed: usize,
    /// The skybox rooms left out of the collision (lower case).
    pub(crate) sky: Vec<String>,
    pub(crate) parts: Vec<swtor_world::areas::PlacedPart>,
    pub(crate) collision: viewer::collision::Collision,
    /// Exact `walkable` collider index in `collision.instance_map` for each
    /// placement index `0..placed`, or `None` if excluded/empty.
    pub(crate) collider_map: Vec<Option<usize>>,
    /// Whether the terrain's tiles are in the collision too.
    pub(crate) with_terrain: bool,
}

/// What `swtor_world::terrain::area_tiles_from` reads.
pub(crate) type TerrainTiles = Result<
    (
        fmt_swtor::area::Area,
        Vec<swtor_world::terrain::PlacedTile>,
        Vec<String>,
    ),
    String,
>;

#[derive(Resource)]
pub(crate) struct AreaGeometryBuild(pub(crate) bevy::tasks::Task<AreaGeometry>);

fn build_area_geometry(
    parsed: &swtor_world::areas::ParsedArea,
    catalog: &swtor_world::catalog::PrototypeCatalog,
    install: &tor_vfs::Install,
    sky: Vec<String>,
) -> AreaGeometry {
    let started = std::time::Instant::now();
    let mut models = swtor_world::areas::area_models_from(install, parsed);
    let spawners = swtor_world::spawners::area_spawners_from(parsed).1;
    let source = swtor_world::catalog::InstallSource { catalog, install };
    let (placeable_models, placeable_placements, placeable_problems) =
        swtor_world::placeables::placeable_models_with_placements(install, &source, &spawners);
    let mut placeables = (placeable_models, placeable_problems);
    let infos = swtor_world::placeables::placeable_infos(&source, &spawners);
    // Each placeable's record is read to find a looping path (0.1-0.2 s of
    // the arrival's frame on Tython).
    let loops = swtor_world::placeables::placeable_loops(&source, &spawners, &parsed.area.paths);
    let patrols = swtor_world::patrols::area_npc_patrols(&source, &spawners, &parsed.area.paths);
    let terrain = swtor_world::terrain::area_tiles_from(parsed);
    let terrain_pixels = terrain
        .as_ref()
        .is_ok_and(|(_, tiles, _)| !tiles.is_empty())
        .then(|| {
            (
                crate::area_stream::terrain_material_pixels(install, &parsed.area_id),
                crate::area_stream::terrain_layer_pixels(install, &parsed.area_id),
            )
        });
    let stages = swtor_world::cutscene::area_stages(install, &parsed.area_id);
    // Half the cores, as the rest of this worker (the loading screen's own
    // frames slowed with all of them).
    let terrain_built = terrain.as_ref().ok().map(|(_, tiles, _)| {
        let workers = std::thread::available_parallelism()
            .map(|p| p.get())
            .unwrap_or(4);
        crate::area_stream::build_terrain_tiles(tiles, (workers / 2).max(1))
    });
    let mut seen = std::collections::HashSet::new();
    let unique: Vec<std::sync::Arc<fmt_swtor::gr2::Model>> = models
        .as_ref()
        .map(|(_, placed, _)| placed.iter())
        .into_iter()
        .flatten()
        .chain(placeables.0.iter())
        .filter(|p| seen.insert(std::sync::Arc::as_ptr(&p.model) as usize))
        .map(|p| p.model.clone())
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
                        let Some(model) = unique.get(i) else { break };
                        out.push((
                            std::sync::Arc::as_ptr(model) as usize,
                            viewer::model::submeshes(model),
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
    // The parts and walking collision `show_area` makes from the area's
    // models and then its placeables' (0.15-0.2 s of the arrival's frame).
    // The placeables join the area's placements for a moment, in the order
    // `show_area` puts them, and go back to their own list after.
    let walk = models.as_mut().ok().map(|(_, all, _)| {
        let own = all.len();
        all.append(&mut placeables.0);
        let parts = viewer::model::placed_parts(install, &all);
        let (mut collision, collider_map) =
            crate::area_stream::walk_collision(install, &all, &parts, &|room| {
                sky.iter().any(|s| s.as_str() == room)
            });
        let mut with_terrain = false;
        if let Ok((_, tiles, _)) = &terrain
            && !tiles.is_empty()
        {
            collision.add_terrain_tiles(tiles);
            with_terrain = true;
        }
        let placed = all.len();
        placeables.0 = all.split_off(own);
        WalkMade {
            placed,
            sky: sky.clone(),
            parts,
            collision,
            collider_map,
            with_terrain,
        }
    });
    info!(
        "perf: area geometry ({} placeables, {} unique models) read and built in {:.0} ms on a worker",
        placeables.0.len(),
        unique.len(),
        started.elapsed().as_secs_f64() * 1000.0
    );
    AreaGeometry {
        area_id: parsed.area_id.clone(),
        models: Some(models),
        placeables: Some(placeables),
        placeable_placements: Some(placeable_placements),
        submeshes,
        spawners: Some(spawners),
        infos: Some(infos),
        terrain: Some(terrain),
        terrain_pixels,
        stages: Some(stages),
        terrain_built,
        loops: Some(loops),
        patrols: Some(patrols),
        walk,
    }
}

pub(crate) fn finish_area_geometry(
    mut commands: Commands,
    build: Option<ResMut<AreaGeometryBuild>>,
    pending_looks: Option<Res<PendingLookPrefetch>>,
) {
    let start_pending = |commands: &mut Commands, pending: Option<Res<PendingLookPrefetch>>| {
        if let Some(pending) = pending {
            start_look_prefetch(
                commands,
                pending.parsed.clone(),
                pending.catalog.clone(),
                pending.install.clone(),
                pending.arrival,
            );
            commands.remove_resource::<PendingLookPrefetch>();
        }
    };
    let Some(mut build) = build else {
        start_pending(&mut commands, pending_looks);
        return;
    };
    if let Some(done) = bevy::tasks::block_on(bevy::tasks::poll_once(&mut build.0)) {
        commands.insert_resource(done);
        commands.remove_resource::<AreaGeometryBuild>();
        start_pending(&mut commands, pending_looks);
    }
}

/// Hands the catalog to the run once its worker is done.
pub(crate) fn finish_catalog_build(mut commands: Commands, build: Option<ResMut<CatalogBuild>>) {
    let Some(mut build) = build else { return };
    if let Some(catalog) = bevy::tasks::block_on(bevy::tasks::poll_once(&mut build.0)) {
        commands.insert_resource(viewer::SharedCatalog(catalog));
        commands.remove_resource::<CatalogBuild>();
    }
}

pub(crate) fn build_or_shared_catalog(
    commands: &mut Commands,
    shared: Option<&viewer::SharedCatalog>,
    install: &tor_vfs::Install,
) -> std::sync::Arc<swtor_world::catalog::PrototypeCatalog> {
    if let Some(shared) = shared {
        return shared.0.clone();
    }
    let started = std::time::Instant::now();
    let catalog = std::sync::Arc::new(swtor_world::catalog::PrototypeCatalog::with_abilities(
        install,
    ));
    info!(
        "perf: PrototypeCatalog::with_abilities took {:.1} ms",
        started.elapsed().as_secs_f64() * 1000.0
    );
    commands.insert_resource(viewer::SharedCatalog(catalog.clone()));
    catalog
}

/// Reads the fight's abilities from the install (on a worker, see
/// [`ArmBuild`]): both player class kits and
/// the practice foes' records, then arms the player with the chosen loadout
/// and each practice foe with its record's own abilities and health. With
/// no install, the stand-in abilities stay.
pub(crate) fn prepare_arm(
    install: std::sync::Arc<tor_vfs::Install>,
    catalog: std::sync::Arc<swtor_world::catalog::PrototypeCatalog>,
    loadout: usize,
    discipline: String,
    player_level: Option<u8>,
    utilities: [u8; 8],
) -> ArmPrep {
    let started = std::time::Instant::now();
    let mut log: Vec<String> = Vec::new();
    let source = swtor_world::catalog::InstallSource {
        catalog: &catalog,
        install: &install,
    };
    let (tables, problems) = swtor_world::combat::Tables::read(&source);
    for problem in problems {
        log.push(format!("abilities: {problem}"));
    }
    match tables.shield.first() {
        Some(row) => {
            let tiers: Vec<String> = tables
                .shield
                .tiers
                .iter()
                .map(|(tier, row)| format!("{tier}: {:.0}%", row.melee_absorb * 100.0))
                .collect();
            log.push(format!(
                "shields: a hit is avoided {:.0}% of the time against melee and ranged and {:.0}% against tech and Force, and a shielded one absorbs {} of it (tier: share)",
                row.melee_chance * 100.0,
                row.tech_chance * 100.0,
                tiers.join(", ")
            ));
        }
        None => log.push("shields: the install's shield table was not read".into()),
    }
    match (tables.rating.at(100), tables.rating.max()) {
        (Some(hundred), Some(last)) => log.push(format!(
            "ratings: an item rating of 100 buys {:.0} in a stat, {:.0} in bonus damage and {:.0} in bonus healing, and the install's curve ends at {:.0}, {:.0} and {:.0}",
            hundred.stat, hundred.damage, hundred.healing, last.stat, last.damage, last.healing
        )),
        _ => log.push("ratings: the install's rating curves were not read".into()),
    }
    let keys = combat_setting("standard_keys.txt")
        .and_then(|text| swtor_world::combat::Keys::parse(&text).ok())
        .unwrap_or_default();
    let practice =
        match combat_setting("practice.txt").map(|t| swtor_world::arsenal::Practice::parse(&t)) {
            Some(Ok(practice)) => practice,
            Some(Err(error)) => {
                log.push(format!("data/combat/practice.txt: {error}"));
                swtor_world::arsenal::Practice::default()
            }
            None => swtor_world::arsenal::Practice::default(),
        };
    let mut marks = Marks::new();
    marks.mark("tables");
    // The loadout the player has now, and its class. Every other class's kit
    // is built if the options screen asks for one (`Armory::player_kit`),
    // because reading them all cost 1.8 s of the launch.
    let class = kit_of(
        input::options::LOADOUTS[loadout.min(input::options::LOADOUTS.len() - 1)].0,
        &discipline,
    );
    marks.mark("player kits");
    let mut foes = std::collections::HashMap::new();
    for record in FOE_LOOKS_MELEE.iter().chain(FOE_LOOKS_RANGED.iter()) {
        match catalog.fields_by_name(&install, record) {
            Ok(fields) => {
                let fight =
                    swtor_world::arsenal::npc_fight(&source, &tables, &keys, &fields, &practice);
                let aggro = fmt_swtor::gom::known::Npc::from_fields(&fields)
                    .aggro_package
                    .as_deref()
                    .and_then(fmt_swtor::gom::known::aggro_radius_metres)
                    .unwrap_or(fmt_swtor::gom::known::STANDARD_AGGRO_RADIUS_METRES);
                for problem in &fight.kit.problems {
                    log.push(format!("abilities: {record}: {problem}"));
                }
                log.push(format!(
                    "abilities: {record}: level {}, {} health, armour {}%",
                    fight.level,
                    fight.max_hp / 100,
                    fight.armour as f32 / 10.0
                ));
                foes.insert(record.to_string(), (fight, (aggro * 100.0) as i32));
            }
            Err(error) => log.push(format!("abilities: {record}: {error}")),
        }
    }
    marks.mark("foe kits");
    for (fight, _) in foes.values() {
        register_aura_texts(&install, &fight.kit.aura_texts);
    }
    // The foes' abilities' names, from the game's string table. The player's
    // kit reads its own when it is built.
    let refs: Vec<_> = foes
        .values()
        .flat_map(|(fight, _)| fight.kit.name_refs.iter().cloned())
        .collect();
    let lang = active_lang();
    let named = swtor_world::abilities::localized_names(&install, &lang, &refs);
    if let Ok(mut names) = GAME_NAMES.lock() {
        names.get_or_insert_with(Default::default).extend(named);
    }
    let described = swtor_world::abilities::localized_descriptions(&install, &lang, &refs);
    if let Ok(mut descs) = GAME_DESCRIPTIONS.lock() {
        descs.get_or_insert_with(Default::default).extend(described);
    }
    ABILITY_META_EPOCH.fetch_add(1, std::sync::atomic::Ordering::Release);
    marks.mark("names");
    // Each of the foes' abilities' own clips, from its effect scripts. The
    // player's kit registers its own when it is built.
    let mut action_table = None;
    match swtor_world::actions::table(&install, swtor_world::actions::HUMANOID_ACTIONS) {
        Ok(table) => {
            for (record, (fight, _)) in &foes {
                let weapon = if FOE_LOOKS_RANGED.contains(&record.as_str()) {
                    "Rifle"
                } else {
                    "Saber"
                };
                register_kit_clips(&install, &catalog, &source, &table, &fight.kit, weapon);
            }
            action_table = Some(table);
        }
        Err(error) => log.push(format!("abilities: no action table: {error}")),
    }
    marks.mark("clips");
    // Every enemy record, for the spawner's list.
    let enemies = spawner::EnemyList {
        records: spawner::enemy_records(&catalog),
    };
    // Faction attitude table from `chrFactionPackagesPrototype`, used to tell
    // hostile area enemies apart from friendly NPCs.
    let factions = match catalog.fields_by_name(
        &install,
        fmt_swtor::gom::known::CHR_FACTION_PACKAGES_PROTOTYPE,
    ) {
        Ok(fields) => fmt_swtor::gom::known::FactionTable::from_fields(&fields),
        Err(error) => {
            log.push(format!("factions: {error}"));
            fmt_swtor::gom::known::FactionTable::default()
        }
    };
    let armory = Armory {
        player: std::sync::Mutex::new(std::collections::HashMap::new()),
        foes,
        practice,
        tables,
        keys,
        actions: action_table,
        catalog,
        factions,
        area_enemies: std::sync::Mutex::new(std::collections::HashMap::new()),
        encounter_delays: std::sync::Mutex::new(std::collections::HashMap::new()),
        encounter_music: std::sync::Mutex::new(std::collections::HashMap::new()),
        attitudes: std::sync::Mutex::new(std::collections::HashMap::new()),
    };
    // The player's own kit, read now: the fight it is armed for starts before
    // any options screen is opened. An area arms the player at the
    // character's own level (`arm`), so that kit is the one read when the
    // loading screen says the level: read there, it was 0.7-1 s of the
    // loading screen's frame.
    let level = player_level.unwrap_or(armory.practice.level);
    let armed = armory.player_kit(&install, class, &discipline, level, Some(utilities));
    marks.mark("player kit");

    // Each ability's sounds, from its effect scripts. Reading the sound files
    // of every class's kit cost 5 s of the launch, and only the kit in hand
    // and the foes can play one, so a loadout switch reads its sounds when it
    // arms them (`swap_loadout`).
    // The sound files are read and converted on a worker (`SoundsBuild`):
    // seconds of work the area does not wait for. They join the player's
    // abilities when ready.
    let mut wanted: Vec<(play::AbilityId, String)> = Vec::new();
    if let Some(kit) = &armed {
        wanted.extend(
            kit.abilities
                .iter()
                .map(|(def, name)| (def.id, name.clone())),
        );
    }
    for (fight, _) in armory.foes.values() {
        wanted.extend(
            fight
                .kit
                .abilities
                .iter()
                .map(|(def, name)| (def.id, name.clone())),
        );
    }
    // Started once the area is up (`start_pending_sounds`): run beside the
    // area's build, the reading competed with it for the disk and the cores
    // and slowed it by seconds.
    let sounds = PendingSounds {
        install: install.clone(),
        catalog: armory.catalog.clone(),
        wanted,
    };
    marks.mark("sounds");
    ArmPrep {
        armory,
        armed_count: armed.as_ref().map_or(0, |kit| kit.abilities.len()),
        enemies,
        sounds,
        log,
        marks: marks.line("arm"),
        started,
        install,
        loadout,
        discipline,
    }
}

/// What [`prepare_arm`] read, for [`arm`] to hand out.
pub(crate) struct ArmPrep {
    pub(crate) armory: Armory,
    pub(crate) armed_count: usize,
    pub(crate) enemies: spawner::EnemyList,
    pub(crate) sounds: PendingSounds,
    pub(crate) log: Vec<String>,
    pub(crate) marks: String,
    pub(crate) started: std::time::Instant,
    pub(crate) install: std::sync::Arc<tor_vfs::Install>,
    pub(crate) loadout: usize,
    pub(crate) discipline: String,
}

/// The fight's abilities being read on a worker while the loading screen is
/// up: done in [`arm`]'s frame, the reading froze the loading screen for
/// about a second (Korriban: 1.0 s, of it 0.6 s the player's kit).
#[derive(Resource)]
pub(crate) struct ArmBuild(pub(crate) bevy::tasks::Task<ArmPrep>);

/// [`ArmBuild`]'s answer, waiting for [`arm`].
#[derive(Resource)]
pub(crate) struct ArmReady(pub(crate) std::sync::Mutex<Option<ArmPrep>>);

/// Starts [`ArmBuild`] once an area is loading and the catalog is ready.
pub(crate) fn start_arm_build(
    mut commands: Commands,
    load: Option<Res<AreaLoad>>,
    build: Option<Res<ArmBuild>>,
    ready: Option<Res<ArmReady>>,
    shared_install: Option<Res<viewer::SharedInstall>>,
    shared_catalog: Option<Res<viewer::SharedCatalog>>,
    game: Res<Game>,
) {
    if load.is_none() || build.is_some() || ready.is_some() {
        return;
    }
    let (Some(install), Some(catalog)) = (shared_install, shared_catalog) else {
        return;
    };
    let (install, catalog) = (install.0.clone(), catalog.0.clone());
    let loadout = game.menu.gameplay.loadout;
    let discipline = game.menu.gameplay.discipline_key().to_string();
    let utilities = game.menu.gameplay.utilities;
    let level = game.player_level;
    info!("perf: ArmBuild started (loadout={loadout}, discipline={discipline})");
    commands.insert_resource(ArmBuild(bevy::tasks::AsyncComputeTaskPool::get().spawn(
        async move { prepare_arm(install, catalog, loadout, discipline, Some(level), utilities) },
    )));
}

/// Hands [`ArmBuild`]'s answer to [`arm`].
pub(crate) fn finish_arm_build(mut commands: Commands, build: Option<ResMut<ArmBuild>>) {
    let Some(mut build) = build else { return };
    if let Some(prep) = bevy::tasks::block_on(bevy::tasks::poll_once(&mut build.0)) {
        info!(
            "perf: ArmBuild finished in {:.1} ms",
            prep.started.elapsed().as_secs_f64() * 1000.0
        );
        commands.insert_resource(ArmReady(std::sync::Mutex::new(Some(prep))));
        commands.remove_resource::<ArmBuild>();
    }
}

/// Arms the player with the chosen loadout and each practice foe with its
/// record's own abilities and health, from [`ArmReady`] when the worker read
/// them, else reading them here. With no install, the stand-in abilities
/// stay.
pub(crate) fn arm(
    mut commands: Commands,
    shared_install: Option<Res<viewer::SharedInstall>>,
    shared_catalog: Option<Res<viewer::SharedCatalog>>,
    ready: Option<Res<ArmReady>>,
    mut game: ResMut<Game>,
    armed: Option<Res<Armory>>,
    area: Option<Res<viewer::AreaPlay>>,
) {
    let ready = ready.and_then(|r| r.0.lock().ok().and_then(|mut p| p.take()));
    commands.remove_resource::<ArmReady>();
    // A later area of the same run (`area_switch`): the abilities were read
    // once; the player takes them up again from the armory kept.
    if ready.is_none()
        && let (Some(armory), Some(install)) = (armed.as_deref(), shared_install.as_deref())
    {
        let loadout = game.menu.gameplay.loadout;
        let discipline = game.menu.gameplay.discipline_key().to_string();
        let level = area.is_some().then_some(game.player_level);
        arm_player(&mut game, armory, &install.0, loadout, &discipline, level);
        arm_foes(&mut game, armory, &install.0);
        return;
    }
    let prep = match ready {
        Some(prep) => prep,
        None => {
            let Some(install) = open_or_shared_install(&mut commands, shared_install.as_deref())
            else {
                game.log
                    .push("abilities: no game install, so the stand-in abilities stay".into());
                return;
            };
            let catalog =
                build_or_shared_catalog(&mut commands, shared_catalog.as_deref(), &install);
            let loadout = game.menu.gameplay.loadout;
            let discipline = game.menu.gameplay.discipline_key().to_string();
            let utilities = game.menu.gameplay.utilities;
            prepare_arm(install, catalog, loadout, discipline, None, utilities)
        }
    };
    let ArmPrep {
        armory,
        armed_count,
        enemies,
        sounds,
        log,
        marks,
        started,
        install,
        loadout,
        discipline,
    } = prep;
    game.log.extend(log);
    commands.insert_resource(enemies);
    commands.insert_resource(sounds);
    let level = area.is_some().then_some(game.player_level);
    arm_player(&mut game, &armory, &install, loadout, &discipline, level);
    arm_foes(&mut game, &armory, &install);
    let line = format!(
        "abilities: {armed_count} player abilities and {} foe kits read in {:.1} s",
        armory.foes.len(),
        started.elapsed().as_secs_f32()
    );
    println!("{line}");
    game.log.push(line);
    info!("{marks}");
    commands.insert_resource(armory);
}

/// Finds the seconds into a caster animation clip when `trigger_id` fires,
/// using the humanoid `anim_library.mph` event track and `.jba` clip length.
/// Finds the seconds into a caster animation clip when `trigger_id` fires for
/// a specific actor body type (e.g. `"bmn"`, `"bfn"`, `"bma"`), synthesizing
/// built-in `*BEGIN` (`0`), `*END` (`1`), and `blendout` (`2`) notes when absent
/// from `anim_library.mph`.
pub(crate) fn clip_trigger_times_for_body(
    install: &tor_vfs::Install,
    body_type: &str,
    clip_candidates: &[String],
    trigger_id: u32,
) -> Vec<f32> {
    let folder = swtor_world::clips::body_folder(install, body_type)
        .or_else(|| swtor_world::clips::body_folder(install, "bmn"))
        .unwrap_or_else(|| "/resources/anim/humanoid/bmnnew".to_string());
    let Some(lib) = swtor_world::clips::library(install, &folder) else {
        return Vec::new();
    };
    for clip_name in clip_candidates {
        let jba_path = format!("{folder}/{}.jba", clip_name.trim_end_matches(".jba"));
        let length = install
            .read(&jba_path)
            .and_then(Result::ok)
            .and_then(|bytes| fmt_swtor::jba::read(&bytes).ok())
            .map(|c| c.length)
            .unwrap_or(1.0);
        if let Some(events) = lib.events_for(clip_name) {
            let fracs: Vec<f32> = events
                .iter()
                .filter(|ev| ev.id == trigger_id)
                .map(|ev| ev.start.clamp(0.0, 1.0))
                .collect();
            if !fracs.is_empty() {
                return fracs.into_iter().map(|f| f * length).collect();
            }
        }
        // Synthesize built-in AnimMetadataSpec clip event IDs (0=*BEGIN, 1=*END, 2=blendout).
        match trigger_id {
            0 => return vec![0.0],
            1 => return vec![length],
            2 => return vec![(length * 0.85).max(0.0)],
            _ => {}
        }
    }
    Vec::new()
}

pub(crate) fn clip_trigger_times(
    install: &tor_vfs::Install,
    clip_candidates: &[String],
    trigger_id: u32,
) -> Vec<f32> {
    clip_trigger_times_for_body(install, "bmn", clip_candidates, trigger_id)
}

/// Gives the effect runner an ability's scripts. Answers whether any of
/// them plays a caster clip.
pub(crate) fn register_script_plans(
    install: &tor_vfs::Install,
    catalog: &swtor_world::catalog::PrototypeCatalog,
    source: &swtor_world::catalog::InstallSource,
    table: Option<&fmt_swtor::aam::ActionTable>,
    id: AbilityId,
    name: &str,
    weapon: &str,
) -> bool {
    let plans = ability_script_plans(install, catalog, source, table, name, weapon);
    let clips = plans.iter().any(|p| p.action_clips.iter().any(|c| !c.is_empty()));
    if std::env::var("OPENHERO_FX_LOG").is_ok() {
        let names: Vec<String> = plans
            .iter()
            .map(|p| format!("{} ({:?})", p.name, p.start))
            .collect();
        println!("ability scripts {name}: {}", names.join(", "));
    }
    viewer_bodies::fx::set_ability_scripts(id, plans);
    clips
}

/// The scripts an ability can play, with when each starts. The scripts the
/// ability plays itself start on its use and always play. The scripts its
/// effects play start on the hit or when their effect is removed, and the
/// effects' conditions decide at play time whether they play (see
/// `swtor_world::effect_program`).
pub(crate) fn ability_script_selection(
    record: &[fmt_swtor::gom::fields::Field],
    ability: &swtor_world::abilities::Ability,
    source: &swtor_world::catalog::InstallSource,
) -> Vec<(
    String,
    swtor_world::appearance_script::Start,
    Option<swtor_world::appearance_script::Gate>,
)> {
    use swtor_world::appearance_script::{Gate, Start};
    use swtor_world::effect_program::{EffectProgram, Phase};
    let program = std::sync::Arc::new(EffectProgram::from_ids(
        &ability.numbers.effect_ids,
        source,
    ));
    let mut activation: Vec<String> = fmt_swtor::gom::epp::ability_scripts(record);
    for a in &ability.appearances {
        if a.origin == swtor_world::abilities::AppearanceOrigin::Activation
            && !activation.iter().any(|s| s.eq_ignore_ascii_case(&a.script))
        {
            activation.push(a.script.clone());
        }
    }
    let mut wanted: Vec<(String, Start, Option<Gate>)> = activation
        .iter()
        .map(|s| (s.clone(), Start::Use, None))
        .collect();
    for p in program.every_play() {
        if activation.iter().any(|s| s.eq_ignore_ascii_case(&p.script)) {
            continue;
        }
        let start = match p.phase {
            Phase::Hit => Start::Hit,
            Phase::Remove => Start::End,
        };
        let gate = Gate {
            program: program.clone(),
            site: p.site,
            results: p.results.clone(),
        };
        wanted.push((p.script, start, Some(gate)));
    }
    wanted
}

/// Each script an ability plays, with every effect it can start resolved
/// once. The script runner decides at play time which steps run and when.
pub(crate) fn ability_script_plans(
    install: &tor_vfs::Install,
    catalog: &swtor_world::catalog::PrototypeCatalog,
    source: &swtor_world::catalog::InstallSource,
    table: Option<&fmt_swtor::aam::ActionTable>,
    name: &str,
    weapon: &str,
) -> Vec<swtor_world::appearance_script::ScriptPlan> {
    use fmt_swtor::gom::epp::{ActorRole, ProjectileTrajectory, Who};
    use swtor_world::appearance_script::{ScriptPlan, Start, weapon_slots};
    use swtor_world::fx::{AppearanceHold, AttachTarget, ResolvedFx};
    let Ok(fields) = catalog.fields_by_name(install, name) else {
        return Vec::new();
    };
    let ability = swtor_world::abilities::Ability::from_record(name, &fields).with_effects(source);
    let role_default_bone = |role: Option<ActorRole>| -> Option<&'static str> {
        match role? {
            ActorRole::CasterPrimaryMelee => Some("fx_saber"),
            ActorRole::CasterSecondaryMelee => Some("leftweapon"),
            ActorRole::CasterPrimaryRanged => Some("fx_muzzle"),
            ActorRole::CasterSecondaryRanged => Some("leftweapon"),
            ActorRole::TargetPrimaryMelee => Some("fx_clash"),
            _ => None,
        }
    };
    let map_who = |w: Who| match w {
        Who::Caster => AttachTarget::Caster,
        Who::Target => AttachTarget::Target,
    };
    let wanted = ability_script_selection(&fields.fields, &ability, source);
    let mut plans = Vec::new();
    for (script_name, start, gate) in wanted {
        let Ok(sf) = catalog.fields_by_name(install, &script_name) else {
            continue;
        };
        let script = fmt_swtor::gom::epp::read(&sf.fields);
        let hold = AppearanceHold {
            known: true,
            animation: script.actions.iter().any(|p| p.who == Who::Caster && !p.overlay),
            projectile: script.effects.iter().any(|o| {
                o.projectile_speed.is_some_and(|s| s > 0.01)
                    || o.projectile_constant_time.is_some_and(|t| t > 0.0)
            }),
            buff: ability.appearances.iter().any(|a| {
                a.script.eq_ignore_ascii_case(&script_name)
                    && matches!(
                        a.origin,
                        swtor_world::abilities::AppearanceOrigin::AppearanceList {
                            on_apply: true,
                            ..
                        }
                    )
            }),
        };
        let rolled_bones: Vec<(String, i64)> = script
            .rolls
            .iter()
            .filter(|r| r.var_name.eq_ignore_ascii_case("varTargetBone"))
            .flat_map(|r| r.choices.iter().cloned())
            .collect();
        let mut effects = Vec::with_capacity(script.effects.len());
        for fx in &script.effects {
            let caster_bone = fx
                .caster_bone
                .as_deref()
                .or_else(|| role_default_bone(fx.fx_caster_role));
            let target_bone = if fx.projectile_trajectory == ProjectileTrajectory::Ground {
                Some("root")
            } else {
                fx.target_bone
                    .as_deref()
                    .or_else(|| role_default_bone(fx.fx_target_role))
            };
            // An effect slot the script leaves to the default follows the
            // body the script starts on (inferred).
            let default_on_target = start != Start::Use;
            // A sound dummy has no effect graph of its own; it resolves to an
            // effect that holds only its sound nodes.
            let resolved = if swtor_world::sfx::is_sound_dummy(&fx.fx) {
                swtor_world::fx::resolve_sound_dummy(install, &fx.fx, default_on_target, &fx.params)
            } else {
                swtor_world::fx::resolve_with_params(
                    install,
                    &fx.fx,
                    default_on_target,
                    &fx.params,
                )
            }
            .or_else(|| {
                fx.projectile_speed.map(|spd| {
                    swtor_world::fx::resolve_projectile_fallback(
                        &fx.fx,
                        caster_bone.unwrap_or("fx_muzzle"),
                        target_bone.unwrap_or("vfx_aim01"),
                        spd,
                        fx.projectile_arc.unwrap_or(0.0),
                    )
                })
            });
            let Some(mut resolved) = resolved else {
                effects.push(None);
                continue;
            };
            resolved.is_looping = fx.is_looping;
            resolved.appearance_script = script_name.clone();
            resolved.appearance_hold = hold;
            resolved.projectile_start_offset = (fx.projectile_start_offset * 10.0).clamp(0.0, 20.0);
            resolved.projectile_near_distance =
                (fx.projectile_near_distance.unwrap_or(0.0) * 10.0).clamp(0.0, 40.0);
            if fx.projectile_name.is_some() {
                resolved.projectile_name = fx.projectile_name.clone();
            }
            let fx_lower = fx.fx.to_ascii_lowercase();
            if fx_lower.contains("blaster")
                || resolved.emitters.iter().any(|e| {
                    let en = e.name.to_ascii_lowercase();
                    en.contains("blaster_bolt") || en.contains("blasterbolt")
                })
            {
                resolved.is_blaster_bolt = true;
            }
            if fx.projectile_trajectory == ProjectileTrajectory::Straight {
                for arc in &mut resolved.arcs {
                    arc.arc_size = 0.0;
                }
                for m in &mut resolved.models {
                    if let Some(arc) = &mut m.arc {
                        arc.arc_size = 0.0;
                    }
                }
            }
            let speed = fx.projectile_speed.filter(|&s| s > 0.01);
            resolved.dynamic_travel_speed = speed.map(|s| s * 10.0);
            resolved.fallback_travel_time = fx
                .projectile_constant_time
                .or_else(|| speed.map(|s| (12.0 / (s * 10.0)).clamp(0.12, 1.5)));
            resolved.implicit_bindings = fx.implicit_bindings.clone();
            resolved.apply_bone_overrides(caster_bone, target_bone);
            resolved.caster_override = fx.fx_caster.map(map_who);
            resolved.target_override = fx.fx_target.map(map_who);
            if fx.fx_target == Some(Who::Target) && target_bone.is_none() {
                resolved.rolled_target_bones = rolled_bones.clone();
            }
            effects.push(Some(std::sync::Arc::new(resolved)));
        }
        let actor_role_u8 = |r: Option<ActorRole>| -> u8 {
            match r {
                Some(ActorRole::Caster) => 3,
                Some(ActorRole::Target) => 4,
                _ => 2,
            }
        };
        let carrier = |label: &str| ResolvedFx {
            name: format!("{label}:{script_name}"),
            master_name: label.to_string(),
            master_timeout: 0.5,
            appearance_script: script_name.clone(),
            ..Default::default()
        };
        let voices = script
            .voice_cues
            .iter()
            .map(|vc| {
                let evt = if !vc.is_bark {
                    grunt_event_name(vc.grunt_event)?.to_string()
                } else {
                    let cnv = vc.bark_cnv.as_deref()?.trim();
                    let line = vc.bark_line?;
                    if cnv.is_empty() || line <= 0 {
                        return None;
                    }
                    let short = cnv.rsplit('.').next().unwrap_or(cnv);
                    format!("Play_vo_{short}_{line}")
                };
                let always_play = vc.always_play_sound || vc.bark_broadcast_filter == Some(1);
                let mut f = carrier("voice");
                f.voice_cues.push((evt, 0.0, actor_role_u8(vc.actor), always_play));
                Some(std::sync::Arc::new(f))
            })
            .collect();
        let weapons = script
            .weapon_events
            .iter()
            .map(|we| {
                let mut f = carrier("weapon");
                f.weapon_events.push((we.kind, 0.0));
                Some(std::sync::Arc::new(f))
            })
            .collect();
        let action_clips = script
            .actions
            .iter()
            .map(|a| match table {
                Some(t) if a.who == Who::Caster && !a.overlay => action_choices(t, &a.action, weapon),
                _ => Vec::new(),
            })
            .collect();
        plans.push(ScriptPlan {
            name: script_name.clone(),
            start,
            script,
            effects,
            voices,
            weapons,
            caster_weapons: weapon_slots(weapon),
            gate,
            action_clips,
        });
    }
    plans
}

/// The clips a caster action can play, in order of preference: the clip the
/// action table gives it, then the action's own name (often a clip's name
/// too). Each carries the table's flags for the action. `weapon` is the
/// action table's weapon value (`Saber`, `Rifle`). An action that names a
/// network state instead of a clip is resolved by the body through its own
/// networks when it plays.
pub(crate) fn action_choices(
    table: &fmt_swtor::aam::ActionTable,
    action: &str,
    weapon: &str,
) -> Vec<swtor_world::appearance_script::ClipChoice> {
    let entry = table.find(action, Some(weapon));
    let full = entry.is_some_and(|e| e.full_body || e.locked);
    let mut names: Vec<String> = Vec::new();
    names.extend(entry.and_then(|e| e.clip.clone()));
    names.push(action.to_string());
    let mut out: Vec<swtor_world::appearance_script::ClipChoice> = Vec::new();
    for clip in names {
        if out.iter().any(|c| c.clip == clip) {
            continue;
        }
        out.push(swtor_world::appearance_script::ClipChoice {
            clip,
            full_body: full,
            locked: full,
            looped: entry.is_some_and(|e| e.ambient),
            blend_in: entry.and_then(|e| e.blend_in),
            blend_out: entry.and_then(|e| e.blend_out),
        });
    }
    out
}

const MOST_FX_LAYERS: usize = 6;
const MOST_FX_CHOICES: usize = 6;

fn decode_fx_plan(layers: Vec<swtor_world::sfx::EventLayer>) -> Vec<swtor_world::sfx::EventLayer> {
    layers
        .into_iter()
        .filter(|l| !l.choices.is_empty())
        .take(MOST_FX_LAYERS)
        .map(|mut l| {
            l.choices.truncate(MOST_FX_CHOICES);
            l
        })
        .collect()
}

fn fx_gap_seconds(base_ms: f32, min_ms: f32, max_ms: f32) -> f64 {
    let (lo, hi) = (min_ms.min(max_ms), min_ms.max(max_ms));
    let spread = if hi > lo {
        let pick = viewer_music::sfx::fastrand_index(1000) as f32 / 1000.0;
        lo + (hi - lo) * pick
    } else {
        lo
    };
    f64::from((base_ms + spread).max(0.0)) / 1000.0
}

pub(crate) fn fx_3d_attenuation_at(
    world_pos: Vec3,
    source_entity: Option<EntityId>,
    min_distance: f32,
    max_distance: f32,
    cutoff_distance: f32,
    volume_outside_cones: f32,
    cam_pos: Option<Vec3>,
    bodies: &Query<(&Body, &GlobalTransform)>,
) -> f32 {
    let Some(cp) = cam_pos else {
        return 1.0;
    };
    let (sp, sfwd) = source_entity
        .and_then(|id| {
            bodies
                .iter()
                .find(|(b, _)| b.0 == id)
                .map(|(_, xf)| (xf.translation(), Some(xf.forward().as_vec3())))
        })
        .unwrap_or((world_pos, None));
    let dist = cp.distance(sp);
    let cut = if cutoff_distance > 0.1 {
        cutoff_distance
    } else if max_distance > 0.1 {
        max_distance
    } else {
        60.0
    };
    let mut atten = if dist >= cut {
        0.0
    } else if dist > min_distance {
        let span = (cut - min_distance).max(1.0);
        (1.0 - (dist - min_distance) / span).clamp(0.0, 1.0)
    } else {
        1.0
    };
    if volume_outside_cones < 0.999
        && let Some(fwd) = sfwd
    {
        let to_cam = (cp - sp).normalize_or_zero();
        let cone_t = ((fwd.normalize_or_zero().dot(to_cam) + 0.25) / 0.75).clamp(0.0, 1.0);
        atten *= volume_outside_cones + (1.0 - volume_outside_cones) * cone_t;
    }
    atten
}

/// Evaluates 3D attenuation plus line-of-sight wall/terrain audio occlusion.
#[allow(clippy::too_many_arguments)]
fn fx_3d_attenuation_with_occlusion(
    world_pos: Vec3,
    source_entity: Option<EntityId>,
    min_distance: f32,
    max_distance: f32,
    cutoff_distance: f32,
    volume_outside_cones: f32,
    cam_pos: Option<Vec3>,
    bodies: &Query<(&Body, &GlobalTransform)>,
    collision: Option<&swtor_world::collision::Collision>,
) -> f32 {
    let base = fx_3d_attenuation_at(
        world_pos,
        source_entity,
        min_distance,
        max_distance,
        cutoff_distance,
        volume_outside_cones,
        cam_pos,
        bodies,
    );
    if base <= 0.001 {
        return base;
    }
    let (Some(cp), Some(coll)) = (cam_pos, collision) else {
        return base;
    };
    if coll.is_empty() {
        return base;
    }
    let sp = source_entity
        .and_then(|id| {
            bodies
                .iter()
                .find(|(b, _)| b.0 == id)
                .map(|(_, xf)| xf.translation())
        })
        .unwrap_or(world_pos);
    let dist = cp.distance(sp);
    let cut = if cutoff_distance > 0.1 {
        cutoff_distance
    } else if max_distance > 0.1 {
        max_distance
    } else {
        60.0
    };
    let blocked = coll.segment_blocked(
        fmt_swtor::math::V3::new(cp.x, cp.y, cp.z),
        fmt_swtor::math::V3::new(sp.x, sp.y + 1.1, sp.z),
    );
    let occ = swtor_world::combat_audio::compute_audio_occlusion(blocked, dist, cut);
    base * occ.gain_scale
}

/// Computes Wwise-style voice priority for an incoming FX sound event.
fn classify_fx_voice_priority(
    ev: &viewer_bodies::fx::AttenuatedSoundEvent,
    player_id: Option<EntityId>,
    cam_pos: Option<Vec3>,
) -> u8 {
    use fmt_swtor::wwise::{AudioPriorityClass, effective_priority};
    let is_player = player_id.is_some() && ev.source_entity == player_id;
    let base = if is_player {
        AudioPriorityClass::PlayerAbility.base_priority()
    } else if fmt_swtor::acb::classify_bark_name(&ev.start_event).is_some() {
        AudioPriorityClass::VocalBark.base_priority()
    } else if ev.always_play || !ev.is_3d {
        AudioPriorityClass::CombatImpact.base_priority()
    } else {
        AudioPriorityClass::AbilityFx.base_priority()
    };
    let dist = match (cam_pos, ev.world_pos) {
        (Some(cp), Some(wp)) => cp.distance(wp),
        _ => 0.0,
    };
    let max_d = if ev.cutoff_distance > 0.1 {
        ev.cutoff_distance
    } else if ev.max_distance > 0.1 {
        ev.max_distance
    } else {
        50.0
    };
    effective_priority(base, dist, max_d, if is_player { -10 } else { -25 })
}

/// Computes Wwise-style voice priority for a combat or locomotion cue.
fn classify_combat_voice_priority(is_loco: bool, is_loop: bool, dist: f32, reach: f32) -> u8 {
    use fmt_swtor::wwise::{AudioPriorityClass, effective_priority};
    let base = if is_loco {
        AudioPriorityClass::NpcFoley.base_priority()
    } else if is_loop {
        AudioPriorityClass::AbilityFx.base_priority()
    } else {
        AudioPriorityClass::CombatImpact.base_priority()
    };
    effective_priority(base, dist, reach, if is_loco { -20 } else { -15 })
}

/// Lazily decoded live `.acb` combat bark handles cached per voice-set key.
#[derive(Default)]
pub(crate) struct AcbBarkCache {
    /// `voice_set -> Some(kind -> Vec<Handle<AudioSource>>)` or `None` if no
    /// `.acb` exists for that voice set in the install.
    #[allow(clippy::type_complexity)]
    sets: std::collections::HashMap<
        String,
        Option<std::collections::HashMap<fmt_swtor::acb::CombatBarkKind, Vec<Handle<AudioSource>>>>,
    >,
    /// Last bark timestamp per actor to avoid spamming overlapping barks.
    last_bark_at: std::collections::HashMap<EntityId, f64>,
}

impl AcbBarkCache {
    /// Resolves a live `.acb` combat bark `Handle<AudioSource>` for `voice_set`
    /// and `kind`, lazily loading and decoding the `.acb` from `install` on
    /// first use.
    fn resolve(
        &mut self,
        install: &tor_vfs::Install,
        audio: &mut Assets<AudioSource>,
        voice_set: &str,
        kind: fmt_swtor::acb::CombatBarkKind,
        actor: Option<EntityId>,
        now: f64,
    ) -> Option<Handle<AudioSource>> {
        if let Some(id) = actor
            && kind != fmt_swtor::acb::CombatBarkKind::Defeat
            && let Some(&prev) = self.last_bark_at.get(&id)
            && now - prev < 2.2
        {
            return None;
        }
        let key = voice_set.to_ascii_lowercase();
        let entry = self.sets.entry(key.clone()).or_insert_with(|| {
            let lang = active_lang();
            for path in swtor_world::combat_audio::acb_paths_for_voice_set(&lang, &key) {
                if let Some(Ok(bytes)) = install.read(&path)
                    && let Ok(table) = fmt_swtor::acb::OwnedAcbBarkTable::from_bytes(&bytes)
                    && !table.is_empty()
                {
                    let mut decoded: std::collections::HashMap<
                        fmt_swtor::acb::CombatBarkKind,
                        Vec<Handle<AudioSource>>,
                    > = std::collections::HashMap::new();
                    for k in [
                        fmt_swtor::acb::CombatBarkKind::Aggro,
                        fmt_swtor::acb::CombatBarkKind::LowHealth,
                        fmt_swtor::acb::CombatBarkKind::CriticalHit,
                        fmt_swtor::acb::CombatBarkKind::Defeat,
                        fmt_swtor::acb::CombatBarkKind::Taunt,
                        fmt_swtor::acb::CombatBarkKind::Attack,
                        fmt_swtor::acb::CombatBarkKind::Pain,
                        fmt_swtor::acb::CombatBarkKind::Victory,
                    ] {
                        let handles: Vec<Handle<AudioSource>> = table
                            .entries_for(k)
                            .iter()
                            .filter_map(|(_, wem)| fmt_swtor::wwise::to_ogg(wem).ok())
                            .map(|ogg| audio.add(AudioSource { bytes: ogg.into() }))
                            .collect();
                        if !handles.is_empty() {
                            decoded.insert(k, handles);
                        }
                    }
                    if !decoded.is_empty() {
                        return Some(decoded);
                    }
                }
            }
            None
        });
        let map = entry.as_ref()?;
        let list = map.get(&kind)?;
        if list.is_empty() {
            return None;
        }
        if let Some(id) = actor {
            self.last_bark_at.insert(id, now);
        }
        let pick = viewer_music::sfx::fastrand_index(list.len());
        Some(list[pick].clone())
    }
}

/// Attempts to make room for an incoming voice when at `MOST_SOUNDS` by
/// stealing the lowest-priority active voice. Returns `true` if a slot is
/// available (either already below cap or after stealing).
fn ensure_voice_slot(
    commands: &mut Commands,
    active_voices: &mut Vec<(Entity, u8, f32, f64, bool)>,
    count: &mut usize,
    incoming_priority: u8,
    incoming_gain: f32,
) -> bool {
    if *count < viewer_music::sfx::MOST_SOUNDS {
        return true;
    }
    let Some(victim) =
        viewer_music::sfx::pick_victim_for_steal(active_voices, incoming_priority, incoming_gain)
    else {
        return false;
    };
    commands.entity(victim).try_despawn();
    active_voices.retain(|(e, ..)| *e != victim);
    *count = count.saturating_sub(1);
    true
}

/// Smoothly ramps volume for FX sound cues with `fade_in` and stop-event-driven `fade_out`.
#[derive(Component, Clone)]
pub(crate) struct FxSoundFade {
    pub(crate) age: f32,
    pub(crate) target_vol: f32,
    pub(crate) scaled_initial_vol: f32,
    pub(crate) fade_in: f32,
    pub(crate) fade_out: f32,
    pub(crate) stopping: bool,
    pub(crate) stop_age: f32,
}

/// Pre-applied `ScaledAudio` gain and base volume for an FX sound entity so
/// both 2D and 3D sounds divide out their initial `ScaledAudio` scale on fades.
#[derive(Component, Clone, Copy)]
pub(crate) struct FxSoundScale {
    pub(crate) base_vol: f32,
    pub(crate) scaled_initial_vol: f32,
}

/// Live per-frame 3D attenuation state for a playing FX sound.
#[derive(Component)]
pub(crate) struct FxSound3d {
    pub(crate) base_vol: f32,
    pub(crate) scaled_initial_vol: f32,
    pub(crate) world_pos: Vec3,
    pub(crate) source_entity: Option<EntityId>,
    pub(crate) min_distance: f32,
    pub(crate) max_distance: f32,
    pub(crate) cutoff_distance: f32,
    pub(crate) volume_outside_cones: f32,
}

/// Delayed FX sound waiting on `@audiostartdelay` or `_fxStartDelay`.
#[derive(Component)]
pub(crate) struct DelayedFxSound {
    pub(crate) remaining: f32,
    pub(crate) ev: viewer_bodies::fx::AttenuatedSoundEvent,
}

/// Identifies a playing FX sound or layer driver by its Wwise object path,
/// authored `stop_event`, and `source_entity` so stop events only stop matching
/// voices on that entity.
#[derive(Component)]
pub(crate) struct FxVoice {
    pub(crate) path: Vec<u32>,
    pub(crate) stop_event: String,
    pub(crate) source_entity: Option<EntityId>,
}

/// Drives one repeating or delayed Wwise layer of an FX sound event.
#[derive(Component)]
pub(crate) struct FxLayerDriver {
    pub(crate) choices: Vec<Handle<AudioSource>>,
    pub(crate) remaining: Option<u16>,
    pub(crate) gap: swtor_world::sfx::Gap,
    pub(crate) next_at: f64,
    pub(crate) current: Option<(Entity, bool, f64)>,
    pub(crate) ev: viewer_bodies::fx::AttenuatedSoundEvent,
    pub(crate) effects_volume: f32,
    pub(crate) fade_in: f32,
    pub(crate) looping_entity: bool,
}

/// Background WEM→OGG decode task for a first-time FX sound event.
#[derive(Component)]
pub(crate) struct PendingFxSound {
    pub(crate) event_key: String,
    pub(crate) ev: viewer_bodies::fx::AttenuatedSoundEvent,
    pub(crate) plan: Vec<swtor_world::sfx::EventLayer>,
    #[allow(clippy::type_complexity)]
    pub(crate) task: bevy::tasks::Task<Vec<Vec<(swtor_world::sfx::SoundRef, Option<Vec<u8>>)>>>,
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn spawn_fx_sound_entity(
    commands: &mut Commands,
    handle: Handle<AudioSource>,
    path: &[u32],
    ev: &viewer_bodies::fx::AttenuatedSoundEvent,
    effects_volume: f32,
    fade_in_override: f32,
    looping: bool,
    cam_pos: Option<Vec3>,
    bodies: &Query<(&Body, &GlobalTransform)>,
    audio_sources: &Assets<AudioSource>,
    scaled_audio: &mut Assets<viewer_music::sfx::ScaledAudio>,
) -> Option<Entity> {
    spawn_fx_sound_entity_with_meta(
        commands,
        handle,
        path,
        ev,
        effects_volume,
        fade_in_override,
        looping,
        cam_pos,
        bodies,
        audio_sources,
        scaled_audio,
        None,
        fmt_swtor::wwise::AudioPriorityClass::AbilityFx.base_priority(),
        0.0,
        false,
    )
}

#[allow(clippy::too_many_arguments)]
fn spawn_fx_sound_entity_with_meta(
    commands: &mut Commands,
    handle: Handle<AudioSource>,
    path: &[u32],
    ev: &viewer_bodies::fx::AttenuatedSoundEvent,
    effects_volume: f32,
    fade_in_override: f32,
    looping: bool,
    cam_pos: Option<Vec3>,
    bodies: &Query<(&Body, &GlobalTransform)>,
    audio_sources: &Assets<AudioSource>,
    scaled_audio: &mut Assets<viewer_music::sfx::ScaledAudio>,
    collision: Option<&swtor_world::collision::Collision>,
    priority: u8,
    started_at: f64,
    is_player: bool,
) -> Option<Entity> {
    let base_vol = (effects_volume * ev.gain).clamp(0.0, 2.0);
    if base_vol <= 0.01 {
        return None;
    }
    let is_3d = ev.is_3d && !ev.always_play && ev.world_pos.is_some();
    let initial_atten = if is_3d {
        fx_3d_attenuation_with_occlusion(
            ev.world_pos.unwrap_or(Vec3::ZERO),
            ev.source_entity,
            ev.min_distance,
            ev.max_distance,
            ev.cutoff_distance,
            ev.volume_outside_cones,
            cam_pos,
            bodies,
            collision,
        )
    } else {
        1.0
    };
    let initial_vol = (base_vol * initial_atten).clamp(0.0, 2.0);
    let fade_in = fade_in_override.max(ev.fade_in);
    let settings = if looping {
        PlaybackSettings::LOOP
    } else {
        PlaybackSettings::DESPAWN
    };
    let (mut ec, scaled_initial_vol) = if fade_in <= 0.02
        && initial_vol > 0.001
        && let Some(src) = audio_sources.get(&handle)
    {
        let scaled = scaled_audio.add(viewer_music::sfx::ScaledAudio {
            source: src.clone(),
            gain: initial_vol,
        });
        (
            commands.spawn((
                viewer_music::sfx::AbilitySound,
                viewer_music::sfx::ActiveVoiceMeta {
                    priority,
                    effective_gain: initial_vol,
                    started_at,
                    is_loop: looping,
                    is_player,
                },
                AudioPlayer(scaled),
                settings,
            )),
            initial_vol,
        )
    } else {
        let start_vol = if fade_in > 0.02 { 0.01 } else { initial_vol };
        (
            commands.spawn((
                viewer_music::sfx::AbilitySound,
                viewer_music::sfx::ActiveVoiceMeta {
                    priority,
                    effective_gain: initial_vol,
                    started_at,
                    is_loop: looping,
                    is_player,
                },
                AudioPlayer(handle),
                settings.with_volume(bevy::audio::Volume::Linear(start_vol)),
            )),
            1.0,
        )
    };
    ec.insert((
        FxVoice {
            path: path.to_vec(),
            stop_event: ev.stop_event.clone(),
            source_entity: ev.source_entity,
        },
        FxSoundScale {
            base_vol,
            scaled_initial_vol,
        },
    ));
    if fade_in > 0.02 || ev.fade_out > 0.02 {
        ec.insert(FxSoundFade {
            age: 0.0,
            target_vol: base_vol,
            scaled_initial_vol,
            fade_in,
            fade_out: ev.fade_out,
            stopping: false,
            stop_age: 0.0,
        });
    }
    if is_3d && let Some(world_pos) = ev.world_pos {
        ec.insert(FxSound3d {
            base_vol,
            scaled_initial_vol,
            world_pos,
            source_entity: ev.source_entity,
            min_distance: ev.min_distance,
            max_distance: ev.max_distance,
            cutoff_distance: ev.cutoff_distance,
            volume_outside_cones: ev.volume_outside_cones,
        });
    }
    Some(ec.id())
}

#[allow(clippy::too_many_arguments)]
fn spawn_fx_layers(
    commands: &mut Commands,
    layers: &[viewer_music::sfx::CachedFxLayer],
    ev: &viewer_bodies::fx::AttenuatedSoundEvent,
    effects_volume: f32,
    app_now: f64,
    count: &mut usize,
    active_voices: &mut Vec<(Entity, u8, f32, f64, bool)>,
    cam_pos: Option<Vec3>,
    bodies: &Query<(&Body, &GlobalTransform)>,
    audio_sources: &Assets<AudioSource>,
    scaled_audio: &mut Assets<viewer_music::sfx::ScaledAudio>,
    collision: Option<&swtor_world::collision::Collision>,
    player_id: Option<EntityId>,
) {
    use swtor_world::sfx::{Gap, Repeat};
    let priority = classify_fx_voice_priority(ev, player_id, cam_pos);
    let is_player = player_id.is_some() && ev.source_entity == player_id;
    let incoming_gain = (effects_volume * ev.gain).clamp(0.0, 2.0);
    for layer in layers {
        if layer.choices.is_empty() {
            continue;
        }
        if !ensure_voice_slot(commands, active_voices, count, priority, incoming_gain) {
            continue;
        }
        let (remaining, gap) = match layer.repeat {
            Repeat::Once => (Some(1), Gap::BackToBack),
            Repeat::Times { count: c, gap } => (Some(c.max(1)), gap),
            Repeat::Forever { gap } => (None, gap),
        };
        if remaining == Some(1) && layer.delay <= 0.01 {
            let pick = viewer_music::sfx::fastrand_index(layer.choices.len());
            if let Some(ent) = spawn_fx_sound_entity_with_meta(
                commands,
                layer.choices[pick].clone(),
                &layer.path,
                ev,
                effects_volume,
                layer.fade_in,
                false,
                cam_pos,
                bodies,
                audio_sources,
                scaled_audio,
                collision,
                priority,
                app_now,
                is_player,
            ) {
                active_voices.push((ent, priority, incoming_gain, app_now, false));
                *count += 1;
            }
            continue;
        }
        let looping_entity =
            remaining.is_none() && layer.choices.len() == 1 && gap == Gap::BackToBack;
        commands.spawn((
            FxVoice {
                path: layer.path.clone(),
                stop_event: ev.stop_event.clone(),
                source_entity: ev.source_entity,
            },
            FxLayerDriver {
                choices: layer.choices.clone(),
                remaining,
                gap,
                next_at: app_now + f64::from(layer.delay),
                current: None,
                ev: ev.clone(),
                effects_volume,
                fade_in: layer.fade_in,
                looping_entity,
            },
        ));
    }
}

fn fx_voice_matches_stop(
    voice: &FxVoice,
    stop_name: &str,
    stops: &[swtor_world::sfx::StopTarget],
    source_entity: Option<EntityId>,
) -> Option<f32> {
    if let Some(src) = source_entity
        && voice.source_entity != Some(src)
    {
        return None;
    }
    let mut matched = false;
    let mut fade_ms = 0u32;
    if !stop_name.is_empty() && voice.stop_event.eq_ignore_ascii_case(stop_name) {
        matched = true;
    }
    for s in stops {
        if voice.path.contains(&s.target) {
            matched = true;
            fade_ms = fade_ms.max(s.fade_ms);
        }
    }
    matched.then_some(fade_ms as f32 / 1000.0)
}

fn stop_fx_sound_entity(
    commands: &mut Commands,
    ent: Entity,
    fade_opt: Option<Mut<'_, FxSoundFade>>,
    scale_opt: Option<&FxSoundScale>,
    fade_out: f32,
    effects_volume: f32,
) {
    if let Some(mut fade) = fade_opt {
        let fo = fade_out.max(fade.fade_out);
        if fo > 0.02 {
            fade.stopping = true;
            fade.fade_out = fo;
        } else {
            commands.entity(ent).try_despawn();
        }
    } else if fade_out > 0.02 {
        commands.entity(ent).try_insert(FxSoundFade {
            age: 0.0,
            target_vol: scale_opt.map_or_else(|| effects_volume.clamp(0.05, 2.0), |s| s.base_vol),
            scaled_initial_vol: scale_opt.map_or(1.0, |s| s.scaled_initial_vol),
            fade_in: 0.0,
            fade_out,
            stopping: true,
            stop_age: 0.0,
        });
    } else {
        commands.entity(ent).try_despawn();
    }
}

#[allow(clippy::type_complexity)]
fn apply_fx_stops(
    commands: &mut Commands,
    stop_name: &str,
    stops: &[swtor_world::sfx::StopTarget],
    source_entity: Option<EntityId>,
    fade_out_override: f32,
    effects_volume: f32,
    voices: &mut Query<(
        Entity,
        &FxVoice,
        Option<&FxLayerDriver>,
        Option<&mut FxSoundFade>,
        Option<&FxSoundScale>,
    )>,
) {
    if stop_name.is_empty() && stops.is_empty() {
        return;
    }
    let mut stop_children: Vec<(Entity, f32)> = Vec::new();
    for (ent, voice, driver_opt, fade_opt, scale_opt) in voices.iter_mut() {
        let Some(bank_fade) = fx_voice_matches_stop(voice, stop_name, stops, source_entity) else {
            continue;
        };
        let fo = fade_out_override.max(bank_fade);
        if let Some(driver) = driver_opt {
            if let Some((child_ent, _, _)) = driver.current {
                stop_children.push((child_ent, fo));
            }
            commands.entity(ent).try_despawn();
        } else {
            stop_fx_sound_entity(commands, ent, fade_opt, scale_opt, fo, effects_volume);
        }
    }
    for (child_ent, fo) in stop_children {
        if let Ok((_, _, _, fade_opt, scale_opt)) = voices.get_mut(child_ent) {
            stop_fx_sound_entity(commands, child_ent, fade_opt, scale_opt, fo, effects_volume);
        } else if fo <= 0.02 {
            commands.entity(child_ent).try_despawn();
        }
    }
}

/// Drains `viewer_bodies::fx::FxSoundQueue` and plays 3D-attenuated `_fx3DSoundList`
/// / `_fxSoundList` events through Bevy's audio player with async WEM decoding.
/// A sound event written as a start and stop pair, `Play_x,Stop_x`: the
/// two events. `None` for a single event.
pub(crate) fn split_event_pair(event: &str) -> Option<(String, String)> {
    let (start, stop) = event.split_once(',')?;
    let (start, stop) = (start.trim(), stop.trim());
    (!start.is_empty()).then(|| (start.to_string(), stop.to_string()))
}

#[allow(clippy::too_many_arguments, clippy::type_complexity)]
pub(crate) fn play_fx_sounds(
    mut commands: Commands,
    time: Res<Time>,
    mut queue: ResMut<viewer_bodies::fx::FxSoundQueue>,
    install: Option<Res<viewer::SharedInstall>>,
    banks: Option<Res<viewer_music::sfx::SfxBanks>>,
    sounds: Option<ResMut<viewer_music::sfx::AbilitySounds>>,
    world_ctx: (Option<Res<Game>>, Option<Res<viewer::Walk>>),
    mut audio: ResMut<Assets<AudioSource>>,
    mut scaled_audio: ResMut<Assets<viewer_music::sfx::ScaledAudio>>,
    cameras: Query<&GlobalTransform, With<MainCamera>>,
    bodies: Query<(&Body, &GlobalTransform)>,
    playing: Query<(Entity, Option<&viewer_music::sfx::ActiveVoiceMeta>), With<viewer_music::sfx::AbilitySound>>,
    mut voices: Query<(
        Entity,
        &FxVoice,
        Option<&FxLayerDriver>,
        Option<&mut FxSoundFade>,
        Option<&FxSoundScale>,
    )>,
    mut delayed: Query<(Entity, &mut DelayedFxSound)>,
    mut pending: Query<(Entity, &mut PendingFxSound)>,
    mut acb_barks: Local<AcbBarkCache>,
) {
    let _slow = SlowSystem::new("play_fx_sounds");
    let (game, walk) = world_ctx;
    let dt = time.delta_secs();
    let app_now = time.elapsed_secs_f64();
    let cam_pos = cameras.iter().next().map(|xf| xf.translation());
    let collision = walk.as_deref().map(|w| w.collision.as_ref());
    let player_id = game.as_deref().map(|_| PLAYER);
    for (ent, mut d) in &mut delayed {
        d.remaining -= dt;
        if d.remaining <= 0.0 {
            let mut ev = d.ev.clone();
            ev.delay = 0.0;
            queue.0.push(ev);
            commands.entity(ent).try_despawn();
        }
    }
    let tune = viewer::tune::Music::current();
    let mut active_voices: Vec<(Entity, u8, f32, f64, bool)> = playing
        .iter()
        .map(|(e, meta)| {
            let m = meta.copied().unwrap_or(viewer_music::sfx::ActiveVoiceMeta {
                priority: fmt_swtor::wwise::AudioPriorityClass::AbilityFx.base_priority(),
                effective_gain: 0.5,
                started_at: 0.0,
                is_loop: false,
                is_player: false,
            });
            (e, m.priority, m.effective_gain, m.started_at, m.is_loop)
        })
        .collect();
    let mut count = active_voices.len();

    // Poll any in-flight async FX sound decode tasks first.
    if let Some(mut sounds) = sounds {
        for (ent, mut p) in &mut pending {
            if let Some(decoded_layers) =
                bevy::tasks::futures_lite::future::block_on(bevy::tasks::poll_once(&mut p.task))
            {
                let mut cached_layers = Vec::new();
                for (meta, decoded_choices) in p.plan.iter().zip(decoded_layers) {
                    let mut choices = Vec::new();
                    for (sref, ogg_opt) in decoded_choices {
                        let handle = if let Some(existing) = sounds.files.get(&sref).cloned() {
                            existing
                        } else {
                            let h = ogg_opt.map(|ogg| audio.add(AudioSource { bytes: ogg.into() }));
                            sounds.files.insert(sref, h.clone());
                            h
                        };
                        if let Some(h) = handle {
                            choices.push(h);
                        }
                    }
                    if !choices.is_empty() {
                        cached_layers.push(viewer_music::sfx::CachedFxLayer {
                            path: meta.path.clone(),
                            choices,
                            repeat: meta.repeat,
                            delay: meta.delay_ms as f32 / 1000.0,
                            fade_in: meta.fade_in_ms as f32 / 1000.0,
                        });
                    }
                }
                if std::env::var("OPENHERO_FX_LOG").is_ok_and(|v| v == "1") {
                    eprintln!(
                        "fx sound {}: {} layer(s) decoded",
                        p.event_key,
                        cached_layers.len()
                    );
                }
                if !cached_layers.is_empty() {
                    spawn_fx_layers(
                        &mut commands,
                        &cached_layers,
                        &p.ev,
                        tune.effects_volume,
                        app_now,
                        &mut count,
                        &mut active_voices,
                        cam_pos,
                        &bodies,
                        &audio,
                        &mut scaled_audio,
                        collision,
                        player_id,
                    );
                }
                sounds.fx_layers.insert(p.event_key.clone(), cached_layers);
                commands.entity(ent).try_despawn();
            }
        }

        if queue.0.is_empty() {
            return;
        }
        let events = std::mem::take(&mut queue.0);
        let (Some(install), Some(banks)) = (install, banks) else {
            return;
        };
        for mut ev in events {
            // Some effects write their loop's start and stop as one pair
            // (`Play_…loop,Stop_…loop`): the bank knows them apart.
            if let Some((start, stop)) = split_event_pair(&ev.start_event) {
                if ev.stop_event.is_empty() {
                    ev.stop_event = stop;
                }
                ev.start_event = start;
            }
            if ev.delay > 0.01 && !ev.start_event.is_empty() {
                commands.spawn(DelayedFxSound {
                    remaining: ev.delay,
                    ev,
                });
                continue;
            }
            // Stop-only cue emitted when an FxInstance ends or is cancelled.
            if ev.start_event.is_empty() {
                if !ev.stop_event.is_empty() {
                    let stops = banks.0.event_stops(&ev.stop_event.to_ascii_lowercase());
                    apply_fx_stops(
                        &mut commands,
                        &ev.stop_event,
                        &stops,
                        ev.source_entity,
                        ev.fade_out,
                        tune.effects_volume,
                        &mut voices,
                    );
                }
                continue;
            }
            let key = ev.start_event.to_ascii_lowercase();
            let stops = banks.0.event_stops(&key);
            if !stops.is_empty() {
                apply_fx_stops(
                    &mut commands,
                    "",
                    &stops,
                    ev.source_entity,
                    ev.fade_out,
                    tune.effects_volume,
                    &mut voices,
                );
            }
            let priority = classify_fx_voice_priority(&ev, player_id, cam_pos);
            let is_player = player_id.is_some() && ev.source_entity == player_id;
            let incoming_gain = (tune.effects_volume * ev.gain).clamp(0.0, 2.0);
            if !ensure_voice_slot(&mut commands, &mut active_voices, &mut count, priority, incoming_gain) {
                continue;
            }
            // Live `.acb` combat bark resolution: when a vocal cue maps to a
            // CombatBarkKind and the speaker has a matching `.acb` voice bundle,
            // play the resolved `.acb` bark directly before falling back to `.epp` Wwise banks.
            if let Some(bark_kind) = fmt_swtor::acb::classify_bark_name(&ev.start_event) {
                let voice_set = ev.source_entity.and_then(|id| {
                    game.as_deref().and_then(|g| {
                        g.foe_records.get(&id).cloned().or_else(|| {
                            (id == PLAYER)
                                .then(|| g.menu.gameplay.discipline_key().to_ascii_lowercase())
                        })
                    })
                });
                if let Some(vs) = voice_set.as_deref()
                    && let Some(bark_handle) = acb_barks.resolve(
                        &install.0,
                        &mut audio,
                        vs,
                        bark_kind,
                        ev.source_entity,
                        app_now,
                    )
                    && let Some(ent) = spawn_fx_sound_entity_with_meta(
                        &mut commands,
                        bark_handle,
                        &[],
                        &ev,
                        tune.effects_volume,
                        0.0,
                        false,
                        cam_pos,
                        &bodies,
                        &audio,
                        &mut scaled_audio,
                        collision,
                        fmt_swtor::wwise::AudioPriorityClass::VocalBark.base_priority(),
                        app_now,
                        is_player,
                    )
                {
                    active_voices.push((
                        ent,
                        fmt_swtor::wwise::AudioPriorityClass::VocalBark.base_priority(),
                        incoming_gain,
                        app_now,
                        false,
                    ));
                    count += 1;
                    continue;
                }
            }
            if let Some(layers) = sounds.fx_layers.get(&key).cloned() {
                if !layers.is_empty() {
                    spawn_fx_layers(
                        &mut commands,
                        &layers,
                        &ev,
                        tune.effects_volume,
                        app_now,
                        &mut count,
                        &mut active_voices,
                        cam_pos,
                        &bodies,
                        &audio,
                        &mut scaled_audio,
                        collision,
                        player_id,
                    );
                }
                continue;
            }
            // Legacy/preloaded fallback for events stored only in `sounds.layers` or `sounds.by_event`.
            if let Some(layers) = sounds.layers.get(&key).filter(|l| !l.is_empty()) {
                for choices in layers {
                    if !ensure_voice_slot(&mut commands, &mut active_voices, &mut count, priority, incoming_gain) {
                        break;
                    }
                    let pick = viewer_music::sfx::fastrand_index(choices.len());
                    if let Some(ent) = spawn_fx_sound_entity_with_meta(
                        &mut commands,
                        choices[pick].clone(),
                        &[],
                        &ev,
                        tune.effects_volume,
                        0.0,
                        false,
                        cam_pos,
                        &bodies,
                        &audio,
                        &mut scaled_audio,
                        collision,
                        priority,
                        app_now,
                        is_player,
                    ) {
                        active_voices.push((ent, priority, incoming_gain, app_now, false));
                        count += 1;
                    }
                }
                continue;
            }
            if let Some(choices) = sounds.by_event.get(&key) {
                if !choices.is_empty() {
                    let pick = viewer_music::sfx::fastrand_index(choices.len());
                    if let Some(ent) = spawn_fx_sound_entity_with_meta(
                        &mut commands,
                        choices[pick].clone(),
                        &[],
                        &ev,
                        tune.effects_volume,
                        0.0,
                        false,
                        cam_pos,
                        &bodies,
                        &audio,
                        &mut scaled_audio,
                        collision,
                        priority,
                        app_now,
                        is_player,
                    ) {
                        active_voices.push((ent, priority, incoming_gain, app_now, false));
                        count += 1;
                    }
                }
                continue;
            }
            let plan = decode_fx_plan(banks.0.event_layers(&ev.start_event));
            if plan.is_empty() {
                if std::env::var("OPENHERO_FX_LOG").is_ok_and(|v| v == "1") && stops.is_empty() {
                    eprintln!("fx sound {key}: no such event in the banks");
                }
                sounds.fx_layers.insert(key, Vec::new());
                continue;
            }
            // Skip duplicate in-flight decode for the same event key.
            if pending.iter().any(|(_, p)| p.event_key == key) {
                continue;
            }
            let refs: Vec<Vec<swtor_world::sfx::SoundRef>> =
                plan.iter().map(|l| l.choices.clone()).collect();
            let install_arc = install.0.clone();
            let banks_arc = banks.0.clone();
            let task = bevy::tasks::AsyncComputeTaskPool::get().spawn(async move {
                refs.into_iter()
                    .map(|choices| {
                        choices
                            .into_iter()
                            .map(|s| (s, banks_arc.ogg(&install_arc, s).ok()))
                            .collect()
                    })
                    .collect()
            });
            commands.spawn(PendingFxSound {
                event_key: key,
                ev,
                plan,
                task,
            });
        }
    } else {
        queue.0.clear();
    }
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn drive_fx_layers(
    mut commands: Commands,
    time: Res<Time>,
    cameras: Query<&GlobalTransform, With<MainCamera>>,
    bodies: Query<(&Body, &GlobalTransform)>,
    audio: Res<Assets<AudioSource>>,
    mut scaled_audio: ResMut<Assets<viewer_music::sfx::ScaledAudio>>,
    mut drivers: Query<(Entity, &FxVoice, &mut FxLayerDriver)>,
    alive: Query<(), With<viewer_music::sfx::AbilitySound>>,
) {
    use swtor_world::sfx::Gap;
    let now = time.elapsed_secs_f64();
    let cam_pos = cameras.iter().next().map(|xf| xf.translation());
    let mut count = alive.iter().count();
    for (entity, voice, mut d) in &mut drivers {
        let mut ended_now = false;
        if let Some((sound, seen, started)) = d.current {
            if alive.contains(sound) {
                d.current = Some((sound, true, started));
            } else if seen || now - started > 2.0 {
                d.current = None;
                ended_now = true;
            }
        }
        if ended_now
            && let Gap::AfterEnd {
                base_ms,
                min_ms,
                max_ms,
            } = d.gap
        {
            d.next_at = now + fx_gap_seconds(base_ms, min_ms, max_ms);
        }
        if d.remaining == Some(0) {
            if d.current.is_none() || matches!(d.gap, Gap::StartToStart { .. }) {
                commands.entity(entity).try_despawn();
            }
            continue;
        }
        if d.looping_entity && d.current.is_some() {
            continue;
        }
        let ready = now >= d.next_at
            && match d.gap {
                Gap::StartToStart { .. } => true,
                Gap::BackToBack | Gap::AfterEnd { .. } => d.current.is_none(),
            };
        if !ready || count >= viewer_music::sfx::MOST_SOUNDS || d.choices.is_empty() {
            continue;
        }
        let pick = viewer_music::sfx::fastrand_index(d.choices.len());
        if let Some(sound) = spawn_fx_sound_entity(
            &mut commands,
            d.choices[pick].clone(),
            &voice.path,
            &d.ev,
            d.effects_volume,
            d.fade_in,
            d.looping_entity,
            cam_pos,
            &bodies,
            &audio,
            &mut scaled_audio,
        ) {
            count += 1;
            d.fade_in = 0.0;
            d.current = Some((sound, false, now));
        }
        if let Gap::StartToStart {
            base_ms,
            min_ms,
            max_ms,
        } = d.gap
        {
            d.next_at = now + fx_gap_seconds(base_ms, min_ms, max_ms);
        }
        if let Some(n) = d.remaining.as_mut() {
            *n = n.saturating_sub(1);
        }
    }
}

/// Computes the Bevy `AudioSink` linear multiplier for one FX sound entity step.
/// Returns `(sink_volume, despawn, remove_fade)`.
fn eval_fx_sound_fade_step(
    fade_opt: Option<&mut FxSoundFade>,
    sound3d_opt: Option<&FxSound3d>,
    scale_opt: Option<&FxSoundScale>,
    atten: f32,
    dt: f32,
) -> (f32, bool, bool) {
    let mut vol = sound3d_opt.map_or(1.0, |s| s.base_vol);
    let mut fade_scale = None;
    let mut remove_fade = false;
    if let Some(fade) = fade_opt {
        fade.age += dt;
        vol = fade.target_vol;
        fade_scale = Some(fade.scaled_initial_vol);
        if fade.stopping && fade.fade_out > 0.02 {
            fade.stop_age += dt;
            let fo_t = (fade.stop_age / fade.fade_out).clamp(0.0, 1.0);
            vol *= 1.0 - fo_t;
            if fo_t >= 1.0 {
                return (0.0, true, false);
            }
        } else if fade.fade_in > 0.02 && fade.age < fade.fade_in {
            vol *= (fade.age / fade.fade_in).clamp(0.0, 1.0);
        } else if fade.fade_out <= 0.02 {
            remove_fade = true;
        }
    }
    let sink_scale = fade_scale
        .or_else(|| scale_opt.map(|s| s.scaled_initial_vol))
        .or_else(|| sound3d_opt.map(|s| s.scaled_initial_vol))
        .unwrap_or(1.0)
        .max(0.001);
    ((vol * atten / sink_scale).clamp(0.0, 4.0), false, remove_fade)
}

pub(crate) fn step_fx_sound_fades(
    mut commands: Commands,
    time: Res<Time>,
    walk: Option<Res<viewer::Walk>>,
    cameras: Query<&GlobalTransform, With<MainCamera>>,
    bodies: Query<(&Body, &GlobalTransform)>,
    mut sinks: Query<(
        Entity,
        Option<&mut FxSoundFade>,
        Option<&FxSound3d>,
        Option<&FxSoundScale>,
        &mut AudioSink,
    )>,
) {
    let dt = time.delta_secs();
    let cam_pos = cameras.iter().next().map(|xf| xf.translation());
    let collision = walk.as_deref().map(|w| w.collision.as_ref());
    for (entity, fade_opt, sound3d_opt, scale_opt, mut sink) in &mut sinks {
        if fade_opt.is_none() && sound3d_opt.is_none() {
            continue;
        }
        let atten = if let Some(s3d) = sound3d_opt {
            fx_3d_attenuation_with_occlusion(
                s3d.world_pos,
                s3d.source_entity,
                s3d.min_distance,
                s3d.max_distance,
                s3d.cutoff_distance,
                s3d.volume_outside_cones,
                cam_pos,
                &bodies,
                collision,
            )
        } else {
            1.0
        };
        let (sink_vol, despawn, remove_fade) = eval_fx_sound_fade_step(
            fade_opt.map(|f| f.into_inner()),
            sound3d_opt,
            scale_opt,
            atten,
            dt,
        );
        if despawn {
            commands.entity(entity).try_despawn();
            continue;
        }
        if remove_fade {
            commands.entity(entity).try_remove::<FxSoundFade>();
        }
        sink.set_volume(bevy::audio::Volume::Linear(sink_vol));
    }
}

/// Marks a looping combat audio entity (lightsaber hum or saberlock clash loop)
/// so it can be cleanly despawned when the blade extinguishes or the lock ends.
#[derive(Component)]
pub(crate) struct CombatLoopSound {
    pub(crate) owner: EntityId,
    pub(crate) kind: viewer_bodies::driven::LoopKind,
}

/// Drains `viewer_bodies::driven::CombatSoundQueue` and plays 3D-attenuated
/// combat and footstep Wwise events (including looping saber hum and saberlock
/// clash loops).
#[allow(clippy::too_many_arguments, clippy::type_complexity)]
pub(crate) fn play_combat_sounds(
    mut commands: Commands,
    time: Res<Time>,
    mut queue: ResMut<viewer_bodies::driven::CombatSoundQueue>,
    sounds: Option<Res<viewer_music::sfx::AbilitySounds>>,
    world_ctx: (Option<Res<Game>>, Option<Res<viewer::Walk>>, Option<Res<Armory>>),
    mut music: Option<ResMut<viewer_music::MusicPlayer>>,
    mut audio_rtpc: Option<ResMut<viewer_music::sfx::CombatAudioRuntime>>,
    audio_sources: Res<Assets<AudioSource>>,
    mut scaled_audio: ResMut<Assets<viewer_music::sfx::ScaledAudio>>,
    camera: Query<&GlobalTransform, With<MainCamera>>,
    playing: Query<(Entity, Option<&viewer_music::sfx::ActiveVoiceMeta>), With<viewer_music::sfx::AbilitySound>>,
    loops: Query<(Entity, &CombatLoopSound)>,
    mut rng: Local<u64>,
    mut bags: Local<std::collections::HashMap<String, Vec<usize>>>,
    mut last_pick: Local<std::collections::HashMap<String, usize>>,
) {
    let (game, walk, armory) = world_ctx;
    // Keep MusicPlayer's encounter music catalog in sync with newly armed encounters.
    if let (Some(armory), Some(music)) = (armory.as_deref(), music.as_deref_mut())
        && let Ok(enc_map) = armory.encounter_music.lock()
        && enc_map.len() > music.encounter_catalog.len()
    {
        for (k, v) in enc_map.iter() {
            music
                .encounter_catalog
                .entry(k.clone())
                .or_insert_with(|| v.clone());
        }
    }

    // Update live Wwise RTPC, State, and Switch telemetry from combat state.
    if let (Some(game), Some(rtpc)) = (game.as_deref(), audio_rtpc.as_deref_mut()) {
        let hp_ratio = game
            .world
            .unit(PLAYER)
            .map(|u| {
                let max_hp = u.max_hp.max(1) as f32;
                (u.hp.max(0) as f32) / max_hp
            })
            .unwrap_or(1.0);
        let in_combat = game.world.in_combat(PLAYER);
        let engaged = game
            .world
            .units
            .iter()
            .filter(|u| u.id != PLAYER && u.alive() && u.in_combat)
            .count();
        let surface_tag = music
            .as_deref()
            .and_then(|m| m.zone_label.as_deref())
            .unwrap_or("");
        let surface = swtor_world::combat_audio::SurfaceMaterial::from_tag(surface_tag);
        rtpc.0
            .update_combat_telemetry(hp_ratio, in_combat, engaged, surface);
    }

    if queue.0.is_empty() {
        return;
    }
    let events = std::mem::take(&mut queue.0);
    let Some(sounds) = sounds else {
        return;
    };
    let tune = viewer::tune::Music::current();
    let app_now = time.elapsed_secs_f64();
    let ear = camera
        .single()
        .map(|t| t.translation())
        .unwrap_or(Vec3::ZERO);
    let collision = walk.as_deref().map(|w| w.collision.as_ref());
    let mut active_voices: Vec<(Entity, u8, f32, f64, bool)> = playing
        .iter()
        .map(|(e, meta)| {
            let m = meta.copied().unwrap_or(viewer_music::sfx::ActiveVoiceMeta {
                priority: fmt_swtor::wwise::AudioPriorityClass::AbilityFx.base_priority(),
                effective_gain: 0.5,
                started_at: 0.0,
                is_loop: false,
                is_player: false,
            });
            (e, m.priority, m.effective_gain, m.started_at, m.is_loop)
        })
        .collect();
    let mut count = active_voices.len();
    if *rng == 0 {
        *rng = 0x9e37_79b9_7f4a_7c15;
    }
    for ev in events {
        if let Some((owner, kind)) = ev.stop_loop {
            for (ent, tag) in &loops {
                if tag.owner == owner && tag.kind == kind {
                    commands.entity(ent).try_despawn();
                    active_voices.retain(|(e, ..)| *e != ent);
                    count = count.saturating_sub(1);
                }
            }
            if ev.event.is_empty() {
                continue;
            }
        }
        if ev.event.is_empty() {
            continue;
        }
        let key = ev.event.to_ascii_lowercase();
        let Some(choices) = sounds.by_event.get(&key) else {
            continue;
        };
        if choices.is_empty() {
            continue;
        }
        let is_loco = matches!(
            ev.event,
            swtor_world::combat_audio::FOOTSTEP_RUN
                | swtor_world::combat_audio::FOOTSTEP_WALK
                | swtor_world::combat_audio::ARMOR_FOLEY
                | swtor_world::combat_audio::BODY_LAND
        );
        let reach = if is_loco {
            tune.footstep_reach.max(1.0)
        } else {
            tune.effects_reach.max(1.0)
        };
        let loco_scale = if is_loco {
            tune.footstep_volume.clamp(0.0, 2.0)
        } else {
            1.0
        };
        let dist = ev.at.distance(ear);
        let fade = (1.0 - dist / reach).clamp(0.0, 1.0);
        let occ_scale = if let Some(coll) = collision
            && !coll.is_empty()
            && dist > 1.5
        {
            let blocked = coll.segment_blocked(
                fmt_swtor::math::V3::new(ear.x, ear.y, ear.z),
                fmt_swtor::math::V3::new(ev.at.x, ev.at.y + 1.0, ev.at.z),
            );
            swtor_world::combat_audio::compute_audio_occlusion(blocked, dist, reach).gain_scale
        } else {
            1.0
        };
        let vol =
            (tune.effects_volume * ev.gain * loco_scale * fade * fade * occ_scale).clamp(0.0, 1.5);
        if vol <= 0.0002 {
            continue;
        }
        let priority = classify_combat_voice_priority(is_loco, ev.start_loop.is_some(), dist, reach);
        if !ensure_voice_slot(&mut commands, &mut active_voices, &mut count, priority, vol) {
            continue;
        }
        // Per-event shuffle bag so every unique variant plays before any
        // repeats, and refilling a bag never immediately repeats the last pick.
        let bag = bags.entry(key.clone()).or_default();
        if bag.is_empty() {
            bag.extend(0..choices.len());
            for i in (1..bag.len()).rev() {
                *rng = rng.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
                let j = ((*rng >> 32) as usize) % (i + 1);
                bag.swap(i, j);
            }
            if bag.len() > 1 && last_pick.get(&key).copied() == bag.last().copied() {
                let last_idx = bag.len() - 1;
                bag.swap(0, last_idx);
            }
        }
        let pick = bag.pop().unwrap_or(0) % choices.len();
        last_pick.insert(key, pick);
        let handle = choices[pick].clone();
        // Match SWTOR's authored +-80 cents pitch variation and subtle gain
        // jitter on locomotion footsteps and foley so strides do not sound
        // repetitive.
        let (speed, jitter_vol) = if is_loco {
            *rng = rng.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
            let u1 = ((*rng >> 32) as f32) / (u32::MAX as f32);
            *rng = rng.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
            let u2 = ((*rng >> 32) as f32) / (u32::MAX as f32);
            let speed = 0.955 + u1 * 0.092;
            let v = (vol * (0.88 + u2 * 0.24)).clamp(0.0, 1.5);
            (speed, v)
        } else {
            (1.0, vol)
        };
        let spawned = if let Some((owner, kind)) = ev.start_loop {
            for (ent, tag) in &loops {
                if tag.owner == owner && tag.kind == kind {
                    commands.entity(ent).try_despawn();
                }
            }
            commands
                .spawn((
                    viewer_music::sfx::AbilitySound,
                    viewer_music::sfx::ActiveVoiceMeta {
                        priority,
                        effective_gain: jitter_vol,
                        started_at: app_now,
                        is_loop: true,
                        is_player: false,
                    },
                    CombatLoopSound { owner, kind },
                    AudioPlayer(handle),
                    PlaybackSettings::LOOP.with_volume(bevy::audio::Volume::Linear(jitter_vol)),
                ))
                .id()
        } else if let Some(src) = audio_sources.get(&handle) {
            let scaled = scaled_audio.add(viewer_music::sfx::ScaledAudio {
                source: src.clone(),
                gain: jitter_vol,
            });
            commands
                .spawn((
                    viewer_music::sfx::AbilitySound,
                    viewer_music::sfx::ActiveVoiceMeta {
                        priority,
                        effective_gain: jitter_vol,
                        started_at: app_now,
                        is_loop: false,
                        is_player: false,
                    },
                    AudioPlayer(scaled),
                    PlaybackSettings::DESPAWN.with_speed(speed),
                ))
                .id()
        } else {
            commands
                .spawn((
                    viewer_music::sfx::AbilitySound,
                    viewer_music::sfx::ActiveVoiceMeta {
                        priority,
                        effective_gain: jitter_vol,
                        started_at: app_now,
                        is_loop: false,
                        is_player: false,
                    },
                    AudioPlayer(handle),
                    PlaybackSettings::DESPAWN
                        .with_volume(bevy::audio::Volume::Linear(jitter_vol))
                        .with_speed(speed),
                ))
                .id()
        };
        active_voices.push((
            spawned,
            priority,
            jitter_vol,
            app_now,
            ev.start_loop.is_some(),
        ));
        count += 1;
    }
}

/// Reads the script sound events of every ability in `kit` that are not
/// read yet, turning each sound file into an audio asset once.
pub(crate) fn load_kit_sounds(
    install: &tor_vfs::Install,
    source: &swtor_world::catalog::InstallSource,
    banks: &swtor_world::sfx::SoundBanks,
    audio: &mut Assets<AudioSource>,
    sounds: &mut viewer_music::sfx::AbilitySounds,
    kit: &swtor_world::arsenal::Kit,
) {
    for (_, name) in &kit.abilities {
        for event in ability_sound_events(install, source.catalog, source, name) {
            let key = event.to_ascii_lowercase();
            if sounds.fx_layers.contains_key(&key) {
                continue;
            }
            let mut fx_layers = Vec::new();
            for meta in decode_fx_plan(banks.event_layers(&event)) {
                let mut choices = Vec::new();
                for s in meta.choices {
                    if !sounds.files.contains_key(&s) {
                        let handle = match banks.ogg(install, s) {
                            Ok(ogg) => Some(audio.add(AudioSource { bytes: ogg.into() })),
                            Err(_) => {
                                sounds.failed += 1;
                                None
                            }
                        };
                        sounds.files.insert(s, handle);
                    }
                    if let Some(h) = sounds.files[&s].clone() {
                        choices.push(h);
                    }
                }
                if !choices.is_empty() {
                    fx_layers.push(viewer_music::sfx::CachedFxLayer {
                        path: meta.path,
                        choices,
                        repeat: meta.repeat,
                        delay: meta.delay_ms as f32 / 1000.0,
                        fade_in: meta.fade_in_ms as f32 / 1000.0,
                    });
                }
            }
            sounds.fx_layers.insert(key, fx_layers);
        }
    }
}

/// Places the enemy the spawner asked for in front of the player: its kit
/// from its record, its clips and sounds, and its look. An enemy that cannot
/// be dressed (OpenHero dresses humanoids only so far) is not placed.
#[allow(clippy::too_many_arguments)]
pub(crate) fn spawn_enemy(
    mut commands: Commands,
    request: Option<Res<spawner::SpawnRequest>>,
    mut game: ResMut<Game>,
    armory: Option<Res<Armory>>,
    area: Option<Res<AreaMaterials>>,
    mut builder: Option<ResMut<TestBodyBuilder>>,
    mut walk: Option<ResMut<Walk>>,
    banks: Option<Res<viewer_music::sfx::SfxBanks>>,
    mut sounds: ResMut<viewer_music::sfx::AbilitySounds>,
    mut audio: ResMut<Assets<AudioSource>>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    mut images: ResMut<Assets<Image>>,
) {
    let Some(request) = request else { return };
    commands.remove_resource::<spawner::SpawnRequest>();
    let record = request.0.clone();
    let g = &mut *game;
    let (Some(armory), Some(area), Some(builder), Some(walk)) =
        (armory, area, builder.as_deref_mut(), walk.as_deref_mut())
    else {
        g.log
            .push("spawner: enemies can be placed only once an area is loaded".into());
        return;
    };
    let install = &area.install;
    let source = swtor_world::catalog::InstallSource {
        catalog: &armory.catalog,
        install,
    };
    let mut lap = std::time::Instant::now();
    let mut step = |what: &str| {
        if viewer_bodies::hitch_log() {
            eprintln!(
                "hitch: spawn {what} took {:.0} ms",
                lap.elapsed().as_secs_f64() * 1000.0
            );
        }
        lap = std::time::Instant::now();
    };
    let fields = match armory.catalog.fields_by_name(install, &record) {
        Ok(f) => f,
        Err(e) => {
            g.log.push(format!("spawner: {record}: {e}"));
            return;
        }
    };
    let fight = swtor_world::arsenal::npc_fight(
        &source,
        &armory.tables,
        &armory.keys,
        &fields,
        &armory.practice,
    );
    let (level, max_hp, rank) = (fight.level, fight.max_hp, fight.rank);
    let toughness = fight.toughness;
    let kit = fight.kit;
    if kit.bar.is_empty() {
        g.log.push(format!(
            "spawner: {} has no ability OpenHero can play yet",
            foe_label(&record)
        ));
        return;
    }
    let aggro = fmt_swtor::gom::known::Npc::from_fields(&fields)
        .aggro_package
        .as_deref()
        .and_then(fmt_swtor::gom::known::aggro_radius_metres)
        .unwrap_or(fmt_swtor::gom::known::STANDARD_AGGRO_RADIUS_METRES);
    // Names, clips and sounds for its abilities.
    step("kit");
    register_aura_texts(install, &kit.aura_texts);
    let english = swtor_world::abilities::english_names(install, &kit.name_refs);
    for (def, name) in &kit.abilities {
        let label = english
            .get(&def.id)
            .cloned()
            .unwrap_or_else(|| swtor_world::arsenal::display_name(name));
        remember_name(def.id, label);
    }
    step("names");
    let weapons =
        viewer::appearance::weapon_meshes_for_record(install, &builder.catalog, &fields, "bmf");
    let weapon = match (&weapons.melee, &weapons.ranged) {
        (Some(_), _) => "Saber",
        (None, Some(path)) if path.contains("rifle") => "Rifle",
        (None, Some(_)) => "Pistol",
        (None, None) => "Saber",
    };
    if let Some(table) = &armory.actions {
        for (def, name) in &kit.abilities {
            if let Ok(rec_fields) = armory.catalog.fields_by_name(install, name) {
                let ability = swtor_world::abilities::Ability::from_record(name, &rec_fields)
                    .with_effects(&source);
                let scripts: Vec<String> =
                    ability_script_selection(&rec_fields.fields, &ability, &source)
                        .into_iter()
                        .map(|(s, _, _)| s)
                        .collect();
                'script_scan: for script_name in &scripts {
                    let Ok(sfields) = armory.catalog.fields_by_name(install, script_name) else {
                        continue;
                    };
                    let parsed = fmt_swtor::gom::epp::read(&sfields.fields);
                    for act in &parsed.actions {
                        let low = act.action.to_ascii_lowercase();
                        if low.contains("knockdown") || low.contains("knock_down") {
                            viewer_bodies::driven::set_ability_knockdown(def.id);
                        }
                        if let Some(kind) =
                            swtor_world::clipset::IncapKind::from_action_name(&act.action)
                        {
                            viewer_bodies::driven::set_ability_stun(def.id, kind);
                            break 'script_scan;
                        }
                    }
                }
            }
            register_script_plans(install, &armory.catalog, &source, Some(table), def.id, name, weapon);
        }
    }
    if let Some(banks) = &banks {
        step("clips");
        load_kit_sounds(install, &source, &banks.0, &mut audio, &mut sounds, &kit);
    }
    add_kit(&mut g.world, &kit);
    step("sounds");
    // A walkable spot 4 to 12 metres from the player, or 5 metres ahead.
    let feet = walk.feet(&g.world).unwrap_or_else(|| {
        g.world
            .unit(PLAYER)
            .map_or(Vec3::ZERO, |u| to_bevy(u.position))
    });
    let ahead = Vec3::new(-g.rig.yaw.sin(), 0.0, -g.rig.yaw.cos());
    // Walk straight out from the player in 16 directions, the camera's own
    // first, and take the first spot reached. A full flood of the floor
    // (walkable_spots) took about a second, as each probe is 45 capsule steps.
    let mut directions: Vec<Vec3> = (0..16)
        .map(|k| {
            let angle = k as f32 * std::f32::consts::TAU / 16.0;
            Vec3::new(angle.sin(), 0.0, -angle.cos())
        })
        .collect();
    directions.sort_by(|a, b| b.dot(ahead).total_cmp(&a.dot(ahead)));
    let at = directions
        .iter()
        .flat_map(|dir| [6.0, 9.0, 4.5].map(|d| (*dir, d)))
        .find_map(|(dir, distance)| {
            probe_walk(&walk.collision, &walk.body, feet, dir, distance)
                .filter(|at| (4.0..=12.0).contains(&at.distance(feet)))
        })
        .unwrap_or(feet + ahead * 5.0);
    step("find a spot");
    let id = spawner::free_id(&g.world);
    let sim_at = viewer::from_bevy(at).map(|x| x.round() as i32);
    let health = max_hp;
    let mut unit = sim::Unit::new(id, health, sim_at, true);
    unit.level = level;
    unit.own_damage = own_damage(&kit);
    unit.dual_wielding = weapons.dual_wielding();
    unit.blade = blade_of_meshes(&weapons);
    unit.speed = 12;
    let mut brain = sim::ai::Brain::swtor(
        sim_at,
        kit.bar.clone(),
        swtor_world::arsenal::reach(&kit),
        (aggro * 100.0) as i32,
        None,
    );
    brain.chances = kit.chances.clone();
    brain.priorities = kit.priorities.clone();
    brain.thresholds = kit.thresholds.clone();
    brain.target_thresholds = kit.target_thresholds.clone();
    brain.attack_waves = kit.attack_waves.clone();
    unit.brain = Some(brain);
    g.world.units.push(unit);
    walk.foes.insert(
        id,
        FoeWalk {
            motion: viewer::collision::Motion {
                feet: bevy_to_area(at),
                ..Default::default()
            },
            moving: false,
            ..Default::default()
        },
    );
    let dressed =
        match viewer::appearance::appearance_for_record(install, &builder.catalog, &record) {
            Ok(appearance) => {
                step("read the look");
                dress_unit(
                    &mut commands,
                    g,
                    install,
                    &builder.catalog,
                    &mut builder.sets,
                    &mut builder.clip_names,
                    &mut builder.library,
                    &mut meshes,
                    &mut materials,
                    &mut images,
                    &record,
                    &appearance,
                    id,
                )
            }
            Err(_) => None,
        };
    step("dress");
    if dressed.is_none() {
        g.world.units.retain(|u| u.id != id);
        walk.foes.remove(&id);
        g.log.push(format!(
            "spawner: {} could not be dressed (only humanoids can be shown so far)",
            foe_label(&record)
        ));
        return;
    }
    g.foe_records.insert(id, record.clone());
    g.foe_names.insert(id, foe_label(&record));
    g.foe_levels.insert(id, level);
    g.foe_toughness.insert(id, toughness);
    // Effects gate on the rank (`IfToughness`); Champions and Bosses carry
    // Boss Immunity.
    if let Some(u) = g.world.units.iter_mut().find(|u| u.id == id) {
        u.set_rank(toughness.clamp(0, 255) as u8);
    }
    g.log.push(format!(
        "spawned {} ({:?}, level {level}, {} health, {} abilities)",
        foe_label(&record),
        rank,
        max_hp / 100,
        kit.bar.len()
    ));
}

/// Computes an enemy's `(aggro_cm, friend_aggro_cm)` from its GOM
/// `npcAggressive` and `npcAggroPackage` fields. Returns `(0, 0)` for
/// non-aggressive or `no_aggro` enemies so they only engage when attacked or
/// pulled by an encounter group peer.
pub(crate) fn area_enemy_aggro_and_friend_cm(npc: &fmt_swtor::gom::known::Npc) -> (i32, i32) {
    if npc.aggressive == Some(false) {
        return (0, 0);
    }
    match npc.aggro_package.as_deref() {
        Some(pkg) => match fmt_swtor::gom::known::aggro_package_spec(pkg) {
            Some(spec) => (
                (spec.radius_metres * 100.0).round() as i32,
                spec.friend_radius_metres
                    .map_or(0, |m| (m * 100.0).round() as i32),
            ),
            None => (0, 0),
        },
        None => (
            (fmt_swtor::gom::known::STANDARD_AGGRO_RADIUS_METRES * 100.0).round() as i32,
            0,
        ),
    }
}

/// Computes an enemy's proximity aggro radius in centimetres from its GOM
/// `npcAggressive` and `npcAggroPackage` fields. Returns `0` for non-aggressive
/// or `no_aggro` enemies so they only engage when attacked or pulled by an
/// encounter group peer.
pub(crate) fn area_enemy_aggro_cm(npc: &fmt_swtor::gom::known::Npc) -> i32 {
    area_enemy_aggro_and_friend_cm(npc).0
}

/// Whether `area_id` is The Esseles (`4611686033507370314`) or another Story Mode
/// flashpoint area when played solo. Open-world and planetary areas always
/// return `false` so their NPC HP values remain completely untouched.
pub(crate) fn is_story_mode_flashpoint(area_id: &str) -> bool {
    matches!(
        area_id.trim(),
        "4611686033507370314" // (Republic) The Esseles
            | "4611686027378771320" // (Empire) The Black Talon
            | "4611686051463571693" // (Republic) Taral V
            | "4611686051463571770" // (Republic) Maelstrom Prison
            | "4611686051284472468" // (Empire) Boarding Party
            | "4611686051983571021" // (Empire) The Foundry
            | "4611686056896931332" // Directive 7
            | "4611686053134237022" // Battle of Ilum
            | "4611686053134231191" // The False Emperor
            | "4611686348053967000" // Assault on Tython
            | "4611686298214250068" // Korriban Incursion
            | "4611686349056137002" // Depths of Manaan
            | "4611686350302787022" // Legacy of the Rakata
            | "4611686351202427000" // Blood Hunt
            | "4611686350943797003" // Battle of Rishi
    )
}

pub(crate) fn area_enemy_cache_key(
    record: &str,
    empire_player: bool,
    area_id: &str,
) -> (String, bool, bool) {
    (
        record.to_string(),
        empire_player,
        is_story_mode_flashpoint(area_id),
    )
}

/// Wires placed live area enemies to `sim::ai::Brain::swtor` once `Armory` and
/// `Walk` are ready. Friendly NPCs are left untouched as normal `AreaNpc`
/// entities; hostile NPCs receive a `sim::Unit`, `Brain::swtor`, `FoeWalk`,
/// combat abilities/clips/FX/sounds, and `Body(EntityId)` on their spawned root.
#[allow(clippy::too_many_arguments)]
pub(crate) fn arm_area_enemies(
    mut commands: Commands,
    mut pending: Option<ResMut<PendingAreaEnemies>>,
    mut game: ResMut<Game>,
    armory: Option<Res<Armory>>,
    (area, area_play): (Option<Res<AreaMaterials>>, Option<Res<AreaPlay>>),
    mut walk: Option<ResMut<Walk>>,
    banks: Option<Res<viewer_music::sfx::SfxBanks>>,
    mut sounds: ResMut<viewer_music::sfx::AbilitySounds>,
    mut audio: ResMut<Assets<AudioSource>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    mut index: ResMut<crate::QuestIndex>,
    area_patrols: Option<Res<crate::area_stream::AreaNpcPatrols>>,
) {
    let Some(pending) = pending.as_deref_mut() else {
        return;
    };
    if pending.queue.is_empty() {
        return;
    }
    if std::env::var("OPENHERO_FOES").is_ok_and(|v| v == "0") {
        pending.queue.clear();
        return;
    }
    let (Some(armory), Some(area), Some(walk)) = (armory, area, walk.as_deref_mut()) else {
        return;
    };
    let install = &area.install;
    let source = swtor_world::catalog::InstallSource {
        catalog: &armory.catalog,
        install,
    };
    let area_id = area_play.as_deref().map_or("", |a| a.id.as_str());
    let solo_flashpoint = is_story_mode_flashpoint(area_id);
    let loadout = game.menu.gameplay.loadout;
    let empire_player =
        empire_player(input::options::LOADOUTS[loadout.min(input::options::LOADOUTS.len() - 1)].0);

    const MAX_PER_FRAME: usize = 16;
    const BUDGET: std::time::Duration = std::time::Duration::from_millis(4);
    let started = std::time::Instant::now();
    let mut processed = 0usize;

    while let Some((entity, spawner)) = pending.queue.pop() {
        processed += 1;
        if let Ok(record) = swtor_world::encounter::posted_record(&source, &spawner) {
            // Every placed NPC's nameplate colour, fighter or not.
            let attitude = record_attitude(&armory, install, &record, empire_player);
            game.npc_attitudes.insert(spawner.fqn.clone(), attitude);
            let cache_key = area_enemy_cache_key(&record, empire_player, area_id);
            let cached = armory
                .area_enemies
                .lock()
                .ok()
                .and_then(|map| map.get(&cache_key).cloned());
            let mut spec = match cached {
                Some(entry) => entry,
                None => {
                    let built = build_area_enemy_spec(
                        install,
                        &source,
                        &armory,
                        &record,
                        empire_player,
                        false,
                        solo_flashpoint,
                        banks.as_deref(),
                        &mut audio,
                        &mut sounds,
                    );
                    if let Ok(mut map) = armory.area_enemies.lock() {
                        map.insert(cache_key, built.clone());
                    }
                    built
                }
            };
            // An NPC a mission's task has the player defeat is a foe, even
            // one whose faction is friendly: Dark Temptations' pilgrims
            // turn on the player once their step shows the ambush. Phasing
            // keeps it out of the fight until then.
            let forced = pending.forced.remove(&entity);
            if spec.is_none() && !forced && !mission_foe(&mut index, &spawner) {
                // A target only by its NPC record, or one whose task hasn't
                // come up: peaceful (talkable) until it does.
                let names = [
                    spawner.fqn.clone(),
                    spawner
                        .encounter
                        .as_ref()
                        .map_or_else(String::new, |e| e.fqn.clone()),
                    record.clone(),
                ];
                if let Some(missions) = index.missions()
                    && names
                        .iter()
                        .any(|n| !n.is_empty() && !missions.kills(n).is_empty())
                {
                    pending.dormant.push((entity, spawner.clone(), names));
                }
            }
            if spec.is_none() && (forced || mission_foe(&mut index, &spawner)) {
                spec = build_area_enemy_spec(
                    install,
                    &source,
                    &armory,
                    &record,
                    empire_player,
                    true,
                    solo_flashpoint,
                    banks.as_deref(),
                    &mut audio,
                    &mut sounds,
                );
                if spec.is_some() {
                    info!("foes: {} fights as a mission's target", spawner.fqn);
                }
            }
            if let Some(spec) = spec {
                let g = &mut *game;
                add_kit(&mut g.world, &spec.fight.kit);
                let id = spawner::free_id(&g.world);
                let at = Vec3::from(spawner.position);
                let sim_at = viewer::from_bevy(at).map(|x| x.round() as i32);
                let mut unit = sim::Unit::new(id, spec.fight.max_hp, sim_at, true);
                unit.level = spec.fight.level;
                // Where the drawn body looks (its own +z, turned to the
                // spawner's forward); the sim's facing is 0 along its +y,
                // which is Bevy's -z.
                let ahead = viewer::model::npc_spawn_rotation(spawner.rotation) * Vec3::Z;
                unit.facing_deg = (ahead.x.atan2(-ahead.z).to_degrees().round() as i32).rem_euclid(360);
                unit.own_damage = own_damage(&spec.fight.kit);
                unit.dual_wielding = spec.dual_wielding;
                unit.blade = spec.blade;
                unit.stats.armour = spec.fight.armour;
                unit.speed = 12;
                let aggro_group = pending.group_for(spawner.encounter_instance);
                let mut brain = sim::ai::Brain::swtor(
                    sim_at,
                    spec.fight.kit.bar.clone(),
                    spec.reach_cm,
                    spec.aggro_cm,
                    aggro_group,
                );
                brain.friend_aggro = spec.friend_aggro_cm;
                brain.chances = spec.fight.kit.chances.clone();
                brain.priorities = spec.fight.kit.priorities.clone();
                brain.thresholds = spec.fight.kit.thresholds.clone();
                brain.target_thresholds = spec.fight.kit.target_thresholds.clone();
                brain.attack_waves = spec.fight.kit.attack_waves.clone();
                if spec.fight.toughness >= 4 {
                    brain.pull_delay_ms = 400;
                }
                if let Some(route) = area_patrols
                    .as_deref()
                    .and_then(|ap| swtor_world::patrols::match_spawner_patrol(&ap.0, &spawner))
                {
                    let style = match route.style {
                        fmt_swtor::gom::known::PathTraversalStyle::Forward => {
                            sim::ai::PatrolStyle::Forward
                        }
                        fmt_swtor::gom::known::PathTraversalStyle::Backward => {
                            sim::ai::PatrolStyle::Backward
                        }
                        fmt_swtor::gom::known::PathTraversalStyle::Patrol => {
                            sim::ai::PatrolStyle::Patrol
                        }
                        fmt_swtor::gom::known::PathTraversalStyle::Circuit => {
                            sim::ai::PatrolStyle::Circuit
                        }
                        fmt_swtor::gom::known::PathTraversalStyle::Random => {
                            sim::ai::PatrolStyle::Random
                        }
                    };
                    let walk_speed = match route.speed {
                        fmt_swtor::gom::known::PathSpeed::Slow => 5,
                        fmt_swtor::gom::known::PathSpeed::Normal => 8,
                        fmt_swtor::gom::known::PathSpeed::Fast => 12,
                    };
                    let waypoints: Vec<sim::ai::PatrolWaypoint> = route
                        .waypoints
                        .iter()
                        .map(|wp| sim::ai::PatrolWaypoint {
                            position: viewer::from_bevy(Vec3::from(wp.position))
                                .map(|x| x.round() as i32),
                            pause_ms: (wp.pause_secs.max(0.0) * 1000.0).round() as u64,
                        })
                        .collect();
                    brain.patrol = Some(sim::ai::PatrolState::new(
                        waypoints,
                        style,
                        walk_speed,
                        route.start_index,
                    ));
                    commands
                        .entity(entity)
                        .remove::<crate::area_stream::NpcPatrol>();
                }
                // Turned on the player by its task (the conversation that
                // came before is over): it fights at once.
                if forced {
                    brain.pull_delay_ms = 0;
                    brain.add_threat(crate::PLAYER, 1);
                    info!("foes: {} turns on the player", spawner.fqn);
                }
                // Without an encounter there is nothing that says it respawns.
                let mut respawns = false;
                let mut max_alive: Option<i64> = None;
                if let Some(enc) = &spawner.encounter {
                    let (delay, world_mob, cap) = cached_encounter(&armory, install, &enc.fqn);
                    if let Some(delay_ms) = delay {
                        brain.pull_delay_ms = delay_ms;
                    }
                    respawns = world_mob;
                    max_alive = cap;
                }
                if let (Some(group), Some(cap)) = (aggro_group, max_alive)
                    && cap > 0
                {
                    let living = g
                        .world
                        .units
                        .iter()
                        .filter(|u| {
                            u.alive()
                                && u.brain.as_ref().and_then(|b| b.aggro_group) == Some(group)
                        })
                        .count();
                    if living >= cap as usize {
                        continue;
                    }
                }
                unit.brain = Some(brain);
                g.world.units.push(unit);
                walk.foes.insert(
                    id,
                    FoeWalk {
                        motion: viewer::collision::Motion {
                            feet: bevy_to_area(at),
                            ..Default::default()
                        },
                        moving: false,
                        ..Default::default()
                    },
                );
                g.foe_records.insert(id, record.clone());
                g.foe_names.insert(id, foe_label(&record));
                g.foe_levels.insert(id, spec.fight.level);
                g.foe_toughness.insert(id, spec.fight.toughness);
                // Effects gate on the rank (`IfToughness`); Champions and
                // Bosses carry Boss Immunity.
                if let Some(u) = g.world.units.iter_mut().find(|u| u.id == id) {
                    u.set_rank(spec.fight.toughness.clamp(0, 255) as u8);
                }
                g.foe_respawns.insert(id, respawns);
                g.foe_spawners.insert(
                    id,
                    (
                        spawner.fqn.clone(),
                        spawner.encounter.as_ref().map(|e| e.fqn.clone()),
                    ),
                );
                let colour = Color::srgb(0.25, 0.45, 0.85);
                let paint = materials.add(StandardMaterial {
                    base_color: colour,
                    ..default()
                });
                commands
                    .entity(entity)
                    .try_insert((Body(id), viewer_bodies::Tint(paint, colour)));
                pending.armed_count += 1;
            }
        }
        if processed >= MAX_PER_FRAME || started.elapsed() >= BUDGET {
            break;
        }
    }
    if pending.queue.is_empty() && pending.armed_count > 0 && !pending.logged_summary {
        pending.logged_summary = true;
        let line = format!(
            "area enemies: {} live hostile NPC(s) wired to Brain::swtor ({} encounter group(s))",
            pending.armed_count,
            pending.encounter_groups.len()
        );
        println!("{line}");
        game.log.push(line);
    }
}

/// Arms the peaceful mission targets ([`PendingAreaEnemies::dormant`])
/// whose task has come up: the game's encounter scripts turn them on the
/// player when the step that has them defeated starts (Callef once his
/// conversation moves "Attack of the Flesh Raiders" to "Defeat Callef").
/// Looked at again whenever the log changes.
pub(crate) fn wake_mission_targets(
    game: Res<Game>,
    mut pending: Option<ResMut<PendingAreaEnemies>>,
    mut index: ResMut<crate::QuestIndex>,
    mut last: Local<Option<(sim::quests::Log, usize)>>,
) {
    let Some(pending) = pending.as_deref_mut() else {
        return;
    };
    if pending.dormant.is_empty()
        || game.talk.is_some()
        || last
            .as_ref()
            .is_some_and(|(l, n)| *l == game.world.quests && *n == pending.dormant.len())
    {
        return;
    }
    let Some(missions) = index.loaded() else {
        return;
    };
    let log = &game.world.quests;
    let (wake, keep): (Vec<_>, Vec<_>) = std::mem::take(&mut pending.dormant)
        .into_iter()
        .partition(|(_, _, names)| {
            names
                .iter()
                .any(|n| !n.is_empty() && missions.current_kill_target(log, n))
        });
    pending.dormant = keep;
    *last = Some((game.world.quests.clone(), pending.dormant.len()));
    for (entity, spawner, _) in wake {
        info!("foes: {} is now a mission's target", spawner.fqn);
        pending.forced.insert(entity);
        pending.queue.push((entity, spawner));
    }
}

/// Whether a mission's kill task names this spawner, or the encounter it
/// belongs to.
fn mission_foe(index: &mut crate::QuestIndex, spawner: &viewer::model::Spawner) -> bool {
    let Some(missions) = index.missions() else {
        return false;
    };
    !missions.kills(&spawner.fqn).is_empty()
        || spawner
            .encounter
            .as_ref()
            .is_some_and(|e| !missions.kills(&e.fqn).is_empty())
}

#[allow(clippy::too_many_arguments)]
fn build_area_enemy_spec(
    install: &tor_vfs::Install,
    source: &swtor_world::catalog::InstallSource,
    armory: &Armory,
    record: &str,
    empire_player: bool,
    mission_target: bool,
    solo_flashpoint: bool,
    banks: Option<&viewer_music::sfx::SfxBanks>,
    audio: &mut Assets<AudioSource>,
    sounds: &mut viewer_music::sfx::AbilitySounds,
) -> Option<std::sync::Arc<AreaEnemySpec>> {
    let fields = armory.catalog.fields_by_name(install, record).ok()?;
    let npc = fmt_swtor::gom::known::Npc::from_fields(&fields);
    if !mission_target {
        let faction_id = npc.faction?;
        if !armory.factions.is_hostile_to(faction_id, empire_player) {
            return None;
        }
    }
    debug!(
        "foes: {record} is hostile to the {}",
        if empire_player { "Empire" } else { "Republic" }
    );
    let fight = swtor_world::arsenal::npc_fight_scaled(
        source,
        &armory.tables,
        &armory.keys,
        &fields,
        &armory.practice,
        solo_flashpoint,
    );
    if fight.kit.bar.is_empty() {
        return None;
    }
    register_aura_texts(install, &fight.kit.aura_texts);
    let english = swtor_world::abilities::english_names(install, &fight.kit.name_refs);
    for (def, name) in &fight.kit.abilities {
        let label = english
            .get(&def.id)
            .cloned()
            .unwrap_or_else(|| swtor_world::arsenal::display_name(name));
        remember_name(def.id, label);
    }
    let weapons =
        viewer::appearance::weapon_meshes_for_record(install, &armory.catalog, &fields, "bmf");
    let weapon = match (&weapons.melee, &weapons.ranged) {
        (Some(_), _) => "Saber",
        (None, Some(path)) if path.contains("rifle") => "Rifle",
        (None, Some(_)) => "Pistol",
        (None, None) => "Saber",
    };
    if let Some(table) = &armory.actions {
        register_kit_clips(install, &armory.catalog, source, table, &fight.kit, weapon);
    }
    if let Some(banks) = banks {
        load_kit_sounds(install, source, &banks.0, audio, sounds, &fight.kit);
    }
    let (aggro_cm, friend_aggro_cm) = area_enemy_aggro_and_friend_cm(&npc);
    let reach_cm = swtor_world::arsenal::reach(&fight.kit);
    Some(std::sync::Arc::new(AreaEnemySpec {
        fight,
        aggro_cm,
        friend_aggro_cm,
        reach_cm,
        dual_wielding: weapons.dual_wielding(),
        blade: blade_of_meshes(&weapons),
    }))
}

/// An NPC record's attitude to the player's side, as its nameplate shows
/// it: (hostile, aggressive). A hostile record that only fights back when
/// attacked is named in yellow, an aggressive one in red, any other in green.
fn record_attitude(
    armory: &Armory,
    install: &tor_vfs::Install,
    record: &str,
    empire_player: bool,
) -> (bool, bool) {
    let key = (record.to_string(), empire_player);
    if let Ok(cache) = armory.attitudes.lock()
        && let Some(cached) = cache.get(&key)
    {
        return *cached;
    }
    let attitude = armory
        .catalog
        .fields_by_name(install, record)
        .ok()
        .map(|fields| fmt_swtor::gom::known::Npc::from_fields(&fields))
        .map_or((false, false), |npc| {
            let hostile = npc
                .faction
                .is_some_and(|f| armory.factions.is_hostile_to(f, empire_player));
            (hostile, hostile && area_enemy_aggro_cm(&npc) > 0)
        });
    if let Ok(mut cache) = armory.attitudes.lock() {
        cache.insert(key, attitude);
    }
    attitude
}

/// An encounter's pull delay in milliseconds, whether it is a world mob
/// encounter whose units respawn, and its optional `max_alive` cap.
fn cached_encounter(
    armory: &Armory,
    install: &tor_vfs::Install,
    encounter_fqn: &str,
) -> (Option<u64>, bool, Option<i64>) {
    if let Ok(cache) = armory.encounter_delays.lock()
        && let Some(cached) = cache.get(encounter_fqn)
    {
        return *cached;
    }
    let enc_opt = armory
        .catalog
        .fields_by_name(install, encounter_fqn)
        .ok()
        .map(|fields| fmt_swtor::gom::known::Encounter::from_fields(&fields));
    if let Some(ref e) = enc_opt {
        let music_spec = swtor_world::music::EncounterMusicSpec {
            intro: e.music_combat_intro.clone(),
            main: e.music_combat_main.clone(),
            success: e.music_combat_success.clone(),
        };
        if !music_spec.is_empty()
            && let Ok(mut mcache) = armory.encounter_music.lock()
        {
            mcache.insert(encounter_fqn.to_string(), music_spec);
        }
    }
    let facts = enc_opt.map_or((None, false, None), |e| {
        (e.pull_delay_ms(), e.world_mob, e.max_alive)
    });
    if let Ok(mut cache) = armory.encounter_delays.lock() {
        cache.insert(encounter_fqn.to_string(), facts);
    }
    facts
}

/// The sound events an ability's scripts can play through their sound
/// dummies, as their resolved sound nodes name them. The effects the scripts
/// start play them; these are only read ahead, so the first play does not
/// wait on a decode.
fn grunt_event_name(grunt_event: Option<i64>) -> Option<&'static str> {
    match grunt_event {
        Some(1) => Some("Play_voc_grunt_attack_normal"),
        Some(2) => Some("Play_voc_grunt_attack_success"),
        Some(9) => Some("Play_voc_grunt_pain_critical"),
        Some(10) => Some("Play_voc_grunt_pain_light"),
        Some(11) => Some("Play_voc_grunt_pain_normal"),
        Some(14) => Some("Play_voc_grunt_attack_aggro"),
        _ => None,
    }
}

fn push_sound_event_name(out: &mut Vec<String>, raw: &str) {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return;
    }
    let event = split_event_pair(trimmed).map_or_else(|| trimmed.to_string(), |(start, _)| start);
    if !event.is_empty() && !out.iter().any(|e| e.eq_ignore_ascii_case(&event)) {
        out.push(event);
    }
}

pub(crate) fn ability_sound_events(
    install: &tor_vfs::Install,
    catalog: &swtor_world::catalog::PrototypeCatalog,
    source: &swtor_world::catalog::InstallSource,
    name: &str,
) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let Ok(fields) = catalog.fields_by_name(install, name) else {
        return out;
    };
    let ability = swtor_world::abilities::Ability::from_record(name, &fields).with_effects(source);
    let mut seen_scripts: Vec<String> = Vec::new();
    for (script, start, _) in ability_script_selection(&fields.fields, &ability, source) {
        if seen_scripts.iter().any(|s| s.eq_ignore_ascii_case(&script)) {
            continue;
        }
        seen_scripts.push(script.clone());
        let Ok(sf) = catalog.fields_by_name(install, &script) else {
            continue;
        };
        let parsed = fmt_swtor::gom::epp::read(&sf.fields);
        let on_target = start != swtor_world::appearance_script::Start::Use;
        for fx in &parsed.effects {
            if swtor_world::sfx::is_sound_dummy(&fx.fx) {
                if let Some(dummy) =
                    swtor_world::fx::resolve_sound_dummy(install, &fx.fx, on_target, &fx.params)
                {
                    for node in &dummy.sounds {
                        push_sound_event_name(&mut out, &node.audio_start_event);
                    }
                }
            } else {
                for event in swtor_world::sfx::all_effect_events(install, fx) {
                    push_sound_event_name(&mut out, &event);
                }
            }
        }
        for vc in &parsed.voice_cues {
            if !vc.is_bark
                && let Some(evt) = grunt_event_name(vc.grunt_event)
            {
                push_sound_event_name(&mut out, evt);
            }
        }
    }
    out
}

/// Adds a kit's abilities to the world, once each, and remembers their names.
/// A unit's own damage for each ability of its kit, read at its level and
/// rank. Abilities are registered once by id, and several enemies share one
/// (the generic NPC melee attack), so each keeps its own amounts.
pub(crate) fn own_damage(
    kit: &swtor_world::arsenal::Kit,
) -> Vec<(play::AbilityId, swtor_prep::combat::Centi)> {
    kit.abilities
        .iter()
        .map(|(def, _)| (def.id, def.damage))
        .collect()
}

pub(crate) fn add_kit(world: &mut sim::World, kit: &swtor_world::arsenal::Kit) {
    if let Ok(mut icons) = ABILITY_ICONS.lock() {
        icons
            .get_or_insert_with(Default::default)
            .extend(kit.icons.iter().cloned());
    }
    if let Ok(mut tokens) = GAME_DESC_TOKENS.lock() {
        tokens
            .get_or_insert_with(Default::default)
            .extend(kit.desc_tokens.iter().cloned());
    }
    ABILITY_META_EPOCH.fetch_add(1, std::sync::atomic::Ordering::Release);
    for (def, name) in &kit.abilities {
        remember_name(
            def.id,
            game_name(def.id).unwrap_or_else(|| swtor_world::arsenal::display_name(name)),
        );
        if world.ability(def.id).is_none() {
            world.abilities.push(def.clone());
        }
    }
}

/// The advanced class a class's discipline belongs to, as its kit. Each
/// discipline key belongs to one of the class's two advanced classes.
pub(crate) fn kit_of(class: &str, discipline: &str) -> swtor_world::arsenal::ClassKit {
    let advanced = input::options::disciplines_of(class)
        .iter()
        .find(|d| d.key == discipline)
        .map_or("", |d| d.advanced);
    swtor_world::arsenal::advanced_kit(class, advanced)
}

/// Returns the player's armor proficiency weight constant for adaptive armor
/// rating calculation based on their active loadout and discipline.
pub(crate) fn player_armor_weight(loadout: usize, discipline: &str) -> i64 {
    let Some(&(class, _)) = input::options::LOADOUTS.get(loadout) else {
        return fmt_swtor::gom::known::ARMOR_LIGHT;
    };
    let advanced = input::options::disciplines_of(class)
        .iter()
        .find(|d| d.key.eq_ignore_ascii_case(discipline) || d.name.eq_ignore_ascii_case(discipline))
        .or_else(|| {
            input::options::disciplines_of(class).iter().find(|d| {
                d.advanced.eq_ignore_ascii_case(discipline)
                    || d.advanced_name.eq_ignore_ascii_case(discipline)
            })
        })
        .or_else(|| {
            let lower = discipline.to_ascii_lowercase();
            input::options::disciplines_of(class).iter().find(|d| {
                lower.contains(&d.advanced_name.to_ascii_lowercase())
                    || lower.contains(&d.advanced.to_ascii_lowercase())
            })
        })
        .map_or("", |d| d.advanced);
    let kit = swtor_world::arsenal::advanced_kit(class, advanced);
    // The advanced class records in the game data carry no armor
    // proficiency field, so this table stands in for it. Commando and
    // Mercenary wear heavy armor, the same as the two trooper and bounty
    // hunter tank styles.
    match kit.advanced {
        "guardian" | "juggernaut" | "specialist" | "powertech" | "commando" | "mercenary" => {
            fmt_swtor::gom::known::ARMOR_HEAVY_STANDARD
        }
        "sentinel" | "marauder" | "gunslinger" | "scoundrel" | "operative" | "sniper" => {
            fmt_swtor::gom::known::ARMOR_MEDIUM
        }
        _ => fmt_swtor::gom::known::ARMOR_LIGHT,
    }
}

/// What the player wears, as the combat numbers read it: every stat the
/// worn items carry (stat id and value), and the worn armour's total
/// rating. `None` until the inventory has been read once.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct PlayerGear {
    pub stats: Vec<(i64, f32)>,
    pub armor_rating: u32,
}

static PLAYER_GEAR: std::sync::Mutex<Option<PlayerGear>> = std::sync::Mutex::new(None);
/// The weapon the player's kit strikes with, set by [`arm_player`].
static PLAYER_WEAPON: std::sync::Mutex<Option<fmt_swtor::gom::known::WeaponDamage>> =
    std::sync::Mutex::new(None);
/// The player's ratings and sheet as last set by [`sync_player_gear`], for
/// the character sheet's Details window.
static PLAYER_SHEET: std::sync::Mutex<
    Option<(swtor_prep::stats::Ratings, swtor_prep::stats::Sheet)>,
> = std::sync::Mutex::new(None);

/// The player's ratings and sheet as last set by [`sync_player_gear`].
pub(crate) fn player_sheet() -> Option<(swtor_prep::stats::Ratings, swtor_prep::stats::Sheet)> {
    PLAYER_SHEET.lock().ok().and_then(|s| *s)
}

/// Updates `PLAYER`'s `sim::Unit.stats.armour` damage reduction in per mille from
/// the equipped gear's total armor rating and the player's level. This is
/// the fallback with no combat tables read; [`sync_player_gear`] sets the
/// whole sheet.
pub(crate) fn sync_player_armor(game: &mut Game, total_armor_rating: u32, level: u8) {
    if let Ok(mut gear) = PLAYER_GEAR.lock() {
        gear.get_or_insert_with(PlayerGear::default).armor_rating = total_armor_rating;
    }
    let reduction =
        sim::resolve::armour_reduction(i64::from(total_armor_rating), i64::from(level.max(1)));
    if let Some(me) = game.world.units.iter_mut().find(|u| u.id == PLAYER) {
        me.stats.armour = reduction;
    }
}

/// Sets `PLAYER`'s combat numbers from what they wear at `level`: their
/// stats, maximum health and alacrity, through the game's own curves
/// (`swtor_world::arsenal::player_sheet`). Health keeps its share of the
/// maximum, so putting on an Endurance piece does not heal or hurt.
pub(crate) fn sync_player_gear(game: &mut Game, armory: &Armory, gear: PlayerGear, level: u8) {
    let mut ratings = swtor_world::arsenal::player_ratings(
        level,
        gear.stats.iter().copied(),
        gear.armor_rating as f32,
    );
    // The kit's weapon adds the Force or tech power its row in the weapon
    // table carries, unless a worn item names its own power.
    let worn_power = gear
        .stats
        .iter()
        .any(|(stat, v)| matches!(*stat, 158 | 161) && *v > 0.0);
    if !worn_power
        && let Some(w) = PLAYER_WEAPON.lock().ok().and_then(|w| *w)
    {
        ratings.force_power += w.force_power.max(w.tech_power).max(0.0);
    }
    let sheet = swtor_world::arsenal::player_sheet(
        &armory.tables,
        &armory.keys,
        &armory.practice,
        &ratings,
    );
    if let Ok(mut g) = PLAYER_GEAR.lock() {
        *g = Some(gear);
    }
    if let Ok(mut s) = PLAYER_SHEET.lock() {
        *s = Some((ratings, sheet));
    }
    if let Some(me) = game.world.units.iter_mut().find(|u| u.id == PLAYER) {
        apply_sheet(me, &sheet);
    }
}

/// What the worn items `records` (game record names) give, as
/// [`PlayerGear`]: every stat each item carries, a shield generator's
/// shield chance and absorption by its kind and quality, and the worn
/// armour's total rating.
pub(crate) fn gear_of(
    armory: &Armory,
    install: &tor_vfs::Install,
    catalog: &swtor_world::catalog::PrototypeCatalog,
    records: &[String],
    armor_rating: u32,
) -> PlayerGear {
    let mut stats = Vec::new();
    for record in records {
        let Ok(fields) = catalog.fields_by_name(install, record) else {
            continue;
        };
        stats.extend(swtor_world::combat::item_stats(&fields));
        // A shield generator blocks by its kind and quality; a focus or a
        // generator does not.
        if let Some(tier) = fmt_swtor::gom::known::shield_item(&fields)
            .and_then(|(spec, quality)| armory.tables.shield.for_off_hand(spec, quality))
        {
            stats.push((118, tier.melee_chance));
            stats.push((119, tier.melee_absorb));
        }
    }
    PlayerGear {
        stats,
        armor_rating,
    }
}

/// Puts a sheet's numbers on a unit, keeping its health's share of the
/// maximum.
fn apply_sheet(me: &mut sim::Unit, sheet: &swtor_prep::stats::Sheet) {
    me.stats = sim::resolve::stats_from_sheet(sheet);
    let max_hp = ((sheet.max_health.round() as i64).max(1)) * 100;
    if me.max_hp > 0 && me.hp < me.max_hp {
        me.hp = (me.hp as i128 * i128::from(max_hp) / i128::from(me.max_hp)) as i64;
    } else {
        me.hp = max_hp;
    }
    me.max_hp = max_hp;
    me.pace = u32::from(sheet.pace_percent);
}

static EQUIPPED_GEAR_AURAS: std::sync::Mutex<Vec<play::AbilityId>> =
    std::sync::Mutex::new(Vec::new());

/// Synchronizes passive gear auras (proc Relics, Tacticals, and Legendary
/// Implants) and on-use click Relic abilities from the player's equipped
/// inventory slots onto `PLAYER` in `sim::World`.
pub(crate) fn sync_equipped_gear_auras(
    game: &mut Game,
    inventory: &crate::flash::inventory_ui::PlayerInventory,
    level: u8,
) {
    use flash_hud::hsl_enums as e;
    use sim::consumables::{
        ClickRelicKind, LegendaryImplantKind, ProcRelicKind, TacticalKind, click_relic_ability,
        legendary_implant_aura, proc_relic_aura, tactical_aura,
    };

    if let Ok(mut prev) = EQUIPPED_GEAR_AURAS.lock() {
        for id in prev.drain(..) {
            game.world.remove_aura(PLAYER, id);
        }
    }

    let mut applied = Vec::new();
    let effective_level = level.max(1);

    for slot in [e::EQUIP_SLOT_RELIC_1, e::EQUIP_SLOT_RELIC_2] {
        let Some(item) = inventory.equipped.get((slot - 1) as usize).and_then(|s| s.as_ref()) else {
            continue;
        };
        let lower = item.name.to_ascii_lowercase();
        let rec_lower = inventory
            .item_records
            .get(&item.id)
            .map(|s| s.to_ascii_lowercase())
            .unwrap_or_default();
        let key = format!("gear.relic.{slot}.{}", item.id);

        if lower.contains("boundless")
            || lower.contains("fatesealer")
            || lower.contains("imperiling")
            || lower.contains("ephemeral")
            || rec_lower.contains("onuse")
            || rec_lower.contains("click")
        {
            let kind = if lower.contains("fatesealer") || lower.contains("alacrity") {
                ClickRelicKind::PrimevalFatesealer
            } else if lower.contains("imperiling") || lower.contains("defense") {
                ClickRelicKind::ImperilingSerenity
            } else if lower.contains("ephemeral") || lower.contains("mending") {
                ClickRelicKind::EphemeralMending
            } else {
                ClickRelicKind::BoundlessAges
            };
            let ability_id = play::rotation::ability(&key);
            let buff_id = play::rotation::ability(&format!("{key}.buff"));
            let def = click_relic_ability(ability_id, buff_id, kind, effective_level);
            if !game.world.abilities.iter().any(|a| a.id == ability_id) {
                game.world.abilities.push(def);
            }
        } else {
            let kind = if lower.contains("focused") || lower.contains("retribution") {
                ProcRelicKind::FocusedRetribution
            } else if lower.contains("devastating") || lower.contains("vengeance") {
                ProcRelicKind::DevastatingVengeance
            } else if lower.contains("shield") || lower.contains("amplification") {
                ProcRelicKind::ShieldAmplification
            } else if lower.contains("fortunate") || lower.contains("redoubt") {
                ProcRelicKind::FortunateRedoubt
            } else {
                ProcRelicKind::SerendipitousAssault
            };
            let passive_id = play::rotation::ability(&key);
            let buff_id = play::rotation::ability(&format!("{key}.buff"));
            let aura = proc_relic_aura(passive_id, buff_id, kind, effective_level);
            game.world.apply_aura(PLAYER, PLAYER, &aura);
            applied.push(passive_id);
        }
    }

    if let Some(item) = inventory
        .equipped
        .get((e::EQUIP_SLOT_TACTICAL - 1) as usize)
        .and_then(|s| s.as_ref())
    {
        let lower = item.name.to_ascii_lowercase();
        let kind = if lower.contains("grit") {
            TacticalKind::GritTeeth
        } else if lower.contains("life") || lower.contains("warden") {
            TacticalKind::LifeWarden
        } else if lower.contains("cauterized") || lower.contains("coronary") {
            TacticalKind::CauterizedCoronary
        } else if lower.contains("spitfire") {
            TacticalKind::Spitfire
        } else {
            TacticalKind::OverwhelmingOffense
        };
        let id = play::rotation::ability(&format!("gear.tactical.{}", item.id));
        let aura = tactical_aura(id, kind);
        game.world.apply_aura(PLAYER, PLAYER, &aura);
        applied.push(id);
    }

    for slot in [e::EQUIP_SLOT_IMPLANT_1, e::EQUIP_SLOT_IMPLANT_2] {
        let Some(item) = inventory.equipped.get((slot - 1) as usize).and_then(|s| s.as_ref()) else {
            continue;
        };
        let lower = item.name.to_ascii_lowercase();
        let kind = if lower.contains("force training") {
            Some(LegendaryImplantKind::ForceTraining)
        } else if lower.contains("ballistic") {
            Some(LegendaryImplantKind::BallisticConcentrator)
        } else if lower.contains("retaliator") {
            Some(LegendaryImplantKind::Retaliators)
        } else if lower.contains("dynamic force") {
            Some(LegendaryImplantKind::DynamicForce)
        } else if lower.contains("locked") {
            Some(LegendaryImplantKind::LockedAndLoaded)
        } else if lower.contains("overclocked") {
            Some(LegendaryImplantKind::Overclocked)
        } else if lower.contains("legendary") || item.quality >= 4 {
            Some(LegendaryImplantKind::ForceTraining)
        } else {
            None
        };
        if let Some(kind) = kind {
            let id = play::rotation::ability(&format!("gear.implant.{slot}.{}", item.id));
            let aura = legendary_implant_aura(id, kind);
            game.world.apply_aura(PLAYER, PLAYER, &aura);
            applied.push(id);
        }
    }

    if let Ok(mut prev) = EQUIPPED_GEAR_AURAS.lock() {
        *prev = applied;
    }
}

/// Gives the player the kit for a class and discipline: its bar, basic
/// attack, health and resource, and a rotation that uses the bar's hardest
/// hitters first.
pub(crate) fn arm_player(
    g: &mut Game,
    armory: &Armory,
    install: &tor_vfs::Install,
    loadout: usize,
    discipline: &str,
    level: Option<u8>,
) {
    let loadouts = &input::options::LOADOUTS;
    let class = kit_of(loadouts[loadout.min(loadouts.len() - 1)].0, discipline);
    // In an area or story the character fights at their own level; the
    // practice arena keeps its own.
    let level = level.unwrap_or(armory.practice.level);
    let utilities = g.menu.gameplay.utilities;
    let Some(kit) = armory.player_kit(install, class, discipline, level, Some(utilities)) else {
        g.log
            .push(format!("loadout: no kit for {} {discipline}", class.class));
        return;
    };
    if kit.bar.is_empty() {
        for problem in &kit.problems {
            g.log.push(format!("abilities: {problem}"));
        }
        g.log
            .push("abilities: the class loadout read empty, so the stand-ins stay".into());
        return;
    }
    add_kit(&mut g.world, &kit);
    g.bar = kit.bar.clone();
    g.basic = kit.basic.unwrap_or(kit.bar[0]);
    if let Ok(mut i) = PLAYER_INTERRUPT.lock() {
        *i = kit.interrupt;
    }
    // The passives the character has at this level, for good: the last
    // kit's come off first.
    let old: Vec<AbilityId> = g
        .world
        .auras_on(PLAYER)
        .filter(|a| a.def.permanent())
        .map(|a| a.def.id)
        .collect();
    for id in old {
        g.world.remove_aura(PLAYER, id);
    }
    for passive in &kit.passives {
        g.world.apply_aura(PLAYER, PLAYER, passive);
    }
    // What taking cover gives this kit; a player already in cover keeps it.
    let mut in_cover = false;
    if let Some(me) = g.world.units.iter_mut().find(|u| u.id == PLAYER) {
        me.cover_aura = kit.cover.clone();
        in_cover = me.in_cover;
    }
    if in_cover && let Some(cover) = &kit.cover {
        g.world.apply_aura(PLAYER, PLAYER, cover);
    }
    if let Ok(mut p) = crate::hud_bridge::PROC_ABILITIES.lock() {
        *p = swtor_world::auras::proc_abilities(&kit);
    }
    g.player_weapons = Some(weapon_record(class).to_string());
    let now = g.world.now;
    if let Ok(mut w) = PLAYER_WEAPON.lock() {
        *w = kit.weapon;
    }
    // The player's numbers from what they wear (nothing yet, before the
    // inventory is read), at full health.
    let gear = PLAYER_GEAR.lock().ok().and_then(|g| g.clone()).unwrap_or_default();
    sync_player_gear(g, armory, gear, level);
    if let Some(me) = g.world.units.iter_mut().find(|u| u.id == PLAYER) {
        me.dual_wielding = class.weapon.dual_wielding();
        me.blade = blade_of_class(class.weapon);
        me.hp = me.max_hp;
        // Focus and Rage start empty and are built by attacks, up to 12,
        // and drain out of combat. Energy (Smuggler, Agent) and the
        // Trooper's cells start full at 100 and come back by four tiers. A
        // Consular's or Inquisitor's Force starts full: 600 for the Sage
        // and Sorcerer at 8 a second, 100 for the Shadow and Assassin at
        // 10 a second ([verify] the 10). A Bounty Hunter's Heat starts at
        // 0 and counts up to 100. The pools count hundredths.
        me.resource = match class.resource {
            swtor_world::arsenal::Resource::Focus
            | swtor_world::arsenal::Resource::Rage => {
                swtor_prep::combat::Pool::new(0, 1_200, 0, now)
            }
            swtor_world::arsenal::Resource::Force { max } => {
                let per_second = if max >= 600 { 800 } else { 1_000 };
                let max_centi = i64::from(max) * 100;
                swtor_prep::combat::Pool::new(max_centi, max_centi, per_second, now)
            }
            swtor_world::arsenal::Resource::Energy
            | swtor_world::arsenal::Resource::Cells => armory.practice.energy_pool(now),
            swtor_world::arsenal::Resource::Heat => armory.practice.heat_pool(now),
        };
        // Focus and Rage drain away out of combat; the other pools refill.
        me.out_of_combat_drain = match class.resource {
            swtor_world::arsenal::Resource::Focus | swtor_world::arsenal::Resource::Rage => {
                sim::tuning::OUT_OF_COMBAT_FOCUS_DRAIN
            }
            _ => 0,
        };
    }
    let mut ordered: Vec<&(sim::AbilityDef, String)> = kit
        .abilities
        .iter()
        // The one-button rotation leaves the interrupt and the defensive
        // cooldowns to the player, as SWTOR's own helper does.
        .filter(|(d, _)| {
            kit.bar.contains(&d.id)
                && Some(d.id) != kit.basic
                && Some(d.id) != kit.interrupt
                && !d.defensive()
                && d.regen == 0
                && !(d.damage == 0 && d.heal.is_some())
                && !(d.damage == 0 && d.builds > 0 && d.range == 0)
        })
        .collect();
    ordered.sort_by_key(|(d, _)| std::cmp::Reverse(d.damage));
    let mut text = format!("discipline {discipline}\n");
    for (_, name) in ordered {
        text.push_str(&format!("use {name} if ready, in_range\n"));
    }
    if let Some((_, name)) = kit.abilities.iter().find(|(d, _)| Some(d.id) == kit.basic) {
        text.push_str(&format!("use {name} if ready, in_range\n"));
    }
    match play::rotation::parse(&text) {
        Ok(rotation) => g.rotation = rotation,
        Err(error) => g.log.push(format!("abilities: rotation: {error:?}")),
    }
    g.stats_level = level;
    g.log.push(format!(
        "loadout: {} {}, {} abilities on the bar, level {level}",
        swtor_world::arsenal::display_name(class.class),
        swtor_world::arsenal::display_name(discipline),
        g.bar.len()
    ));
}

/// In an area or story, keeps the player's combat numbers at the
/// character's level: once the area is in play, and again at each level
/// gained, the kit and health are set for the new level. A level gained
/// heals fully, as in SWTOR.
pub(crate) fn follow_player_level(
    mut game: ResMut<Game>,
    armory: Option<Res<Armory>>,
    shared_install: Option<Res<viewer::SharedInstall>>,
    area: Option<Res<viewer::AreaPlay>>,
) {
    if area.is_none() || game.stats_level == 0 || game.stats_level == game.player_level {
        return;
    }
    let (Some(armory), Some(install)) = (armory.as_deref(), shared_install.as_deref()) else {
        return;
    };
    let loadout = game.menu.gameplay.loadout;
    let discipline = game.menu.gameplay.discipline_key().to_string();
    let level = game.player_level;
    arm_player(
        &mut game,
        armory,
        &install.0,
        loadout,
        &discipline,
        Some(level),
    );
}

/// Gives each practice foe a record to fight as, melee foes a melee record
/// and ranged foes a ranged one in turn, with that record's abilities,
/// health by rank, pull radius and reach.
pub(crate) fn arm_foes(g: &mut Game, armory: &Armory, install: &tor_vfs::Install) {
    let ids: Vec<EntityId> = g
        .world
        .units
        .iter()
        .filter(|u| u.hostile)
        .map(|u| u.id)
        .collect();
    let (mut melee_at, mut ranged_at) = (0, 0);
    for id in ids {
        let ranged = g
            .world
            .unit(id)
            .and_then(|u| u.brain.as_ref())
            .is_some_and(|b| b.reach > 1_000);
        let record = if ranged {
            ranged_at += 1;
            FOE_LOOKS_RANGED[(ranged_at - 1) % FOE_LOOKS_RANGED.len()]
        } else {
            melee_at += 1;
            FOE_LOOKS_MELEE[(melee_at - 1) % FOE_LOOKS_MELEE.len()]
        };
        let Some((fight, aggro)) = armory.foes.get(record) else {
            continue;
        };
        let weapons = armory
            .catalog
            .fields_by_name(install, record)
            .ok()
            .map(|fields| {
                viewer::appearance::weapon_meshes_for_record(
                    install,
                    &armory.catalog,
                    &fields,
                    "bmf",
                )
            });
        let dual_wielding = weapons.as_ref().is_some_and(|w| w.dual_wielding());
        let blade = weapons.as_ref().map_or(sim::Blade::None, blade_of_meshes);
        let kit = &fight.kit;
        if kit.bar.is_empty() {
            continue;
        }
        add_kit(&mut g.world, kit);
        let health = fight.max_hp;
        if let Some(u) = g.world.units.iter_mut().find(|u| u.id == id) {
            let home = u.brain.as_ref().map_or(u.position, |b| b.home);
            let group = u.brain.as_ref().and_then(|b| b.aggro_group);
            u.max_hp = health;
            u.hp = health;
            u.stats.armour = fight.armour;
            u.own_damage = own_damage(kit);
            u.dual_wielding = dual_wielding;
            u.blade = blade;
            let mut brain = sim::ai::Brain::swtor(
                home,
                kit.bar.clone(),
                swtor_world::arsenal::reach(kit),
                *aggro,
                group,
            );
            brain.chances = kit.chances.clone();
            brain.priorities = kit.priorities.clone();
            brain.thresholds = kit.thresholds.clone();
            brain.target_thresholds = kit.target_thresholds.clone();
            brain.attack_waves = kit.attack_waves.clone();
            u.brain = Some(brain);
        }
        g.foe_records.insert(id, record.to_string());
        g.foe_levels.insert(id, fight.level);
        g.foe_toughness.insert(id, fight.toughness);
        // Effects gate on the rank (`IfToughness`); Champions and Bosses
        // carry Boss Immunity.
        if let Some(u) = g.world.units.iter_mut().find(|u| u.id == id) {
            u.set_rank(fight.toughness.clamp(0, 255) as u8);
        }
    }
}

/// Swaps the player's loadout when the options screen asks: the bar, the
/// basic attack and the resource, and the weapon in the body's hands. The
/// body is built again with the new weapon, because a body's parts are made
/// once when it is dressed.
#[allow(clippy::too_many_arguments)]
pub(crate) fn swap_loadout(
    mut commands: Commands,
    mut game: ResMut<Game>,
    armory: Option<Res<Armory>>,
    shared_install: Option<Res<viewer::SharedInstall>>,
    banks: Option<Res<viewer_music::sfx::SfxBanks>>,
    mut sounds: Option<ResMut<viewer_music::sfx::AbilitySounds>>,
    mut audio: ResMut<Assets<AudioSource>>,
    mut players: Option<ResMut<TestPlayers>>,
    mut builder: Option<ResMut<TestBodyBuilder>>,
    area: Option<Res<AreaMaterials>>,
    area_play: Option<Res<viewer::AreaPlay>>,
    bodies: Query<(Entity, &Body)>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    mut images: ResMut<Assets<Image>>,
) {
    commands.remove_resource::<LoadoutRequest>();
    let index = game.menu.gameplay.loadout;
    let discipline = game.menu.gameplay.discipline_key();
    let Some(armory) = armory else {
        game.log
            .push("loadout: no class loadouts were read from an install".into());
        return;
    };
    let Some(shared) = shared_install.as_deref() else {
        game.log
            .push("loadout: no game install, so the kit cannot be read".into());
        return;
    };
    let install: &tor_vfs::Install = &shared.0;
    let before = game.player_weapons.clone();
    let level = area_play.is_some().then_some(game.player_level);
    arm_player(&mut game, &armory, install, index, discipline, level);
    // The kit's sounds are read when it is armed. At startup only the kit in
    // hand and the foes' were read, so a class this run has not played yet
    // pays for its own sound files here rather than every class paying at the
    // launch.
    if let (Some(banks), Some(sounds)) = (banks.as_deref(), sounds.as_deref_mut()) {
        let banks = &banks.0;
        let class = kit_of(
            input::options::LOADOUTS[index.min(input::options::LOADOUTS.len() - 1)].0,
            discipline,
        );
        if let Some(kit) = armory.player_kit(
            install,
            class,
            discipline,
            game.stats_level.max(1),
            Some(game.menu.gameplay.utilities),
        ) {
            let source = swtor_world::catalog::InstallSource {
                catalog: &armory.catalog,
                install,
            };
            load_kit_sounds(install, &source, banks, &mut audio, sounds, &kit);
        }
    }
    if game.player_weapons == before {
        return;
    }
    // Every built test body carries the old weapon, so all are rebuilt when
    // next shown; the one on screen is rebuilt now. Despawn the old bodies
    // after `switch_test_player` so it never queues commands on a despawned
    // entity.
    let mut despawned = Vec::new();
    if let Some(players) = players.as_deref_mut() {
        for slot in &mut players.slots {
            if let Some(old) = slot.body.take() {
                despawned.push(old);
            }
        }
        players.active = None;
    }
    switch_test_player(
        &mut commands,
        players.as_deref_mut(),
        builder.as_deref_mut(),
        area.as_deref(),
        &bodies,
        &mut game,
        &mut meshes,
        &mut materials,
        &mut images,
    );
    for old in despawned {
        commands.entity(old).despawn();
    }
}

#[cfg(test)]
mod event_pair_tests {
    #[test]
    fn a_loop_written_as_start_and_stop_is_two_events() {
        assert_eq!(
            super::split_event_pair("Play_flame_loop,Stop_flame_loop"),
            Some(("Play_flame_loop".into(), "Stop_flame_loop".into()))
        );
        assert_eq!(super::split_event_pair("Play_sniper_intro"), None);
    }

    #[test]
    fn story_mode_flashpoint_scope_and_cache_key_isolate_open_world_from_esseles() {
        assert!(super::is_story_mode_flashpoint("4611686033507370314")); // The Esseles
        assert!(super::is_story_mode_flashpoint("4611686027378771320")); // The Black Talon
        assert!(!super::is_story_mode_flashpoint("4611686019869492753")); // Tython
        assert!(!super::is_story_mode_flashpoint("4611686022825732973")); // Korriban
        assert!(!super::is_story_mode_flashpoint("4611686019047870293")); // Coruscant
        assert!(!super::is_story_mode_flashpoint(""));

        let open_key =
            super::area_enemy_cache_key("npc.shared.boss", false, "4611686019047870293");
        let fp_key =
            super::area_enemy_cache_key("npc.shared.boss", false, "4611686033507370314");
        assert_ne!(open_key, fp_key);

        let mut cache: std::collections::HashMap<
            (String, bool, bool),
            std::sync::Arc<super::AreaEnemySpec>,
        > = std::collections::HashMap::new();
        let make_spec = |hp| {
            std::sync::Arc::new(super::AreaEnemySpec {
                fight: swtor_world::arsenal::NpcFight {
                    kit: swtor_world::arsenal::Kit::default(),
                    rank: swtor_prep::stats::NpcRank::Boss,
                    toughness: 11,
                    level: 10,
                    max_hp: hp,
                    armour: 0,
                },
                aggro_cm: 1200,
                friend_aggro_cm: 0,
                reach_cm: 500,
                dual_wielding: false,
                blade: sim::Blade::None,
            })
        };
        cache.insert(open_key.clone(), make_spec(400_000));
        cache.insert(fp_key.clone(), make_spec(100_000));
        assert_eq!(cache[&open_key].fight.max_hp, 400_000);
        assert_eq!(cache[&fp_key].fight.max_hp, 100_000);
    }
}

#[cfg(test)]
mod script_selection_tests {
    use super::*;
    use swtor_world::appearance_script::Start;
    use swtor_world::effect_program::State;

    /// The plans of an ability, or `None` without a game install.
    fn plans(name: &str) -> Option<Vec<swtor_world::appearance_script::ScriptPlan>> {
        let root = tor_vfs::Install::find()?;
        let install = tor_vfs::Install::open(&root).ok()?;
        let catalog = swtor_world::catalog::PrototypeCatalog::with_abilities(&install);
        let source = swtor_world::catalog::InstallSource {
            install: &install,
            catalog: &catalog,
        };
        Some(ability_script_plans(&install, &catalog, &source, None, name, "Saber"))
    }

    fn find<'a>(
        plans: &'a [swtor_world::appearance_script::ScriptPlan],
        script: &str,
    ) -> Option<&'a swtor_world::appearance_script::ScriptPlan> {
        plans.iter().find(|p| p.name.eq_ignore_ascii_case(script))
    }

    /// Whether a plan plays for this state and hit result.
    fn plays(p: &swtor_world::appearance_script::ScriptPlan, state: &State, result: i64) -> bool {
        p.gate
            .as_ref()
            .is_none_or(|g| g.open(&g.program.plays(state), Some(result)))
    }

    /// Traces real abilities from the install through the compiled reaction
    /// path: the ability's script plans, the script runner with a combat
    /// result, the routing of each target action, the reaction inputs and
    /// the network walk to a clip. Every printed line is one reaction that
    /// would play. Without an install it does nothing.
    #[test]
    fn live_reactions_resolve_through_the_networks() {
        use swtor_world::appearance_script::{Context, EffResult, Output, Run};
        let Some(root) = tor_vfs::Install::find() else { return };
        let install = tor_vfs::Install::open(&root).unwrap();
        let catalog = swtor_world::catalog::PrototypeCatalog::with_abilities(&install);
        let source = swtor_world::catalog::InstallSource { install: &install, catalog: &catalog };
        let table =
            swtor_world::actions::table(&install, swtor_world::actions::HUMANOID_ACTIONS).unwrap();
        let folder = "/resources/anim/humanoid/bmanew";
        let caster = play::EntityId(1);
        let target = play::EntityId(2);
        // Every clip note the scripts wait for on a strike: the clip's
        // start, the weapon's swing and hit on each hand, a shot, the end.
        let notes = [0u32, 18, 64, 12, 65, 7, 1, 2];
        let mut seen: std::collections::BTreeMap<(String, i64, String), Vec<String>> =
            Default::default();
        let mut pick_first = |_: &[f32]| 0usize;
        // Slash, and the first abilities of four classes whose scripts ask
        // the target for a defence.
        let defence = |a: &str| {
            ["parry", "deflect", "dodge", "glance", "block"]
                .iter()
                .any(|d| a.eq_ignore_ascii_case(d))
        };
        let mut traced: Vec<(String, &str)> = vec![("abl.jedi_knight.slash".into(), "Saber")];
        for (prefix, weapon) in [
            ("abl.jedi_knight.", "Saber"),
            ("abl.sith_warrior.", "Saber"),
            ("abl.smuggler.", "Pistol"),
            ("abl.agent.", "Rifle"),
        ] {
            let found = catalog.names_starting_with(prefix).into_iter().find(|name| {
                ability_script_plans(&install, &catalog, &source, Some(&table), name, weapon)
                    .iter()
                    .any(|p| p.script.actions.iter().any(|a| a.who == fmt_swtor::gom::epp::Who::Target && defence(&a.action)))
            });
            if let Some(name) = found {
                traced.push((name, weapon));
            }
        }
        assert!(traced.len() >= 4, "{traced:?}");
        for (ability, weapon) in &traced {
            let ability = ability.as_str();
            let results: &[i64] = &[1, 32, 31, 53, 62, 30];
            let id = play::AbilityId(1);
            let plans = ability_script_plans(&install, &catalog, &source, Some(&table), ability, weapon);
            assert!(!plans.is_empty(), "{ability}: no script plans");
            for &result in results {
                for plan in &plans {
                    if let Some(g) = &plan.gate
                        && !g.open(&g.program.plays(&swtor_world::effect_program::State::default()), Some(result))
                    {
                        continue;
                    }
                    let ctx = Context {
                        target_exists: true,
                        caster_weapons: plan.caster_weapons.clone(),
                        ..Default::default()
                    };
                    let mut run = Run::new(&plan.script);
                    run.add_result(EffResult(result));
                    let mut out = run.start(&plan.script, &ctx);
                    for n in notes {
                        out.extend(run.caster_note(&plan.script, &ctx, n));
                    }
                    out.extend(run.end(&plan.script, &ctx));
                    for o in out {
                        let Output::Action(i) = o else { continue };
                        let a = &plan.script.actions[i];
                        let routed = viewer_bodies::driven::target_action(a, caster, Some(target), id, result);
                        let line = match routed {
                            Err(why) => format!("{} plays nothing ({why})", a.action),
                            Ok(t) => {
                                let mut clips = Vec::new();
                                for (defender, bearing) in [
                                    (swtor_world::clipset::Weapon::Saber, 0.0),
                                    (swtor_world::clipset::Weapon::Saber, -90.0),
                                    (swtor_world::clipset::Weapon::Rifle, 180.0),
                                ] {
                                    let inputs = viewer_bodies::driven::reaction_inputs(defender, false, bearing);
                                    let c = swtor_world::actions::resolve_action(
                                        &install, folder, &table, &t.action, &inputs, &mut pick_first,
                                    )
                                    .map(|r| r.clip)
                                    .unwrap_or_else(|e| format!("none ({e})"));
                                    clips.push(format!("{defender:?}@{bearing}: {c}"));
                                }
                                format!("{} -> {}", t.action, clips.join(", "))
                            }
                        };
                        println!("{ability} result {result} {} step {}: {line}", plan.name, a.step);
                        seen.entry((ability.to_string(), result, a.action.clone()))
                            .or_default()
                            .push(line);
                    }
                }
            }
        }
        // A landed blow of Slash shows its damage overlays; a parried one
        // shows none.
        let slash = |result: i64, action: &str| {
            seen.get(&("abl.jedi_knight.slash".into(), result, action.into()))
                .cloned()
                .unwrap_or_default()
        };
        assert!(
            slash(32, "OverlayCritDamage")
                .iter()
                .any(|l| l.contains("Saber@0: ad_dg_saber_2h_crit_damage_north")),
            "{:?}",
            slash(32, "OverlayCritDamage")
        );
        // A two-step value node (the rifle damage network's cover switch)
        // walks to a clip.
        let any_damage_rifle = seen
            .iter()
            .filter(|((_, r, a), _)| *r == 1 && a == "Damage")
            .flat_map(|(_, lines)| lines)
            .any(|l| l.contains("Rifle@180: dg_"));
        assert!(any_damage_rifle, "no Damage reaction resolved for a rifle");
        assert!(
            slash(31, "OverlayDamage").iter().all(|l| l.contains("plays nothing")),
            "{:?}",
            slash(31, "OverlayDamage")
        );
    }

    /// Resolves every target action named in the file `REACTION_LIST` (one
    /// per line) for eight weapons and four sides, and prints the actions
    /// whose walk stops at a node it cannot read or at a broken graph. Run by
    /// hand with `--ignored --nocapture`.
    #[test]
    #[ignore]
    fn census_reaction_walks() {
        use swtor_world::clipset::Weapon;
        let Some(root) = tor_vfs::Install::find() else { return };
        let install = tor_vfs::Install::open(&root).unwrap();
        let table =
            swtor_world::actions::table(&install, swtor_world::actions::HUMANOID_ACTIONS).unwrap();
        let list = std::fs::read_to_string(std::env::var("REACTION_LIST").unwrap()).unwrap();
        let mut counts = std::collections::BTreeMap::<String, usize>::new();
        for action in list.lines().map(str::trim).filter(|l| !l.is_empty()) {
            for weapon in [
                Weapon::Unarmed, Weapon::Saber, Weapon::DualSaber, Weapon::Staff,
                Weapon::Pistol, Weapon::DualPistol, Weapon::Rifle, Weapon::Cannon,
            ] {
                for bearing in [0.0, -90.0, 180.0, 90.0] {
                    let inputs = viewer_bodies::driven::reaction_inputs(weapon, false, bearing);
                    let r = swtor_world::actions::resolve_action(
                        &install, "/resources/anim/humanoid/bmanew", &table, action, &inputs, &mut |_| 0,
                    );
                    let key = match &r {
                        Ok(_) => "ok".to_string(),
                        Err(e) if e.contains("Unread") || e.contains("Broken") || e.contains("NoState") => {
                            println!("{action} {weapon:?} {bearing}: {e}");
                            "walk".into()
                        }
                        Err(e) if e.contains("fits these inputs") => {
                            if std::env::var("REACTION_ALL").is_ok() {
                                println!("{action} {weapon:?} {bearing}: {e}");
                            }
                            "no copy fits".into()
                        }
                        Err(e) if e.contains("no action") => "not in table".into(),
                        Err(e) => {
                            if std::env::var("REACTION_ALL").is_ok() {
                                println!("{action} {weapon:?} {bearing}: {e}");
                            }
                            "other".into()
                        }
                    };
                    *counts.entry(key).or_default() += 1;
                }
            }
        }
        println!("{counts:?}");
    }

    /// Resolves the attack and reaction actions for the creature and droid
    /// body types in `data/anim/bodies.txt`, through each body's own action
    /// table and networks, and prints what each gives. Run by hand with
    /// `--ignored --nocapture`.
    #[test]
    #[ignore]
    fn census_creature_actions() {
        let Some(root) = tor_vfs::Install::find() else { return };
        let install = tor_vfs::Install::open(&root).unwrap();
        let bodies = include_str!("../../../data/anim/bodies.txt");
        let actions = ["Attack", "Attack2", "Attack4", "Attack5", "Attack6", "KillBlow", "RangeShoot", "RangeFire", "Damage", "OverlayDamage", "Parry", "Dodge"];
        let mut counts = std::collections::BTreeMap::<String, usize>::new();
        for line in bodies.lines().filter(|l| !l.starts_with('#') && !l.trim().is_empty()) {
            let mut parts = line.split_whitespace();
            let (Some(body), Some(folder)) = (parts.next(), parts.next()) else { continue };
            if folder.starts_with("humanoid") {
                continue;
            }
            let Some(table) = swtor_world::actions::cached_table_for_body(&install, body) else {
                println!("{body}: no action table");
                continue;
            };
            let anim_path = format!("/resources/anim/{folder}");
            let mut row = Vec::new();
            for action in actions {
                let inputs = viewer_bodies::driven::reaction_inputs(swtor_world::clipset::Weapon::Unarmed, false, 0.0);
                let r = swtor_world::actions::resolve_action(&install, &anim_path, &table, action, &inputs, &mut |_| 0);
                match r {
                    Ok(r) => {
                        *counts.entry(format!("{action} ok")).or_default() += 1;
                        row.push(format!("{action}={}", r.clip));
                    }
                    Err(e) => {
                        *counts.entry(format!("{action} fails")).or_default() += 1;
                        row.push(format!("{action}: {}", e.chars().take(90).collect::<String>()));
                    }
                }
            }
            println!("{body}: {}", row.join(" | "));
        }
        println!("{counts:?}");
    }

    /// Resolves an NPC's basic swing and a gun's shots with the inputs a
    /// body sets for its own actions. The swings must face the target and
    /// change hands, and the shots must be the standing ones. Without an
    /// install it does nothing.
    #[test]
    fn live_npc_swings_face_their_target_and_guns_fire_the_standing_shot() {
        use swtor_world::clipset::Weapon;
        let Some(root) = tor_vfs::Install::find() else { return };
        let install = tor_vfs::Install::open(&root).unwrap();
        let table =
            swtor_world::actions::table(&install, swtor_world::actions::HUMANOID_ACTIONS).unwrap();
        let folder = "/resources/anim/humanoid/bmanew";
        let resolve = |action: &str, weapon: Weapon, swing: u32| {
            let inputs = viewer_bodies::driven::caster_inputs(weapon, 0.0, swing);
            swtor_world::actions::resolve_action(&install, folder, &table, action, &inputs, &mut |_| 0)
                .map(|r| r.clip)
                .unwrap()
        };
        // The NPC flurry's `Attack` with two lightsabers swings forward with
        // each hand in turn.
        let swings: Vec<String> = (0..4).map(|n| resolve("Attack", Weapon::DualSaber, n)).collect();
        println!("dual saber swings: {swings:?}");
        assert!(swings.iter().all(|c| c.starts_with("cb_2saber_attack_right_")), "{swings:?}");
        assert!(swings.iter().any(|c| c.ends_with("_1") || c.ends_with("_2") || c.ends_with("_3")));
        assert!(swings.iter().any(|c| c.ends_with("_6") || c.ends_with("_7") || c.ends_with("_8")));
        let single = resolve("Attack", Weapon::Saber, 0);
        assert!(single.starts_with("cb_saber_attack_right_"), "{single}");
        // A gun's shots play the standing shot, not the one made on the move.
        for (action, weapon, clip) in [
            ("RangeShoot", Weapon::Pistol, "cb_pistol_fire_1"),
            ("RangeFireRapid", Weapon::Pistol, "cb_pistol_fire_3"),
            ("RangeShoot", Weapon::Rifle, "cb_rifle_fire_1"),
        ] {
            assert_eq!(resolve(action, weapon, 0), clip, "{action} with a {weapon:?}");
        }
    }

    /// Finds the abilities of the eight classes whose hit lands as a
    /// flurry, counting each open hit site's blows as the script runner
    /// does, and resolves each blow's swing with its `ChainCounter` value.
    /// Strike must land three blows that play the three slash clips in
    /// order. Without an install it does nothing.
    #[test]
    fn live_flurries_play_their_swings_in_order() {
        use swtor_world::appearance_script::Start;
        use swtor_world::effect_program::{State, flurry_blows, flurry_spacing_ms};
        let Some(root) = tor_vfs::Install::find() else { return };
        let install = tor_vfs::Install::open(&root).unwrap();
        let catalog = swtor_world::catalog::PrototypeCatalog::with_abilities(&install);
        let source = swtor_world::catalog::InstallSource { install: &install, catalog: &catalog };
        let table =
            swtor_world::actions::table(&install, swtor_world::actions::HUMANOID_ACTIONS).unwrap();
        let mut names: Vec<(String, &str)> = vec![("abl.flurry.jedi_knight.strike_optimize".into(), "Saber")];
        for (prefix, weapon) in [
            ("abl.flurry.", "Saber"),
            ("abl.jedi_knight.", "Saber"),
            ("abl.sith_warrior.", "Saber"),
            ("abl.jedi_consular.", "Saber"),
            ("abl.sith_inquisitor.", "Saber"),
            ("abl.trooper.", "Rifle"),
            ("abl.bounty_hunter.", "Pistol"),
            ("abl.smuggler.", "Pistol"),
            ("abl.agent.", "Rifle"),
        ] {
            names.extend(catalog.names_starting_with(prefix).into_iter().map(|n| (n, weapon)));
        }
        let mut strike = None;
        let mut found = 0;
        for (name, weapon) in &names {
            let plans = ability_script_plans(&install, &catalog, &source, Some(&table), name, weapon);
            let mut sites = Vec::new();
            let mut program = None;
            for p in plans.iter().filter(|p| p.start == Start::Hit) {
                if let Some(g) = &p.gate
                    && g.open(&g.program.plays(&State::default()), Some(1))
                {
                    sites.push((g.site, p.name.as_str()));
                    program = Some(g.program.clone());
                }
            }
            let Some(program) = program else { continue };
            let site_blows: Vec<u32> = sites.iter().map(|(s, _)| program.blows_at(*s)).collect();
            let blows = flurry_blows(&program, &sites);
            if blows < 2 {
                continue;
            }
            found += 1;
            // The caster action the use plays first, which the blows replay.
            let action = plans
                .iter()
                .filter(|p| p.start == Start::Use)
                .flat_map(|p| p.script.actions.iter())
                .find(|a| a.who == fmt_swtor::gom::epp::Who::Caster && !a.overlay)
                .map(|a| a.action.clone());
            let mut clips = Vec::new();
            let mut changes = false;
            if let Some(action) = &action {
                let w = match *weapon {
                    "Rifle" => swtor_world::clipset::Weapon::Rifle,
                    "Pistol" => swtor_world::clipset::Weapon::Pistol,
                    _ => swtor_world::clipset::Weapon::Saber,
                };
                changes = swtor_world::actions::changes_with_blows(
                    &install,
                    "/resources/anim/humanoid/bmanew",
                    &table,
                    action,
                    &viewer_bodies::driven::reaction_inputs(w, false, 0.0),
                );
                for chain in 1..=blows {
                    let mut inputs = viewer_bodies::driven::reaction_inputs(w, false, 0.0);
                    inputs.set("ChainCounter", &chain.to_string());
                    let c = swtor_world::actions::resolve_action(
                        &install, "/resources/anim/humanoid/bmanew", &table, action, &inputs, &mut |_| 0,
                    )
                    .map(|r| r.clip)
                    .unwrap_or_else(|e| format!("none ({})", e.chars().take(60).collect::<String>()));
                    clips.push(c);
                }
            }
            println!(
                "{name}: {blows} blows {site_blows:?}, {} ms apart, action {action:?}, {}: {clips:?}",
                flurry_spacing_ms(blows),
                if changes { "a swing per blow" } else { "one clip" }
            );
            if name.ends_with("strike_optimize") || name.ends_with("assault_optimize") {
                assert!(changes, "{name} plays a swing per blow");
            }
            if name == "abl.flurry.jedi_knight.strike_optimize" && strike.is_none() {
                strike = Some((blows, clips));
            }
        }
        println!("{found} abilities land as flurries");
        // The fight lands each blow as its own strike: the opening as the
        // first hit and the swing's two blows as follow-ups at half of the
        // swing each. Hammer Shot shares its one shot among seven blows.
        let (tables, _) = swtor_world::combat::Tables::read(&source);
        let keys = swtor_world::combat::Keys::default();
        let caster = swtor_world::combat::Caster {
            off_hand: None,
            attacker: swtor_world::combat::Attacker::Player,
            level: 75,
            bonus_damage: 0.0,
            weapon: tables.weapon.damage(0xe000_34eb_16dd_a0f6, 3, 75),
        };
        for (n, follow_ups) in [
            ("abl.flurry.jedi_knight.strike_optimize", 2),
            ("abl.flurry.sith_warrior.assault_optimize", 2),
            ("abl.trooper.hammer_shot", 6),
        ] {
            let (book, _) = swtor_world::abilities::Catalog::read(&source, &[n.to_string()]);
            let a = book.by_name(n).expect(n);
            let def = swtor_world::combat::definition_from_record(a, &tables, &keys, caster).unwrap();
            println!(
                "{n}: flurry {:?}; first hit {} with formula percent {:?}; follow-ups {:?} at percent {:?}",
                a.flurry,
                def.damage,
                def.formula.map(|f| f.percent),
                def.follow_ups,
                def.follow_up_formulas.iter().map(|f| f.percent).collect::<Vec<_>>()
            );
            assert_eq!(def.follow_ups.len(), follow_ups, "{n}");
        }
        let (blows, clips) = strike.expect("Strike lands as a flurry");
        assert_eq!(blows, 3);
        assert_eq!(
            clips,
            ["cb_knight_saber_slash_1", "cb_knight_saber_slash_2", "cb_knight_saber_slash_3"]
        );
    }

    /// Lists, for every ability of three classes, the caster animations each
    /// script plays and the phase the script starts in. Run by hand with
    /// `--ignored --nocapture`.
    #[test]
    #[ignore]
    fn census_caster_actions_by_phase() {
        let Some(root) = tor_vfs::Install::find() else { return };
        let install = tor_vfs::Install::open(&root).unwrap();
        let catalog = swtor_world::catalog::PrototypeCatalog::with_abilities(&install);
        let source = swtor_world::catalog::InstallSource { install: &install, catalog: &catalog };
        let table =
            swtor_world::actions::table(&install, swtor_world::actions::HUMANOID_ACTIONS).unwrap();
        let mut counts = std::collections::BTreeMap::<String, usize>::new();
        let names: Vec<String> = std::env::var("CENSUS_ABILITIES")
            .map(|v| v.split(',').map(str::to_string).collect())
            .unwrap_or_else(|_| {
                ["abl.sith_inquisitor.", "abl.trooper.", "abl.jedi_knight."]
                    .iter()
                    .flat_map(|p| catalog.names_starting_with(p))
                    .collect()
            });
        for name in names {
            for p in ability_script_plans(&install, &catalog, &source, Some(&table), &name, "Saber") {
                for (i, a) in p.script.actions.iter().enumerate() {
                    if a.who != fmt_swtor::gom::epp::Who::Caster || a.overlay {
                        continue;
                    }
                    let choices = &p.action_clips[i];
                    let looped = choices.first().is_some_and(|c| c.looped);
                    let loop_name = a.action.to_ascii_lowercase().contains("loop")
                        || choices.iter().any(|c| c.clip.to_ascii_lowercase().contains("loop"));
                    let key = format!(
                        "{:?} step1={} looped={looped} loop_name={loop_name} choices={}",
                        p.start,
                        a.step == 1,
                        !choices.is_empty()
                    );
                    *counts.entry(key).or_default() += 1;
                    let clips: Vec<&str> = choices.iter().map(|c| c.clip.as_str()).collect();
                    println!(
                        "{name} {} {:?} step {} trigger {:?} {} looped={looped} full={} clips={clips:?}",
                        p.name,
                        p.start,
                        a.step,
                        a.trigger,
                        a.action,
                        choices.first().is_some_and(|c| c.full_body)
                    );
                }
            }
        }
        for (k, v) in counts {
            println!("COUNT {k}: {v}");
        }
    }

    #[test]
    fn force_lightning_loops_on_use_and_ends_on_removal() {
        let Some(p) = plans("abl.sith_inquisitor.force_lightning") else { return };
        let looped = find(&p, "epp.sith_inquisitor.force_lightning.channel_loop").expect("loop");
        assert_eq!(looped.start, Start::Use);
        let end = find(&p, "epp.sith_inquisitor.force_lightning.channel_end").expect("end");
        assert_eq!(end.start, Start::End);
        assert!(plays(end, &State::default(), 1));
    }

    #[test]
    fn mortar_volley_picks_its_band_by_distance() {
        let Some(p) = plans("abl.trooper.mortar_volley") else { return };
        let band = |d: f32| -> Vec<String> {
            let s = State { distance: Some(d), ..Default::default() };
            p.iter()
                .filter(|x| x.name.contains("tick_") && plays(x, &s, 1))
                .map(|x| x.name.clone())
                .collect()
        };
        assert_eq!(band(50.0), vec!["epp.trooper.mortar_volley.tick_long_range_new"]);
        assert_eq!(band(15.0), vec!["epp.trooper.mortar_volley.tick_mid_range_new"]);
        assert_eq!(band(5.0), vec!["epp.trooper.mortar_volley.tick_short_range_new"]);
    }

    #[test]
    fn force_leap_leaps_and_roots_only_on_a_landed_hit() {
        let Some(p) = plans("abl.jedi_knight.force_leap") else { return };
        let s = State::default();
        let leap = find(&p, "epp.jedi_knight.force_leap.force_leap").expect("leap");
        assert!(plays(leap, &s, 1));
        // The no-charge variant needs a buff the caster does not have.
        let instant = find(&p, "epp.jedi_knight.force_leap.instant_no_charge").expect("instant");
        assert!(!plays(instant, &s, 1));
        // The root plays on a hit, not on a parry.
        let roots: Vec<_> = p
            .iter()
            .filter(|x| x.name.eq_ignore_ascii_case("epp.agent.leg_shot.debuff"))
            .collect();
        assert!(roots.iter().any(|x| plays(x, &s, 1)));
        assert!(!roots.iter().any(|x| plays(x, &s, 31)));
    }

    #[test]
    fn ravage_slows_only_with_its_talent() {
        let Some(p) = plans("abl.sith_warrior.ravage") else { return };
        let s = State::default();
        assert!(p.iter().any(|x| x.name.contains("ravage.cast") && plays(x, &s, 1)));
        assert!(
            !p.iter()
                .any(|x| x.name.eq_ignore_ascii_case("epp.agent.leg_shot.debuff") && plays(x, &s, 1))
        );
    }

    #[test]
    fn full_auto_exits_on_removal() {
        let Some(p) = plans("abl.trooper.full_auto") else { return };
        let exit = find(&p, "epp.trooper.full_auto.exit").expect("exit");
        assert_eq!(exit.start, Start::End);
        let damage = find(&p, "epp.trooper.full_auto.damage").expect("damage");
        assert_eq!(damage.start, Start::Hit);
        assert!(plays(damage, &State::default(), 1));
        assert!(!plays(damage, &State::default(), 30));
    }

    #[test]
    fn armory_caches_by_advanced_class() {
        let guardian = swtor_world::arsenal::advanced_kit("jedi_knight", "guardian");
        let sentinel = swtor_world::arsenal::advanced_kit("jedi_knight", "sentinel");
        let mut cache: std::collections::HashMap<
            (&'static str, String, u8, [u8; 8]),
            &'static str,
        > = std::collections::HashMap::new();
        cache.insert((guardian.advanced, "defense".into(), 80, [255; 8]), "guardian");
        cache.insert((sentinel.advanced, "combat".into(), 80, [255; 8]), "sentinel");
        assert_eq!(cache.len(), 2);
        assert_eq!(
            cache.get(&(guardian.advanced, "defense".into(), 80, [255; 8])),
            Some(&"guardian")
        );
        assert_eq!(
            cache.get(&(sentinel.advanced, "combat".into(), 80, [255; 8])),
            Some(&"sentinel")
        );
    }

    #[test]
    fn player_armor_weight_matches_advanced_class_proficiency() {
        use fmt_swtor::gom::known::{ARMOR_HEAVY_STANDARD, ARMOR_LIGHT, ARMOR_MEDIUM};

        assert_eq!(player_armor_weight(0, "defense"), ARMOR_HEAVY_STANDARD);
        assert_eq!(player_armor_weight(0, "Defense (Guardian)"), ARMOR_HEAVY_STANDARD);
        assert_eq!(player_armor_weight(0, "combat"), ARMOR_MEDIUM);
        assert_eq!(player_armor_weight(0, "Combat (Sentinel)"), ARMOR_MEDIUM);
        assert_eq!(player_armor_weight(1, "shield_specialist"), ARMOR_HEAVY_STANDARD);
        assert_eq!(player_armor_weight(1, "gunnery"), ARMOR_HEAVY_STANDARD);
        assert_eq!(player_armor_weight(2, "immortal"), ARMOR_HEAVY_STANDARD);
        assert_eq!(player_armor_weight(2, "carnage"), ARMOR_MEDIUM);
        assert_eq!(player_armor_weight(3, "shield_tech"), ARMOR_HEAVY_STANDARD);
        assert_eq!(player_armor_weight(3, "arsenal"), ARMOR_HEAVY_STANDARD);
        assert_eq!(player_armor_weight(4, "telekinetics"), ARMOR_LIGHT);
        assert_eq!(player_armor_weight(5, "sharpshooter"), ARMOR_MEDIUM);
        assert_eq!(player_armor_weight(6, "deception"), ARMOR_LIGHT);
        assert_eq!(player_armor_weight(7, "marksmanship"), ARMOR_MEDIUM);
        assert_eq!(player_armor_weight(99, ""), ARMOR_LIGHT);
    }

    /// Worn gear reaches the player's unit: Endurance raises maximum health
    /// (keeping the health's share), critical rating raises critical chance
    /// and the critical bonus, alacrity rating speeds the player up, and
    /// the worn armour's rating sets armour by the game's level 75 numbers.
    /// An item's own armour stat is not counted twice.
    #[test]
    fn gear_to_unit_stats_pipeline_updates_hp_crit_alacrity_and_armor() {
        use swtor_world::arsenal::{player_ratings, player_sheet};
        let tables = swtor_world::combat::Tables::default();
        let keys = swtor_world::combat::Keys::default();
        let practice = swtor_world::arsenal::Practice::default();
        let bare = player_sheet(&tables, &keys, &practice, &player_ratings(75, [], 0.0));
        let worn = player_ratings(
            75,
            [(5, 1_000.0), (156, 2_000.0), (255, 1_500.0), (48, 99_999.0)],
            6_000.0,
        );
        assert_eq!(worn.armour, 6_000.0);
        let geared = player_sheet(&tables, &keys, &practice, &worn);

        let mut me = sim::Unit::new(PLAYER, 100, [0, 0, 0], false);
        apply_sheet(&mut me, &bare);
        assert_eq!(me.hp, me.max_hp, "a new sheet on a full unit leaves it full");
        assert_eq!(me.pace, 100);
        assert_eq!(me.stats.armour, 0);
        let bare_max = me.max_hp;
        let bare_crit = me.stats.crit;
        let bare_surge = me.stats.surge;
        me.hp = me.max_hp / 2;

        apply_sheet(&mut me, &geared);
        // 1,000 Endurance at 14 health a point, in hundredths.
        assert_eq!(me.max_hp - bare_max, 1_000 * 14 * 100);
        assert_eq!(me.hp, me.max_hp / 2, "health keeps its share");
        assert!(me.stats.crit > bare_crit, "{} {bare_crit}", me.stats.crit);
        assert!(me.stats.surge > bare_surge, "{} {bare_surge}", me.stats.surge);
        assert!(me.pace > 100, "{}", me.pace);
        assert_eq!(me.stats.armour, sim::resolve::armour_reduction(6_000, 75));
        assert!(me.stats.armour > 0);
    }

    /// The whole chain on the live install: the armory as an area builds
    /// it, the player armed at levels 10 and 75, a real starter inventory,
    /// and the shipped level 80 gear, each through the same gear reading
    /// the panel sync uses. It prints what the player's unit ends up with.
    #[test]
    #[ignore = "reads the game install"]
    fn live_gear_reaches_the_player_unit() {
        let Some(root) = tor_vfs::Install::find() else {
            return;
        };
        let install = std::sync::Arc::new(tor_vfs::Install::open(&root).expect("install"));
        let catalog = std::sync::Arc::new(swtor_world::catalog::PrototypeCatalog::with_abilities(
            &install,
        ));
        let prep = prepare_arm(install.clone(), catalog.clone(), 0, String::new(), Some(10), [255; 8]);
        let armory = &prep.armory;
        // The practice foes, built from their real records.
        let mut foes: Vec<_> = armory.foes.iter().collect();
        foes.sort_by_key(|(name, _)| name.as_str());
        for (name, (fight, _)) in foes.iter().take(8) {
            let strongest = fight
                .kit
                .abilities
                .iter()
                .map(|(d, n)| (d.damage, n.as_str()))
                .max();
            eprintln!(
                "foe {name}: level {}, toughness {}, rank {:?}, health {}, armour {}, hardest hit {:?}",
                fight.level,
                fight.toughness,
                fight.rank,
                fight.max_hp / 100,
                fight.armour,
                strongest.map(|(d, n)| (d / 100, n))
            );
        }
        let mut g = crate::new_game(false);
        for level in [10u8, 75] {
            arm_player(&mut g, armory, &install, 0, "", Some(level));
            let me = g.world.unit(PLAYER).unwrap();
            eprintln!(
                "level {level}, no gear read: health {}, bonus damage {}, crit {}, surge {}, armour {}, pace {}",
                me.max_hp / 100,
                me.stats.bonus_damage,
                me.stats.crit,
                me.stats.surge,
                me.stats.armour,
                me.pace
            );
            assert_eq!(me.hp, me.max_hp);
            assert!(me.stats.bonus_damage > 0, "the weapon's power and base Mastery");
        }
        // A real starter inventory at level 10, armed at level 10 first as
        // a level change does in the game.
        arm_player(&mut g, armory, &install, 0, "", Some(10));
        let mut inv = crate::flash::inventory_ui::PlayerInventory::default();
        inv.ensure_seeded("Jedi Knight", 10, Some(&install), Some(&catalog));
        let records = inv.equipped_records();
        eprintln!("starter records: {records:?}, armour {}", inv.total_armor_rating());
        assert!(!records.is_empty());
        let gear = gear_of(armory, &install, &catalog, &records, inv.total_armor_rating());
        eprintln!("starter gear stats: {:?}", gear.stats);
        sync_player_gear(&mut g, armory, gear, 10);
        let me = g.world.unit(PLAYER).unwrap();
        eprintln!(
            "level 10 starter gear: health {}, bonus damage {}, armour {}",
            me.max_hp / 100,
            me.stats.bonus_damage,
            me.stats.armour
        );
        // The shipped level 80 gear, which carries stats of its own.
        let shipped = include_str!("../../../data/combat/loadout.txt");
        let records: Vec<String> = shipped
            .lines()
            .map(|l| l.split('#').next().unwrap_or_default().trim())
            .filter_map(|l| l.split_whitespace().nth(1).map(str::to_string))
            .collect();
        let gear = gear_of(armory, &install, &catalog, &records, 0);
        assert!(!gear.stats.is_empty(), "the shipped gear carries stats");
        sync_player_gear(&mut g, armory, gear, 80);
        let me = g.world.unit(PLAYER).unwrap().clone();
        let (ratings, sheet) = player_sheet().expect("a sheet");
        eprintln!("level 80 shipped gear ratings: {ratings:?}");
        eprintln!("level 80 shipped gear sheet: {sheet:?}");
        eprintln!(
            "level 80 shipped gear unit: health {}, stats {:?}, pace {}",
            me.max_hp / 100,
            me.stats,
            me.pace
        );
        assert!(me.stats.crit > 50 && me.stats.surge > 500 && me.pace > 100);
    }

    #[test]
    fn sync_player_armor_updates_player_unit_armour_stat() {
        let mut g = crate::new_game(false);
        sync_player_armor(&mut g, 500, 10);
        let me = g.world.unit(PLAYER).expect("player");
        assert_eq!(me.stats.armour, sim::resolve::armour_reduction(500, 10));
        assert!(me.stats.armour > 0);

        sync_player_armor(&mut g, 0, 10);
        let me = g.world.unit(PLAYER).expect("player");
        assert_eq!(me.stats.armour, 0);
    }

    #[test]
    fn push_sound_event_name_splits_pairs_and_deduplicates() {
        let mut out = Vec::new();
        push_sound_event_name(
            &mut out,
            " Play_ability_sithinquisitor_forcelightning_targetloop,Stop_ability_sithinquisitor_forcelightning_targetloop ",
        );
        push_sound_event_name(
            &mut out,
            "play_ability_sithinquisitor_forcelightning_targetloop",
        );
        push_sound_event_name(&mut out, "Play_damage_lightsaber_clash");
        assert_eq!(
            out,
            vec![
                "Play_ability_sithinquisitor_forcelightning_targetloop",
                "Play_damage_lightsaber_clash",
            ]
        );
    }

    #[test]
    fn fx_voice_matches_stop_scopes_by_source_entity_and_target_path() {
        let player_voice = FxVoice {
            path: vec![0x15fb_de0b, 0x0a2e_14bc],
            stop_event: "Stop_ability_sithinquisitor_forcelightning_casterloop".to_string(),
            source_entity: Some(EntityId(1)),
        };
        let enemy_voice = FxVoice {
            path: vec![0x15fb_de0b, 0x0a2e_14bc],
            stop_event: "Stop_ability_sithinquisitor_forcelightning_casterloop".to_string(),
            source_entity: Some(EntityId(2)),
        };
        let stops = [swtor_world::sfx::StopTarget {
            target: 0x15fb_de0b,
            fade_ms: 500,
        }];
        // Stopping enemy (EntityId(2)) by Wwise StopTarget must not stop player (EntityId(1)).
        assert_eq!(
            fx_voice_matches_stop(&player_voice, "", &stops, Some(EntityId(2))),
            None
        );
        assert_eq!(
            fx_voice_matches_stop(&enemy_voice, "", &stops, Some(EntityId(2))),
            Some(0.5)
        );
        // Stopping by string stop_event must also scope to source_entity.
        assert_eq!(
            fx_voice_matches_stop(
                &player_voice,
                "stop_ability_sithinquisitor_forcelightning_casterloop",
                &[],
                Some(EntityId(2)),
            ),
            None
        );
        assert_eq!(
            fx_voice_matches_stop(
                &player_voice,
                "stop_ability_sithinquisitor_forcelightning_casterloop",
                &[],
                Some(EntityId(1)),
            ),
            Some(0.0)
        );
        // Global stop (source_entity = None) matches either.
        assert_eq!(
            fx_voice_matches_stop(&player_voice, "", &stops, None),
            Some(0.5)
        );
    }

    #[test]
    fn fx_3d_attenuation_at_computes_single_pass_linear_falloff() {
        let mut world = bevy::prelude::World::new();
        let mut q = world.query::<(&Body, &GlobalTransform)>();
        let bodies = q.query(&world);
        assert_eq!(
            fx_3d_attenuation_at(
                Vec3::ZERO,
                None,
                5.0,
                25.0,
                25.0,
                1.0,
                Some(Vec3::new(3.0, 0.0, 0.0)),
                &bodies,
            ),
            1.0
        );
        let mid = fx_3d_attenuation_at(
            Vec3::ZERO,
            None,
            5.0,
            25.0,
            25.0,
            1.0,
            Some(Vec3::new(15.0, 0.0, 0.0)),
            &bodies,
        );
        assert!((mid - 0.5).abs() < 1e-5, "mid={mid}");
        assert_eq!(
            fx_3d_attenuation_at(
                Vec3::ZERO,
                None,
                5.0,
                25.0,
                25.0,
                1.0,
                Some(Vec3::new(25.0, 0.0, 0.0)),
                &bodies,
            ),
            0.0
        );
    }

    #[test]
    fn fx_layer_driver_handles_delay_repeat_times_and_forever_loop() {
        use bevy::audio::AudioSource;
        let mut app = App::new();
        app.add_plugins(MinimalPlugins);
        app.init_resource::<Assets<AudioSource>>();
        app.init_resource::<Assets<viewer_music::sfx::ScaledAudio>>();
        let dummy_handle = app
            .world_mut()
            .resource_mut::<Assets<AudioSource>>()
            .add(AudioSource {
                bytes: Vec::new().into(),
            });

        let ev = viewer_bodies::fx::AttenuatedSoundEvent {
            start_event: "Play_test".to_string(),
            stop_event: "Stop_test".to_string(),
            gain: 1.0,
            fade_in: 0.0,
            fade_out: 0.0,
            is_3d: false,
            world_pos: None,
            source_entity: Some(EntityId(99)),
            min_distance: 1.0,
            max_distance: 10.0,
            cutoff_distance: 10.0,
            volume_outside_cones: 1.0,
            delay: 0.0,
            always_play: true,
        };

        let layers = vec![
            viewer_music::sfx::CachedFxLayer {
                path: vec![1],
                choices: vec![dummy_handle.clone()],
                repeat: swtor_world::sfx::Repeat::Times {
                    count: 2,
                    gap: swtor_world::sfx::Gap::StartToStart {
                        base_ms: 0.0,
                        min_ms: 0.0,
                        max_ms: 0.0,
                    },
                },
                delay: 0.05,
                fade_in: 0.0,
            },
            viewer_music::sfx::CachedFxLayer {
                path: vec![2],
                choices: vec![dummy_handle],
                repeat: swtor_world::sfx::Repeat::Forever {
                    gap: swtor_world::sfx::Gap::BackToBack,
                },
                delay: 0.0,
                fade_in: 0.0,
            },
        ];

        let setup_layers = layers.clone();
        let setup_ev = ev.clone();
        app.add_systems(
            Startup,
            move |mut commands: Commands,
                  bodies: Query<(&Body, &GlobalTransform)>,
                  audio: Res<Assets<AudioSource>>,
                  mut scaled: ResMut<Assets<viewer_music::sfx::ScaledAudio>>| {
                let mut count = 0;
                let mut active_voices = Vec::new();
                spawn_fx_layers(
                    &mut commands,
                    &setup_layers,
                    &setup_ev,
                    1.0,
                    0.0,
                    &mut count,
                    &mut active_voices,
                    None,
                    &bodies,
                    &audio,
                    &mut scaled,
                    None,
                    None,
                );
            },
        );
        app.add_systems(Update, drive_fx_layers);

        // Startup spawns the 2 FxLayerDriver entities; Update runs drive_fx_layers once.
        app.update();
        let active_sounds = app
            .world_mut()
            .query::<&viewer_music::sfx::AbilitySound>()
            .iter(app.world())
            .count();
        assert_eq!(active_sounds, 1, "only Forever layer starts at t=0");

        let drivers = app
            .world_mut()
            .query::<&FxLayerDriver>()
            .iter(app.world())
            .count();
        assert_eq!(drivers, 2);
    }

    #[test]
    fn fx_2d_scaled_audio_with_fade_does_not_double_scale_volume() {
        use bevy::audio::AudioSource;
        let mut app = App::new();
        app.add_plugins(MinimalPlugins);
        app.init_resource::<Assets<AudioSource>>();
        app.init_resource::<Assets<viewer_music::sfx::ScaledAudio>>();
        let handle = app
            .world_mut()
            .resource_mut::<Assets<AudioSource>>()
            .add(AudioSource {
                bytes: Vec::new().into(),
            });

        let ev = viewer_bodies::fx::AttenuatedSoundEvent {
            start_event: "Play_2d".to_string(),
            stop_event: "Stop_2d".to_string(),
            gain: 0.5,
            fade_in: 0.0,
            fade_out: 0.5,
            is_3d: false,
            world_pos: None,
            source_entity: Some(EntityId(7)),
            min_distance: 1.0,
            max_distance: 10.0,
            cutoff_distance: 10.0,
            volume_outside_cones: 1.0,
            delay: 0.0,
            always_play: true,
        };

        app.add_systems(
            Startup,
            move |mut commands: Commands,
                  bodies: Query<(&Body, &GlobalTransform)>,
                  audio: Res<Assets<AudioSource>>,
                  mut scaled: ResMut<Assets<viewer_music::sfx::ScaledAudio>>| {
                spawn_fx_sound_entity(
                    &mut commands,
                    handle.clone(),
                    &[10],
                    &ev,
                    0.4,
                    0.0,
                    false,
                    None,
                    &bodies,
                    &audio,
                    &mut scaled,
                );
            },
        );
        app.update();

        let mut q = app.world_mut().query::<(Entity, &FxSoundScale)>();
        let (ent, scale_ref) = q.single(app.world()).expect("2D sound entity spawned");
        let scale = *scale_ref;
        assert!(app.world().entity(ent).get::<FxSound3d>().is_none());
        assert!((scale.base_vol - 0.2).abs() < 1e-5);
        assert!((scale.scaled_initial_vol - 0.2).abs() < 1e-5);

        let mut fade = app
            .world()
            .entity(ent)
            .get::<FxSoundFade>()
            .expect("FxSoundFade inserted for fade_out")
            .clone();
        let (sink_vol, despawn, remove_fade) =
            eval_fx_sound_fade_step(Some(&mut fade), None, Some(&scale), 1.0, 0.016);
        assert!(!despawn);
        assert!(!remove_fade);
        // ScaledAudio already carries 0.2 gain, so sink volume must stay 1.0 (not 0.2).
        assert!((sink_vol - 1.0).abs() < 1e-5, "sink_vol={sink_vol}");

        // Stopping mid-fade ramps down smoothly from 1.0 to 0.0 without jumping.
        fade.stopping = true;
        let (half_vol, despawn_mid, _) =
            eval_fx_sound_fade_step(Some(&mut fade), None, Some(&scale), 1.0, 0.25);
        assert!(!despawn_mid);
        assert!((half_vol - 0.5).abs() < 1e-5, "half_vol={half_vol}");
        let (_, despawn_end, _) =
            eval_fx_sound_fade_step(Some(&mut fade), None, Some(&scale), 1.0, 0.25);
        assert!(despawn_end);
    }

    #[test]
    fn fx_2d_scaled_audio_stopped_later_preserves_base_vol_and_scale() {
        use bevy::audio::AudioSource;
        let mut app = App::new();
        app.add_plugins(MinimalPlugins);
        app.init_resource::<Assets<AudioSource>>();
        app.init_resource::<Assets<viewer_music::sfx::ScaledAudio>>();
        let handle = app
            .world_mut()
            .resource_mut::<Assets<AudioSource>>()
            .add(AudioSource {
                bytes: Vec::new().into(),
            });

        // Spawned with no fade_in and no fade_out, then stopped with a 0.4s bank fade.
        let ev = viewer_bodies::fx::AttenuatedSoundEvent {
            start_event: "Play_loop".to_string(),
            stop_event: "Stop_loop".to_string(),
            gain: 0.5,
            fade_in: 0.0,
            fade_out: 0.0,
            is_3d: false,
            world_pos: None,
            source_entity: Some(EntityId(9)),
            min_distance: 1.0,
            max_distance: 10.0,
            cutoff_distance: 10.0,
            volume_outside_cones: 1.0,
            delay: 0.0,
            always_play: true,
        };

        app.add_systems(
            Startup,
            move |mut commands: Commands,
                  bodies: Query<(&Body, &GlobalTransform)>,
                  audio: Res<Assets<AudioSource>>,
                  mut scaled: ResMut<Assets<viewer_music::sfx::ScaledAudio>>| {
                spawn_fx_sound_entity(
                    &mut commands,
                    handle.clone(),
                    &[42],
                    &ev,
                    0.4,
                    0.0,
                    true,
                    None,
                    &bodies,
                    &audio,
                    &mut scaled,
                );
            },
        );
        app.update();

        app.add_systems(
            Update,
            |mut commands: Commands,
             mut voices: Query<(
                Entity,
                &FxVoice,
                Option<&FxLayerDriver>,
                Option<&mut FxSoundFade>,
                Option<&FxSoundScale>,
            )>| {
                apply_fx_stops(
                    &mut commands,
                    "Stop_loop",
                    &[],
                    Some(EntityId(9)),
                    0.4,
                    0.4,
                    &mut voices,
                );
            },
        );
        app.update();

        let mut q = app.world_mut().query::<(&FxSoundFade, &FxSoundScale)>();
        let (fade, scale) = q.single(app.world()).expect("FxSoundFade added on stop");
        let mut fade_copy = FxSoundFade {
            age: fade.age,
            target_vol: fade.target_vol,
            scaled_initial_vol: fade.scaled_initial_vol,
            fade_in: fade.fade_in,
            fade_out: fade.fade_out,
            stopping: fade.stopping,
            stop_age: fade.stop_age,
        };
        let (vol_at_start, despawn, _) =
            eval_fx_sound_fade_step(Some(&mut fade_copy), None, Some(scale), 1.0, 0.0);
        assert!(!despawn);
        assert!((vol_at_start - 1.0).abs() < 1e-5, "vol_at_start={vol_at_start}");
    }

    #[test]
    fn armory_voice_stealing_replaces_low_priority_foley_at_cap() {
        let mut app = App::new();
        app.add_plugins(MinimalPlugins);

        // Fill active voices to MOST_SOUNDS with low-priority distant NPC foley.
        let mut low_entities = Vec::new();
        for i in 0..viewer_music::sfx::MOST_SOUNDS {
            let e = app
                .world_mut()
                .spawn((
                    viewer_music::sfx::AbilitySound,
                    viewer_music::sfx::ActiveVoiceMeta {
                        priority: 25,
                        effective_gain: 0.2,
                        started_at: i as f64,
                        is_loop: false,
                        is_player: false,
                    },
                ))
                .id();
            low_entities.push((e, 25u8, 0.2f32, i as f64, false));
        }

        let stolen = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let stolen_c = stolen.clone();
        let active_init = low_entities.clone();
        app.add_systems(Startup, move |mut commands: Commands| {
            let mut active = active_init.clone();
            let mut count = active.len();
            // High-priority player ability must steal a slot.
            let ok = ensure_voice_slot(
                &mut commands,
                &mut active,
                &mut count,
                fmt_swtor::wwise::AudioPriorityClass::PlayerAbility.base_priority(),
                1.0,
            );
            assert!(ok);
            assert_eq!(count, viewer_music::sfx::MOST_SOUNDS - 1);
            stolen_c.store(true, std::sync::atomic::Ordering::SeqCst);
        });
        app.update();
        assert!(stolen.load(std::sync::atomic::Ordering::SeqCst));
        // The oldest lowest-priority voice (entity 0) was despawned.
        assert!(app.world().get_entity(low_entities[0].0).is_err());
    }

    #[test]
    fn armory_3d_sound_occlusion_attenuates_behind_collision_wall() {
        use fmt_swtor::math::V3;
        use swtor_world::collision::{Collision, Triangle};

        // Place a solid wall at z = 5.0 blocking line of sight between camera (0, 1.5, 0) and sound (0, 0.5, 10).
        let wall = vec![
            Triangle::new(
                V3::new(-10.0, -2.0, 5.0),
                V3::new(10.0, -2.0, 5.0),
                V3::new(10.0, 10.0, 5.0),
            ),
            Triangle::new(
                V3::new(-10.0, -2.0, 5.0),
                V3::new(10.0, 10.0, 5.0),
                V3::new(-10.0, 10.0, 5.0),
            ),
        ];
        let blocked_coll = Collision::from_triangles(wall);
        let clear_coll = Collision::default();

        let mut world = bevy::ecs::world::World::new();
        let mut q = world.query::<(&Body, &GlobalTransform)>();
        let bodies = q.query(&world);
        let cam = Some(Vec3::new(0.0, 1.5, 0.0));
        let src = Vec3::new(0.0, 0.5, 10.0);

        let clear_atten = fx_3d_attenuation_with_occlusion(
            src,
            None,
            2.0,
            40.0,
            50.0,
            1.0,
            cam,
            &bodies,
            Some(&clear_coll),
        );
        let occluded_atten = fx_3d_attenuation_with_occlusion(
            src,
            None,
            2.0,
            40.0,
            50.0,
            1.0,
            cam,
            &bodies,
            Some(&blocked_coll),
        );
        assert!(
            occluded_atten < clear_atten * 0.7,
            "expected wall occlusion to reduce attenuation: clear={clear_atten}, occluded={occluded_atten}"
        );
        assert!(occluded_atten > 0.1, "occluded sound should remain audible");
    }
}
