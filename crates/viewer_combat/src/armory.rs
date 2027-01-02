//! Ability metadata, kit/weapon loading, background asset builders, and FX audio.

use super::*;
use crate::spawn_ledger::{Hold, PostRules, SpawnLedger};
use viewer_music::vorbis::with_tables_read;

mod body_size;
mod foe_extra;
pub use body_size::body_radius_cm;
pub use foe_extra::*;

/// The on-screen names of the abilities the armory read, by id, so the log
/// and the bar can name a real ability.
pub static ABILITY_NAMES: std::sync::Mutex<Option<std::collections::HashMap<AbilityId, String>>> =
    std::sync::Mutex::new(None);

/// The game's own English name for each ability read, filled once by
/// [`arm`]. A name missing here falls back to the record name, tidied.
pub static GAME_NAMES: std::sync::Mutex<Option<std::collections::HashMap<AbilityId, String>>> =
    std::sync::Mutex::new(None);
/// Incremented whenever `GAME_NAMES`, `GAME_DESCRIPTIONS`, `ABILITY_ICONS`, or
/// `GAME_DESC_TOKENS` is updated so `flash_feed`'s bar cache invalidates cleanly
/// once background ability loading finishes.
pub static ABILITY_META_EPOCH: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// The game's own English tooltip description for each ability read, filled
/// once by [`arm`] from `str.abl` variant 1.
pub static GAME_DESCRIPTIONS: std::sync::Mutex<
    Option<std::collections::HashMap<AbilityId, String>>,
> = std::sync::Mutex::new(None);

/// Each read ability's icon, a file name in `/resources/gfx/icons/`, filled
/// by [`add_kit`] for the SWTOR HUD's bar.
pub static ABILITY_ICONS: std::sync::Mutex<Option<std::collections::HashMap<AbilityId, String>>> =
    std::sync::Mutex::new(None);

/// Parsed `ablDescriptionTokens` per ability, filled by [`add_kit`].
pub static GAME_DESC_TOKENS: std::sync::Mutex<
    Option<
        std::collections::HashMap<AbilityId, Vec<swtor_combat_data::abilities::DescriptionToken>>,
    >,
> = std::sync::Mutex::new(None);

pub fn desc_tokens_of(id: AbilityId) -> Vec<swtor_combat_data::abilities::DescriptionToken> {
    GAME_DESC_TOKENS
        .lock()
        .ok()
        .and_then(|map| map.as_ref().and_then(|m| m.get(&id).cloned()))
        .unwrap_or_default()
}

pub fn icon_of(id: AbilityId) -> Option<String> {
    ABILITY_ICONS
        .lock()
        .ok()
        .and_then(|icons| icons.as_ref().and_then(|i| i.get(&id).cloned()))
}

pub fn game_name(id: AbilityId) -> Option<String> {
    GAME_NAMES
        .lock()
        .ok()
        .and_then(|names| names.as_ref().and_then(|n| n.get(&id).cloned()))
}

pub fn game_description(id: AbilityId) -> String {
    GAME_DESCRIPTIONS
        .lock()
        .ok()
        .and_then(|descs| descs.as_ref().and_then(|d| d.get(&id).cloned()))
        .unwrap_or_default()
}

pub fn remember_name(id: AbilityId, label: String) {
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
pub struct EffectText {
    pub name: std::sync::Arc<str>,
    pub description: std::sync::Arc<str>,
    pub icon: std::sync::Arc<str>,
}

thread_local! {
    static EFFECT_TEXT: std::cell::RefCell<(u64, std::collections::HashMap<u64, EffectText>)> =
        std::cell::RefCell::new((u64::MAX, std::collections::HashMap::new()));
}

pub fn effect_text(id: AbilityId) -> EffectText {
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

pub fn name_of(a: AbilityId) -> String {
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
pub fn register_aura_texts(
    install: &tor_vfs::Install,
    texts: &[swtor_combat_data::auras::AuraText],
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
    let names = swtor_combat_data::abilities::localized_names(install, &lang, &name_refs);
    let descs = swtor_combat_data::abilities::localized_names(install, &lang, &desc_refs);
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

pub use openhero_state::{
    LoadoutRequest, PlayerModelRequest, StartupClock, TestAreaRequest, open_or_shared_install,
};

/// Active install language for localized ability names and descriptions
/// (`OPENHERO_LANG`, defaulting to `"en-us"`).
pub fn active_lang() -> String {
    std::env::var("OPENHERO_LANG")
        .ok()
        .map(|s| s.trim().to_ascii_lowercase())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "en-us".to_string())
}

/// What a player's kit is read for: the advanced class, the discipline, the
/// character's own level and the one they fight at, the utilities picked, the
/// main hand weapon's record, the kind of place (`place_key`) and whether
/// abilities are learned by level.
pub type KitKey = (
    &'static str,
    String,
    (u8, u8),
    [u8; 8],
    Option<String>,
    u8,
    bool,
);

/// Whether the player's kits hold only the abilities of the character's level
/// (`Gameplay::abilities_by_level`), rather than every one of the class.
static ABILITIES_BY_LEVEL: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);

/// Has the player's kits follow the setting, from the next one asked for on.
fn follow_ability_setting(g: &Game) {
    ABILITIES_BY_LEVEL.store(
        g.menu.gameplay.abilities_by_level,
        std::sync::atomic::Ordering::Relaxed,
    );
}

/// The player's kits read so far.
pub type PlayerKits =
    std::collections::HashMap<KitKey, std::sync::Arc<swtor_combat_data::arsenal::Kit>>;

/// The abilities read from the install for this fight: the player's kit for
/// each class and discipline, keyed by the class's settings name and the
/// discipline's, and the kit, rank and pull radius of each record the
/// practice foes fight as.
#[derive(Resource)]
pub struct Armory {
    /// The player's kits, built the first time a loadout asks for one.
    /// Reading every class and discipline took 1.8 s of the launch, and a
    /// player only ever has one bar.
    pub player: std::sync::Arc<std::sync::Mutex<PlayerKits>>,
    pub foes: std::collections::HashMap<String, (swtor_combat_data::arsenal::NpcFight, i32)>,
    pub practice: std::sync::Arc<swtor_combat_data::arsenal::Practice>,
    /// What an enemy placed later needs for its kit and clips.
    pub tables: std::sync::Arc<swtor_combat_data::combat::Tables>,
    pub keys: std::sync::Arc<swtor_combat_data::combat::Keys>,
    pub actions: Option<std::sync::Arc<fmt_swtor::aam::ActionTable>>,
    /// The catalog with the ability names indexed, which the generic NPC
    /// attacks are looked up by.
    pub catalog: std::sync::Arc<swtor_world::catalog::PrototypeCatalog>,
    /// Authoritative NPC faction attitude table from `chrFactionPackagesPrototype`.
    pub factions: fmt_swtor::gom::known::FactionTable,
    /// Cached combat specs for live area enemies, keyed by
    /// [`area_enemy_cache_key`]. `None` means the record could not be read.
    pub area_enemies: std::sync::Mutex<
        std::collections::HashMap<EnemyKey, Option<std::sync::Arc<AreaEnemySpec>>>,
    >,
    /// Cached encounter facts, keyed by `enc.*` FQN.
    pub encounter_delays: std::sync::Mutex<std::collections::HashMap<String, EncounterFacts>>,
    /// Cached encounter music cues (`spnEncounterMusicCombat*`), keyed by `enc.*` FQN.
    pub encounter_music:
        std::sync::Mutex<std::collections::HashMap<String, swtor_world::music::EncounterMusicSpec>>,
    /// Cached attitude of an NPC record to the player's side, keyed like
    /// `area_enemies`: (hostile, aggressive).
    pub attitudes: std::sync::Mutex<std::collections::HashMap<(String, bool), (bool, bool)>>,
    /// The levels characters fight at in each area visited, by its id.
    fight_levels: std::sync::Mutex<std::collections::HashMap<String, FightLevels>>,
    /// The area the player's kit is read for. Some abilities do more in a
    /// flashpoint or an operation. `None` is the practice arena.
    area: std::sync::Mutex<Option<u64>>,
}

/// Whether the player is on the Empire's side: their origin story's
/// (`OPENHERO_CLASS`, the character played), not their combat style's, so a
/// Jedi Knight fighting in a Sith style is still a Republic character the
/// Jedi do not attack. With no character, the class loadout decides.
pub(crate) fn empire_player(loadout: &str) -> bool {
    let origin = viewer::run_env::var("OPENHERO_CLASS").ok();
    let side = origin.as_deref().and_then(|class| match class {
        "jedi_consular" => Some("republic"),
        "sith_inquisitor" | "agent" | "imperial_agent" => Some("empire"),
        other => fmt_swtor::cnv::class_faction(other),
    });
    match side {
        Some(side) => side == "empire",
        None => swtor_combat_data::arsenal::class_kit(loadout).is_empire(),
    }
}

/// What an `enc.*` record says about its members.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct EncounterFacts {
    pub pull_delay_ms: Option<u64>,
    /// A standing world encounter, whose units come back.
    pub world_mob: bool,
    /// How many may be alive at once.
    pub max_alive: Option<i64>,
    /// How long until the next member takes a free place, when that is known.
    pub refill_ms: Option<u64>,
}

/// Cached combat specification for one live area enemy `npc.*` record.
pub struct AreaEnemySpec {
    pub fight: swtor_combat_data::arsenal::NpcFight,
    pub aggro_cm: i32,
    pub friend_aggro_cm: i32,
    pub reach_cm: i32,
    pub dual_wielding: bool,
    /// The melee weapon the enemy carries, for how it avoids attacks.
    pub blade: sim::Blade,
    /// How far its body reaches from its centre, in cm.
    pub body_radius: i32,
    /// What its record says beside its fight.
    pub extra: std::sync::Arc<FoeExtra>,
    /// The ability it uses when its fight ends in peace.
    pub combat_end: Option<AbilityId>,
}

/// The melee weapon a set of weapon meshes holds, for how its holder
/// avoids attacks. A melee item with a blade colour, or whose model is a
/// lightsaber, counts as a lightsaber.
pub fn blade_of_meshes(weapons: &swtor_world::appearance::WeaponMeshes) -> sim::Blade {
    match &weapons.melee {
        Some(path) if weapons.blade.is_some() || path.to_ascii_lowercase().contains("saber") => {
            sim::Blade::Lightsaber
        }
        Some(_) => sim::Blade::Melee,
        None => sim::Blade::None,
    }
}

/// The melee weapon a class's weapon setup holds.
pub fn blade_of_class(weapon: swtor_combat_data::arsenal::Weapon) -> sim::Blade {
    use swtor_combat_data::arsenal::Weapon as W;
    match weapon {
        W::Lightsaber | W::DualLightsabers | W::DoubleBladedLightsaber => sim::Blade::Lightsaber,
        _ => sim::Blade::None,
    }
}

pub use openhero_state::{Marks, ParsedAreaCache, PendingAreaEnemies};

impl Armory {
    /// The player's kit for a class and discipline, read the first time one is
    /// asked for: its abilities, the string table's names for them, and the
    /// clips their own effect scripts name. `None` when it was built before.
    /// `level` is the character's own and `combat_level` the one they fight
    /// at, which level sync can hold lower and a flashpoint can raise.
    pub fn player_kit(
        &self,
        install: &tor_vfs::Install,
        class: swtor_combat_data::arsenal::ClassKit,
        discipline: &str,
        level: u8,
        combat_level: u8,
        utilities: Option<[u8; 8]>,
    ) -> Option<std::sync::Arc<swtor_combat_data::arsenal::Kit>> {
        self.kit_reader()
            .player_kit(install, class, discipline, level, combat_level, utilities)
    }

    /// The levels characters fight at in the area `area_id`, read from the
    /// install the first time; no limits without an area.
    fn fight_levels(&self, install: &tor_vfs::Install, area_id: Option<&str>) -> FightLevels {
        let Some(id) = area_id else {
            return FightLevels::default();
        };
        let known = self.fight_levels.lock().ok();
        if let Some(levels) = known.and_then(|known| known.get(id).copied()) {
            return levels;
        }
        let source = swtor_world::catalog::InstallSource {
            catalog: &self.catalog,
            install,
        };
        let levels = FightLevels::of(&source, &self.tables.areas, id);
        if let Ok(mut known) = self.fight_levels.lock() {
            known.insert(id.to_string(), levels);
        }
        levels
    }

    /// What reads the player's kits, for a thread of its own.
    pub fn kit_reader(&self) -> KitReader {
        KitReader {
            player: self.player.clone(),
            tables: self.tables.clone(),
            keys: self.keys.clone(),
            actions: self.actions.clone(),
            catalog: self.catalog.clone(),
            area: self.area.lock().ok().and_then(|area| *area),
        }
    }
}

/// The part of the [`Armory`] that reads the player's kits. A kit read by a
/// clone of it is there for the armory too.
#[derive(Clone)]
pub struct KitReader {
    player: std::sync::Arc<std::sync::Mutex<PlayerKits>>,
    tables: std::sync::Arc<swtor_combat_data::combat::Tables>,
    keys: std::sync::Arc<swtor_combat_data::combat::Keys>,
    actions: Option<std::sync::Arc<fmt_swtor::aam::ActionTable>>,
    catalog: std::sync::Arc<swtor_world::catalog::PrototypeCatalog>,
    area: Option<u64>,
}

impl KitReader {
    /// Whether the kit was read already, so that asking for it is free.
    pub fn has(&self, key: &KitKey) -> bool {
        self.player.lock().is_ok_and(|kits| kits.contains_key(key))
    }

    pub fn player_kit(
        &self,
        install: &tor_vfs::Install,
        class: swtor_combat_data::arsenal::ClassKit,
        discipline: &str,
        level: u8,
        combat_level: u8,
        utilities: Option<[u8; 8]>,
    ) -> Option<std::sync::Arc<swtor_combat_data::arsenal::Kit>> {
        let key = kit_key(class, discipline, level, combat_level, utilities, self.area);
        let equipped_mainhand = key.4.clone();
        if let Ok(kits) = self.player.lock()
            && let Some(kit) = kits.get(&key)
        {
            return Some(kit.clone());
        }
        let source = swtor_world::catalog::InstallSource {
            catalog: &self.catalog,
            install,
        };
        let shift = GearShift::of(&self.tables, level, combat_level);
        let mainhand_weapon = equipped_mainhand
            .as_deref()
            .and_then(|r| GearShift::weapon_damage(shift, &source, &self.tables, r));
        let by_level = key.6;
        let kit = std::sync::Arc::new(swtor_combat_data::arsenal::player_kit_learned(
            &source,
            &self.tables,
            &self.keys,
            class,
            Some(discipline),
            level,
            combat_level,
            utilities.as_ref(),
            mainhand_weapon,
            self.area,
            by_level.then_some(level),
        ));
        register_aura_texts(install, &kit.aura_texts);
        let refs: Vec<_> = kit.name_refs.to_vec();
        let lang = active_lang();
        // Read before the locks are taken: this can run on a background
        // thread while the HUD looks names up.
        let names = swtor_combat_data::abilities::localized_names(install, &lang, &refs);
        let descs = swtor_combat_data::abilities::localized_descriptions(install, &lang, &refs);
        if let Ok(mut known) = GAME_NAMES.lock() {
            known.get_or_insert_with(Default::default).extend(names);
        }
        if let Ok(mut known) = GAME_DESCRIPTIONS.lock() {
            known.get_or_insert_with(Default::default).extend(descs);
        }
        ABILITY_META_EPOCH.fetch_add(1, std::sync::atomic::Ordering::Release);
        if let Some(table) = &self.actions {
            register_kit_clips(
                install,
                &self.catalog,
                &source,
                table,
                script_names(&kit),
                weapon_of(class),
                KitOwner::Player,
            );
        }
        if let Ok(mut kits) = self.player.lock() {
            kits.insert(key, kit.clone());
        }
        Some(kit)
    }
}

/// The kind of place a kit is read for. The abilities ask whether the player
/// is in a flashpoint or an operation, and never which planet they are on, so
/// all open planets share one kit.
fn place_key(area: Option<u64>) -> u8 {
    use swtor_combat_data::conditions::Place;
    match area {
        None => 0,
        Some(id) => Place::of(id).map_or(1, |place| 2 + place as u8),
    }
}

/// The key of the kit a character would fight with now.
fn kit_key(
    class: swtor_combat_data::arsenal::ClassKit,
    discipline: &str,
    level: u8,
    combat_level: u8,
    utilities: Option<[u8; 8]>,
    area: Option<u64>,
) -> KitKey {
    let mainhand = EQUIPPED_MAINHAND_RECORD
        .lock()
        .ok()
        .and_then(|rec| rec.clone());
    (
        class.advanced,
        discipline.to_string(),
        (level, combat_level),
        // `255` in every tier marks the callers that keep every utility, so
        // they share one cache entry rather than colliding with a picked set.
        utilities.unwrap_or([255; 8]),
        mainhand,
        place_key(area),
        ABILITIES_BY_LEVEL.load(std::sync::atomic::Ordering::Relaxed),
    )
}

/// The action table's weapon value for a class's kit (`Saber`, `DualSaber`,
/// `Polearm`, `Rifle`, `BFG`, `Pistol`, `DualPistol`).
pub fn weapon_of(class: swtor_combat_data::arsenal::ClassKit) -> &'static str {
    use swtor_combat_data::arsenal::Weapon;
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

/// The action table's weapon value for what an NPC carries. A melee weapon
/// counts as a lightsaber, and so does an NPC without a weapon. A gun's kind
/// comes from its model, as the kind that the body holds does.
pub fn script_weapon(weapons: &swtor_world::appearance::WeaponMeshes) -> &'static str {
    use swtor_world::clipset::Weapon;
    let (None, Some(gun)) = (&weapons.melee, &weapons.ranged) else {
        return Weapon::Saber.table_value();
    };
    match viewer_bodies::driven::weapon_from_model(gun, "ranged") {
        Weapon::Pistol if weapons.ranged_offhand.is_some() => Weapon::DualPistol,
        kind if viewer_bodies::driven::shoots(kind) => kind,
        _ => Weapon::Pistol,
    }
    .table_value()
}

/// Whose abilities are given to the effect runner. The runner keeps one set
/// of scripts for an ability, with the clips and the weapon of the unit that
/// it was read for. An ability that the player shares with an enemy or a
/// companion keeps the player's.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KitOwner {
    Player,
    Other,
}

/// The abilities whose scripts were read for the player.
static PLAYER_SCRIPTS: std::sync::Mutex<Option<std::collections::HashSet<AbilityId>>> =
    std::sync::Mutex::new(None);

/// Each ability of a kit and its record's name, for [`register_kit_clips`].
fn script_names(kit: &swtor_combat_data::arsenal::Kit) -> impl Iterator<Item = (AbilityId, &str)> {
    kit.abilities
        .iter()
        .map(|(def, name)| (def.id, name.as_str()))
}

/// Gives the effect runner each of a kit's abilities' scripts, with the
/// clips their caster animations can play, and gives the body driver the
/// ability's stun and knockdown animations. Answers how many abilities have
/// a caster clip. Behind a loading screen, every core takes a part of the
/// abilities.
pub fn register_kit_clips<'a>(
    install: &tor_vfs::Install,
    catalog: &swtor_world::catalog::PrototypeCatalog,
    source: &swtor_world::catalog::InstallSource,
    table: &fmt_swtor::aam::ActionTable,
    abilities: impl IntoIterator<Item = (AbilityId, &'a str)>,
    weapon: &str,
    owner: KitOwner,
) -> usize {
    let register = |(id, name): (AbilityId, &str)| {
        // Extract `PlayStunAnim` and knockdown actions from the ability's `epp`
        // scripts so stuns and knockdowns play their authored SWTOR animations.
        if let Ok(rec_fields) = catalog.fields_by_name(install, name) {
            let ability = swtor_combat_data::abilities::Ability::from_record(name, &rec_fields)
                .with_effects(source);
            let scripts: Vec<String> =
                ability_script_selection(&rec_fields.fields, &ability, source)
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
                        viewer_bodies::driven::set_ability_knockdown(id);
                    }
                    if let Some(kind) =
                        swtor_world::clipset::IncapKind::from_action_name(&act.action)
                    {
                        viewer_bodies::driven::set_ability_stun(id, kind);
                        break 'script_scan;
                    }
                }
            }
        }
        register_script_plans(
            install,
            catalog,
            source,
            Some(table),
            id,
            name,
            weapon,
            owner,
        )
    };
    let abilities = abilities.into_iter();
    let with_clip: Vec<bool> = if tor_vfs::priority::playing() {
        abilities.map(register).collect()
    } else {
        each_on_a_core(abilities.collect(), register)
    };
    with_clip.into_iter().filter(|has_one| *has_one).count()
}

/// A file from `data/combat`, found in the working folder or beside the
/// program.
pub fn combat_setting(name: &str) -> Option<String> {
    let path = swtor_world::preset::beside_program(std::path::PathBuf::from(format!(
        "data/combat/{name}"
    )));
    std::fs::read_to_string(path).ok()
}

/// Logs how long each step of an area's start-up took (marks 0..5 between
/// `load_animations`, `load_area_play` + `arm`, `prepare_missions`, `setup`
/// and `show_model`).
pub fn perf_mark<const N: usize>(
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

pub use openhero_state::{CatalogBuild, build_or_shared_catalog, start_catalog_build};

pub type ClipsTask =
    bevy::tasks::Task<Option<(Result<viewer_bodies::PreparedClips, String>, Vec<String>)>>;

/// The run's clips being read on a worker (`viewer_bodies::prepare_clips`).
#[derive(Resource)]
pub struct ClipsBuild(pub ClipsTask);

/// Hands the clips to `load_animations` once their worker is done.
pub fn finish_clips_build(mut commands: Commands, build: Option<ResMut<ClipsBuild>>) {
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
pub struct SoundsRead {
    pub banks: std::sync::Arc<swtor_world::sfx::SoundBanks>,
    pub item_sound_types: swtor_world::sfx::ItemSoundTypes,
    pub soundset_packages: swtor_world::sfx::SoundsetPackages,
    pub events: Vec<(String, Vec<swtor_world::sfx::EventLayer>)>,
    pub combat_events: Vec<(String, Vec<swtor_world::sfx::SoundRef>)>,
    pub files: Vec<(swtor_world::sfx::SoundRef, Option<Vec<u8>>)>,
    pub started: std::time::Instant,
}

#[derive(Resource)]
pub struct SoundsBuild(pub bevy::tasks::Task<Result<SoundsRead, String>>);

/// The abilities whose sounds are read once the area is up.
#[derive(Resource)]
pub struct PendingSounds {
    pub install: std::sync::Arc<tor_vfs::Install>,
    pub catalog: std::sync::Arc<swtor_world::catalog::PrototypeCatalog>,
    pub wanted: Vec<(play::AbilityId, String)>,
}

/// Starts the sound worker when no area is loading.
pub fn start_pending_sounds(
    mut commands: Commands,
    pending: Option<Res<PendingSounds>>,
    ui_banks: (
        Option<Res<openhero_state::UiBanksLoad>>,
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

pub fn start_sounds_build(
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
        let read = |s| banks.ogg(&install, s).ok().map(with_tables_read);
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
                            files.push((*s, read(*s)));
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
        for &ev_name in swtor_combat_data::combat_audio::ALL_COMBAT_EVENTS {
            let mut refs = Vec::new();
            for s in banks.event(ev_name).into_iter().flatten().take(16) {
                if !refs.contains(&s) {
                    refs.push(s);
                }
                if seen_file.insert(s) {
                    files.push((s, read(s)));
                }
            }
            if !refs.is_empty() {
                combat_events.push((ev_name.to_ascii_lowercase(), refs));
            }
        }
        for (layer, refs) in swtor_combat_data::combat_audio::cut_sounds(&banks) {
            for &s in &refs {
                if seen_file.insert(s) {
                    files.push((s, read(s)));
                }
            }
            combat_events.push((layer.to_string(), refs));
        }
        let item_sound_types = swtor_world::sfx::ItemSoundTypes::load(&install, &catalog);
        let soundset_packages = swtor_world::sfx::SoundsetPackages::load(&install, &catalog);
        Ok(SoundsRead {
            banks,
            item_sound_types,
            soundset_packages,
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
pub fn finish_sounds_build(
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
    sounds.clear_non_core();
    for (s, ogg) in read.files {
        if sounds.files.contains_key(&s) {
            sounds.touch_file(&s);
            continue;
        }
        let handle = match ogg {
            Some(ogg) => Some(audio.add(AudioSource { bytes: ogg.into() })),
            None => {
                sounds.failed += 1;
                None
            }
        };
        sounds.insert_file(s, handle);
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
    sounds.item_sound_types = read.item_sound_types;
    sounds.soundset_packages = read.soundset_packages;
    for (ev_key, refs) in read.combat_events {
        let mut handles = Vec::new();
        for s in refs {
            sounds.mark_core_file(s);
            if let Some(h) = sounds.files.get(&s).cloned().flatten() {
                handles.push(h);
            }
        }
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

pub use viewer_area::area_prefetch::*;

/// Hands the catalog to the run once its worker is done.
pub fn finish_catalog_build(mut commands: Commands, build: Option<ResMut<CatalogBuild>>) {
    let Some(mut build) = build else { return };
    if let Some(catalog) = bevy::tasks::block_on(bevy::tasks::poll_once(&mut build.0)) {
        commands.insert_resource(viewer::SharedCatalog(catalog));
        commands.remove_resource::<CatalogBuild>();
    }
}

/// Reads the fight's abilities from the install (on a worker, see
/// [`ArmBuild`]): both player class kits and
/// the practice foes' records, then arms the player with the chosen loadout
/// and each practice foe with its record's own abilities and health. With
/// no install, the stand-in abilities stay. The practice foes are left out
/// where none of them stands.
pub fn prepare_arm(
    install: std::sync::Arc<tor_vfs::Install>,
    catalog: std::sync::Arc<swtor_world::catalog::PrototypeCatalog>,
    loadout: usize,
    discipline: String,
    player_level: Option<u8>,
    area: Option<&str>,
    utilities: [u8; 8],
) -> ArmPrep {
    let started = std::time::Instant::now();
    let mut marks = Marks::new();
    let mut log: Vec<String> = Vec::new();
    let source = swtor_world::catalog::InstallSource {
        catalog: &catalog,
        install: &install,
    };
    let (tables, problems) = swtor_combat_data::combat::Tables::read(&source);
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
        .and_then(|text| swtor_combat_data::combat::Keys::parse(&text).ok())
        .unwrap_or_default();
    let practice = match combat_setting("practice.txt")
        .map(|t| swtor_combat_data::arsenal::Practice::parse(&t))
    {
        Some(Ok(practice)) => practice,
        Some(Err(error)) => {
            log.push(format!("data/combat/practice.txt: {error}"));
            swtor_combat_data::arsenal::Practice::default()
        }
        None => swtor_combat_data::arsenal::Practice::default(),
    };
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
    // No practice foe stands in an area unless a setting asks for them. Reading
    // the three records and their abilities took 0.35 to 0.9 seconds of a
    // loading on a Steam Deck.
    let practice_foes = area.is_none() || openhero_state::practice_foes_in_areas();
    let records = FOE_LOOKS_MELEE.iter().chain(FOE_LOOKS_RANGED.iter());
    for record in records.filter(|_| practice_foes) {
        match catalog.fields_by_name(&install, record) {
            Ok(fields) => {
                let fight = swtor_combat_data::arsenal::npc_fight(
                    &source, &tables, &keys, &fields, &practice,
                );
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
    let named = swtor_combat_data::abilities::localized_names(&install, &lang, &refs);
    if let Ok(mut names) = GAME_NAMES.lock() {
        names.get_or_insert_with(Default::default).extend(named);
    }
    let described = swtor_combat_data::abilities::localized_descriptions(&install, &lang, &refs);
    if let Ok(mut descs) = GAME_DESCRIPTIONS.lock() {
        descs.get_or_insert_with(Default::default).extend(described);
    }
    ABILITY_META_EPOCH.fetch_add(1, std::sync::atomic::Ordering::Release);
    marks.mark("names");
    // Each of the foes' abilities' own clips, from its effect scripts. The
    // player's kit registers its own when it is built.
    let mut action_table = None;
    match swtor_combat_data::actions::table(&install, swtor_combat_data::actions::HUMANOID_ACTIONS)
    {
        Ok(table) => {
            for (record, (fight, _)) in &foes {
                let weapon = if FOE_LOOKS_RANGED.contains(&record.as_str()) {
                    "Rifle"
                } else {
                    "Saber"
                };
                register_kit_clips(
                    &install,
                    &catalog,
                    &source,
                    &table,
                    script_names(&fight.kit),
                    weapon,
                    KitOwner::Other,
                );
            }
            action_table = Some(table);
        }
        Err(error) => log.push(format!("abilities: no action table: {error}")),
    }
    marks.mark("clips");
    // Every enemy record, for the spawner's list.
    let enemies = openhero_state::EnemyList {
        records: openhero_state::enemy_records(&catalog),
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
        player: Default::default(),
        foes,
        practice: std::sync::Arc::new(practice),
        tables: std::sync::Arc::new(tables),
        keys: std::sync::Arc::new(keys),
        actions: action_table.map(std::sync::Arc::new),
        catalog,
        factions,
        area_enemies: std::sync::Mutex::new(std::collections::HashMap::new()),
        encounter_delays: std::sync::Mutex::new(std::collections::HashMap::new()),
        encounter_music: std::sync::Mutex::new(std::collections::HashMap::new()),
        attitudes: std::sync::Mutex::new(std::collections::HashMap::new()),
        fight_levels: Default::default(),
        area: std::sync::Mutex::new(area.and_then(|id| id.trim().parse().ok())),
    };
    // The player's own kit, read now: the fight it is armed for starts before
    // any options screen is opened. An area arms the player at the
    // character's own level (`arm`), so that kit is the one read when the
    // loading screen says the level: read there, it was 0.7-1 s of the
    // loading screen's frame.
    let level = player_level.unwrap_or(armory.practice.level);
    let combat_level = armory.fight_levels(&install, area).at(level);
    let armed = armory.player_kit(
        &install,
        class,
        &discipline,
        level,
        combat_level,
        Some(utilities),
    );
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
pub struct ArmPrep {
    pub armory: Armory,
    pub armed_count: usize,
    pub enemies: openhero_state::EnemyList,
    pub sounds: PendingSounds,
    pub log: Vec<String>,
    pub marks: String,
    pub started: std::time::Instant,
    pub install: std::sync::Arc<tor_vfs::Install>,
    pub loadout: usize,
    pub discipline: String,
}

/// The fight's abilities being read on a worker while the loading screen is
/// up: done in [`arm`]'s frame, the reading froze the loading screen for
/// about a second (Korriban: 1.0 s, of it 0.6 s the player's kit).
#[derive(Resource)]
pub struct ArmBuild(pub bevy::tasks::Task<ArmPrep>);

/// [`ArmBuild`]'s answer, waiting for [`arm`].
#[derive(Resource)]
pub struct ArmReady(pub std::sync::Mutex<Option<ArmPrep>>);

/// Whether [`start_arm_build`] starts a worker in this frame: an area is
/// loading, its abilities are not being read yet, and the install and the
/// catalog are there to read them from.
pub fn arm_build_is_due(
    load: Option<Res<AreaLoad>>,
    build: Option<Res<ArmBuild>>,
    ready: Option<Res<ArmReady>>,
    shared_install: Option<Res<viewer::SharedInstall>>,
    shared_catalog: Option<Res<viewer::SharedCatalog>>,
) -> bool {
    load.is_some()
        && build.is_none()
        && ready.is_none()
        && shared_install.is_some()
        && shared_catalog.is_some()
}

/// Starts [`ArmBuild`]. It runs when [`arm_build_is_due`].
pub fn start_arm_build(
    mut commands: Commands,
    shared_install: Option<Res<viewer::SharedInstall>>,
    shared_catalog: Option<Res<viewer::SharedCatalog>>,
    choice: Option<Res<openhero_state::AreaChoice>>,
    game: Res<Game>,
) {
    let (Some(install), Some(catalog)) = (shared_install, shared_catalog) else {
        return;
    };
    let (install, catalog) = (install.0.clone(), catalog.0.clone());
    let loadout = game.menu.gameplay.loadout;
    let discipline = game.menu.gameplay.discipline_key().to_string();
    let utilities = game.menu.gameplay.utilities;
    let level = game.player_level;
    let area = choice.map(|choice| choice.id.clone());
    follow_ability_setting(&game);
    info!("perf: ArmBuild started (loadout={loadout}, discipline={discipline}, level={level})");
    commands.insert_resource(ArmBuild(viewer::loaders::pool().spawn(async move {
        prepare_arm(
            install,
            catalog,
            loadout,
            discipline,
            Some(level),
            area.as_deref(),
            utilities,
        )
    })));
}

/// Hands [`ArmBuild`]'s answer to [`arm`].
pub fn finish_arm_build(mut commands: Commands, build: Option<ResMut<ArmBuild>>) {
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
pub fn arm(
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
        set_area_levels(&mut game, armory, &install.0, area.as_deref());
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
            follow_ability_setting(&game);
            prepare_arm(install, catalog, loadout, discipline, None, None, utilities)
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
    set_area_levels(&mut game, &armory, &install, area.as_deref());
    arm_player(&mut game, &armory, &install, loadout, &discipline, level);
    arm_foes(&mut game, &armory, &install);
    // That was the loadout change that waited for this area
    // ([`loadout_can_change`]). One to another loadout is still to be made.
    let gameplay = &game.menu.gameplay;
    if (loadout, discipline.as_str()) == (gameplay.loadout, gameplay.discipline_key()) {
        commands.remove_resource::<LoadoutRequest>();
    }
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

/// Sets the levels characters fight at in the area in play: its limit, and
/// the level a flashpoint raises them to. The practice arena has neither. The
/// character's own level is not touched, so the next area gives it back. The
/// player's kit is read for the same area from then on.
fn set_area_levels(
    game: &mut Game,
    armory: &Armory,
    install: &tor_vfs::Install,
    area: Option<&viewer::AreaPlay>,
) {
    let levels = armory.fight_levels(install, area.map(|area| area.id.as_str()));
    game.area_level_floor = levels.floor;
    game.area_level_cap = levels.cap;
    if let Ok(mut place) = armory.area.lock() {
        *place = area.and_then(|area| area.id.trim().parse().ok());
    }
}

/// Finds the seconds into a caster animation clip when `trigger_id` fires,
/// using the humanoid `anim_library.mph` event track and `.jba` clip length.
/// Finds the seconds into a caster animation clip when `trigger_id` fires for
/// a specific actor body type (e.g. `"bmn"`, `"bfn"`, `"bma"`), synthesizing
/// built-in `*BEGIN` (`0`), `*END` (`1`), and `blendout` (`2`) notes when absent
/// from `anim_library.mph`.
pub fn clip_trigger_times_for_body(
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

pub fn clip_trigger_times(
    install: &tor_vfs::Install,
    clip_candidates: &[String],
    trigger_id: u32,
) -> Vec<f32> {
    clip_trigger_times_for_body(install, "bmn", clip_candidates, trigger_id)
}

/// Gives the effect runner an ability's scripts. Answers whether any of
/// them plays a caster clip. The scripts that the player already has for the
/// ability stay when `owner` is anyone else.
#[allow(clippy::too_many_arguments)]
pub fn register_script_plans(
    install: &tor_vfs::Install,
    catalog: &swtor_world::catalog::PrototypeCatalog,
    source: &swtor_world::catalog::InstallSource,
    table: Option<&fmt_swtor::aam::ActionTable>,
    id: AbilityId,
    name: &str,
    weapon: &str,
    owner: KitOwner,
) -> bool {
    let plans = ability_script_plans(install, catalog, source, table, name, weapon);
    let clips = plans
        .iter()
        .any(|p| p.action_clips.iter().any(|c| !c.is_empty()));
    if std::env::var("OPENHERO_FX_LOG").is_ok() {
        let names: Vec<String> = plans
            .iter()
            .map(|p| format!("{} ({:?})", p.name, p.start))
            .collect();
        println!("ability scripts {name}: {}", names.join(", "));
    }
    // Kits are read on several threads, so the lock is held until the scripts
    // are in.
    let mut players = PLAYER_SCRIPTS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let players = players.get_or_insert_default();
    match owner {
        KitOwner::Player => {
            players.insert(id);
        }
        KitOwner::Other if players.contains(&id) => return clips,
        KitOwner::Other => {}
    }
    viewer_bodies::fx::set_ability_scripts(id, plans);
    clips
}

/// The weapon in each weapon slot of the action table's weapon value
/// `weapon`, for the scripts' weapon checks.
fn script_weapon_slots(weapon: &str) -> Vec<(i64, i64)> {
    swtor_world::clipset::Weapon::ALL
        .into_iter()
        .find(|w| w.table_value() == weapon)
        .map(viewer_bodies::driven::weapon_slots)
        .unwrap_or_default()
}

/// The scripts an ability can play, with when each starts. The scripts the
/// ability plays itself start on its use and always play. The scripts its
/// effects play start on the hit or when their effect is removed, and the
/// effects' conditions decide at play time whether they play (see
/// `swtor_combat_data::effect_program`).
pub fn ability_script_selection(
    record: &[fmt_swtor::gom::fields::Field],
    ability: &swtor_combat_data::abilities::Ability,
    source: &swtor_world::catalog::InstallSource,
) -> Vec<(
    String,
    swtor_combat_data::appearance_script::Start,
    Option<swtor_combat_data::appearance_script::Gate>,
)> {
    use swtor_combat_data::appearance_script::{Gate, Start};
    use swtor_combat_data::effect_program::{EffectProgram, Phase};
    let program = std::sync::Arc::new(EffectProgram::from_ids(&ability.numbers.effect_ids, source));
    let mut activation: Vec<String> = fmt_swtor::gom::epp::ability_scripts(record);
    for a in &ability.appearances {
        if a.origin == swtor_combat_data::abilities::AppearanceOrigin::Activation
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
pub fn ability_script_plans(
    install: &tor_vfs::Install,
    catalog: &swtor_world::catalog::PrototypeCatalog,
    source: &swtor_world::catalog::InstallSource,
    table: Option<&fmt_swtor::aam::ActionTable>,
    name: &str,
    weapon: &str,
) -> Vec<swtor_combat_data::appearance_script::ScriptPlan> {
    let Ok(fields) = catalog.fields_by_name(install, name) else {
        return Vec::new();
    };
    let ability =
        swtor_combat_data::abilities::Ability::from_record(name, &fields).with_effects(source);
    ability_script_selection(&fields.fields, &ability, source)
        .into_iter()
        .filter_map(|(script_name, start, gate)| {
            let buff = ability.appearances.iter().any(|a| {
                a.script.eq_ignore_ascii_case(&script_name)
                    && matches!(
                        a.origin,
                        swtor_combat_data::abilities::AppearanceOrigin::AppearanceList {
                            on_apply: true,
                            ..
                        }
                    )
            });
            let role = (start, gate, buff);
            appearance_script_plan(install, catalog, table, &script_name, role, weapon)
        })
        .collect()
}

/// One appearance script with every effect it can start resolved. `start` and
/// `gate` say when an ability plays it, and `buff` that it shows an effect the
/// ability applied. `weapon` is the action table's weapon value of whoever
/// plays it. `None` when the install has no such script.
pub fn appearance_script_plan(
    install: &tor_vfs::Install,
    catalog: &swtor_world::catalog::PrototypeCatalog,
    table: Option<&fmt_swtor::aam::ActionTable>,
    script_name: &str,
    (start, gate, buff): (
        swtor_combat_data::appearance_script::Start,
        Option<swtor_combat_data::appearance_script::Gate>,
        bool,
    ),
    weapon: &str,
) -> Option<swtor_combat_data::appearance_script::ScriptPlan> {
    use fmt_swtor::gom::epp::{ActorRole, ProjectileTrajectory, Who};
    use swtor_combat_data::appearance_script::{ScriptPlan, Start};
    use swtor_combat_data::fx::{AppearanceHold, AttachTarget, ResolvedFx};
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
    let sf = catalog.fields_by_name(install, script_name).ok()?;
    let script = fmt_swtor::gom::epp::read(&sf.fields);
    let hold = AppearanceHold {
        known: true,
        animation: script
            .actions
            .iter()
            .any(|p| p.who == Who::Caster && !p.overlay),
        projectile: script.effects.iter().any(|o| {
            o.projectile_speed.is_some_and(|s| s > 0.01)
                || o.projectile_constant_time.is_some_and(|t| t > 0.0)
        }),
        buff,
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
            swtor_combat_data::fx::resolve_sound_dummy(
                install,
                &fx.fx,
                default_on_target,
                &fx.params,
            )
        } else {
            swtor_combat_data::fx::resolve_with_params(
                install,
                &fx.fx,
                default_on_target,
                &fx.params,
            )
        }
        .or_else(|| {
            fx.projectile_speed.map(|spd| {
                swtor_combat_data::fx::resolve_projectile_fallback(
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
        resolved.appearance_script = script_name.to_string();
        resolved.appearance_hold = hold;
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
        resolved.on_world = fx.fx_target_role == Some(ActorRole::World);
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
        appearance_script: script_name.to_string(),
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
                viewer_talk::background::bark_event(cnv, line)
            };
            let always_play = vc.always_play_sound || vc.bark_broadcast_filter == Some(1);
            let mut f = carrier("voice");
            f.voice_cues
                .push((evt, 0.0, actor_role_u8(vc.actor), always_play));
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
    Some(ScriptPlan {
        name: script_name.to_string(),
        start,
        script,
        effects,
        voices,
        weapons,
        caster_weapons: script_weapon_slots(weapon),
        gate,
        action_clips,
    })
}

/// The clips a caster action can play, in order of preference: the clip the
/// action table gives it, then the action's own name (often a clip's name
/// too). Each carries the table's flags for the action. `weapon` is the
/// action table's weapon value (`Saber`, `Rifle`). An action that names a
/// network state instead of a clip is resolved by the body through its own
/// networks when it plays.
pub fn action_choices(
    table: &fmt_swtor::aam::ActionTable,
    action: &str,
    weapon: &str,
) -> Vec<swtor_combat_data::appearance_script::ClipChoice> {
    let entry = table.find(action, Some(weapon));
    let full = entry.is_some_and(|e| e.full_body || e.locked);
    let mut names: Vec<String> = Vec::new();
    names.extend(entry.and_then(|e| e.clip.clone()));
    names.push(action.to_string());
    let mut out: Vec<swtor_combat_data::appearance_script::ClipChoice> = Vec::new();
    for clip in names {
        if out.iter().any(|c| c.clip == clip) {
            continue;
        }
        out.push(swtor_combat_data::appearance_script::ClipChoice {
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

pub fn fx_3d_attenuation_at(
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
    let occ = swtor_combat_data::combat_audio::compute_audio_occlusion(blocked, dist, cut);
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

struct PendingBarkPlay {
    bark_kind: fmt_swtor::acb::CombatBarkKind,
    ev: viewer_bodies::fx::AttenuatedSoundEvent,
    is_player: bool,
    incoming_gain: f32,
}

type AcbBarkDecodeResult = Option<Vec<(fmt_swtor::acb::CombatBarkKind, Vec<Vec<u8>>)>>;

enum BarkResolve {
    Ready(Handle<AudioSource>),
    Pending,
    Missing,
}

fn decode_acb_barks(install: &tor_vfs::Install, lang: &str, key: &str) -> AcbBarkDecodeResult {
    const ALL_KINDS: [fmt_swtor::acb::CombatBarkKind; 8] = [
        fmt_swtor::acb::CombatBarkKind::Aggro,
        fmt_swtor::acb::CombatBarkKind::LowHealth,
        fmt_swtor::acb::CombatBarkKind::CriticalHit,
        fmt_swtor::acb::CombatBarkKind::Defeat,
        fmt_swtor::acb::CombatBarkKind::Taunt,
        fmt_swtor::acb::CombatBarkKind::Attack,
        fmt_swtor::acb::CombatBarkKind::Pain,
        fmt_swtor::acb::CombatBarkKind::Victory,
    ];
    for path in swtor_combat_data::combat_audio::acb_paths_for_voice_set(lang, key) {
        if let Some(Ok(bytes)) = install.read(&path)
            && let Ok(table) = fmt_swtor::acb::OwnedAcbBarkTable::from_bytes(&bytes)
            && !table.is_empty()
        {
            let mut decoded = Vec::new();
            for k in ALL_KINDS {
                let oggs: Vec<Vec<u8>> = table
                    .entries_for(k)
                    .iter()
                    .filter_map(|(_, wem)| fmt_swtor::wwise::to_ogg(wem).ok())
                    .map(with_tables_read)
                    .collect();
                if !oggs.is_empty() {
                    decoded.push((k, oggs));
                }
            }
            if !decoded.is_empty() {
                return Some(decoded);
            }
        }
    }
    None
}

/// Maximum number of voice-set `.acb` bark tables kept in [`AcbBarkCache`].
const MAX_ACB_BARK_SETS: usize = 32;

/// Lazily decoded live `.acb` combat bark handles cached per voice-set key.
#[derive(Default)]
pub struct AcbBarkCache {
    /// `voice_set -> Some(kind -> Vec<Handle<AudioSource>>)` or `None` if no
    /// `.acb` exists for that voice set in the install.
    #[allow(clippy::type_complexity)]
    sets: std::collections::HashMap<
        String,
        Option<std::collections::HashMap<fmt_swtor::acb::CombatBarkKind, Vec<Handle<AudioSource>>>>,
    >,
    /// LRU order of cached `voice_set` keys (oldest at front, newest at back).
    lru: std::collections::VecDeque<String>,
    /// In-flight background `.acb` decode tasks keyed by lowercase `voice_set`.
    pending: std::collections::HashMap<
        String,
        (bevy::tasks::Task<AcbBarkDecodeResult>, Vec<PendingBarkPlay>),
    >,
    /// Last bark timestamp per actor to avoid spamming overlapping barks.
    last_bark_at: std::collections::HashMap<EntityId, f64>,
}

impl AcbBarkCache {
    /// Polls any in-flight `.acb` decode tasks, inserts finished `AudioSource`
    /// handles into the cache, and returns ready bark plays to spawn.
    fn poll_pending(
        &mut self,
        audio: &mut Assets<AudioSource>,
        now: f64,
    ) -> Vec<(Handle<AudioSource>, PendingBarkPlay)> {
        let keys: Vec<String> = self.pending.keys().cloned().collect();
        let mut ready = Vec::new();
        for key in keys {
            let Some((task, _)) = self.pending.get_mut(&key) else {
                continue;
            };
            let Some(decoded_opt) =
                bevy::tasks::futures_lite::future::block_on(bevy::tasks::poll_once(task))
            else {
                continue;
            };
            let (_, queued) = self.pending.remove(&key).expect("pending acb bark entry");
            let entry = decoded_opt.map(|categories| {
                let mut map = std::collections::HashMap::with_capacity(categories.len());
                for (kind, oggs) in categories {
                    let handles: Vec<Handle<AudioSource>> = oggs
                        .into_iter()
                        .map(|ogg| audio.add(AudioSource { bytes: ogg.into() }))
                        .collect();
                    if !handles.is_empty() {
                        map.insert(kind, handles);
                    }
                }
                map
            });
            if !self.sets.contains_key(&key) {
                while self.sets.len() >= MAX_ACB_BARK_SETS {
                    if let Some(oldest) = self.lru.pop_front() {
                        self.sets.remove(&oldest);
                    } else {
                        break;
                    }
                }
                self.lru.push_back(key.clone());
            } else {
                if let Some(pos) = self.lru.iter().position(|k| *k == key) {
                    self.lru.remove(pos);
                }
                self.lru.push_back(key.clone());
            }
            self.sets.insert(key.clone(), entry);
            let Some(Some(map)) = self.sets.get(&key) else {
                continue;
            };
            for play in queued {
                if let Some(id) = play.ev.source_entity
                    && play.bark_kind != fmt_swtor::acb::CombatBarkKind::Defeat
                    && let Some(&prev) = self.last_bark_at.get(&id)
                    && now - prev < 2.2
                {
                    continue;
                }
                let Some(list) = map.get(&play.bark_kind).filter(|l| !l.is_empty()) else {
                    continue;
                };
                if let Some(id) = play.ev.source_entity {
                    self.last_bark_at.insert(id, now);
                }
                let pick = viewer_music::sfx::fastrand_index(list.len());
                ready.push((list[pick].clone(), play));
            }
        }
        ready
    }

    /// Resolves a cached `.acb` combat bark `Handle<AudioSource>` for
    /// `voice_set` and `kind`, or queues a background decode on
    /// `AsyncComputeTaskPool` when uncached.
    fn resolve_or_queue(
        &mut self,
        install: &std::sync::Arc<tor_vfs::Install>,
        voice_set: &str,
        kind: fmt_swtor::acb::CombatBarkKind,
        ev: &viewer_bodies::fx::AttenuatedSoundEvent,
        is_player: bool,
        incoming_gain: f32,
        now: f64,
    ) -> BarkResolve {
        if let Some(id) = ev.source_entity
            && kind != fmt_swtor::acb::CombatBarkKind::Defeat
            && let Some(&prev) = self.last_bark_at.get(&id)
            && now - prev < 2.2
        {
            return BarkResolve::Missing;
        }
        let key = voice_set.to_ascii_lowercase();
        if let Some(entry) = self.sets.get(&key) {
            let Some(map) = entry.as_ref() else {
                return BarkResolve::Missing;
            };
            let Some(list) = map.get(&kind).filter(|l| !l.is_empty()) else {
                return BarkResolve::Missing;
            };
            if let Some(id) = ev.source_entity {
                self.last_bark_at.insert(id, now);
            }
            let pick = viewer_music::sfx::fastrand_index(list.len());
            let handle = list[pick].clone();
            if let Some(pos) = self.lru.iter().position(|k| *k == key) {
                self.lru.remove(pos);
            }
            self.lru.push_back(key);
            return BarkResolve::Ready(handle);
        }
        let play = PendingBarkPlay {
            bark_kind: kind,
            ev: ev.clone(),
            is_player,
            incoming_gain,
        };
        if let Some((_, queued)) = self.pending.get_mut(&key) {
            if queued.len() < 8 {
                queued.push(play);
            }
            return BarkResolve::Pending;
        }
        let install_arc = install.clone();
        let lang = active_lang();
        let key_owned = key.clone();
        let task = bevy::tasks::AsyncComputeTaskPool::get()
            .spawn(async move { decode_acb_barks(&install_arc, &lang, &key_owned) });
        self.pending.insert(key, (task, vec![play]));
        BarkResolve::Pending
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
pub struct FxSoundFade {
    pub age: f32,
    pub target_vol: f32,
    pub scaled_initial_vol: f32,
    pub fade_in: f32,
    pub fade_out: f32,
    pub stopping: bool,
    pub stop_age: f32,
}

/// Pre-applied `ScaledAudio` gain and base volume for an FX sound entity so
/// both 2D and 3D sounds divide out their initial `ScaledAudio` scale on fades.
#[derive(Component, Clone, Copy)]
pub struct FxSoundScale {
    pub base_vol: f32,
    pub scaled_initial_vol: f32,
}

/// Live per-frame 3D attenuation state for a playing FX sound.
#[derive(Component)]
pub struct FxSound3d {
    pub base_vol: f32,
    pub scaled_initial_vol: f32,
    pub world_pos: Vec3,
    pub source_entity: Option<EntityId>,
    pub min_distance: f32,
    pub max_distance: f32,
    pub cutoff_distance: f32,
    pub volume_outside_cones: f32,
}

/// Delayed FX sound waiting on `@audiostartdelay` or `_fxStartDelay`.
#[derive(Component)]
pub struct DelayedFxSound {
    pub remaining: f32,
    pub ev: viewer_bodies::fx::AttenuatedSoundEvent,
}

/// Identifies a playing FX sound or layer driver by its Wwise object path,
/// authored `stop_event`, and `source_entity` so stop events only stop matching
/// voices on that entity.
#[derive(Component)]
pub struct FxVoice {
    pub path: Vec<u32>,
    pub stop_event: String,
    pub source_entity: Option<EntityId>,
    /// The effect that started it.
    pub owner: Option<Entity>,
}

/// Drives one repeating or delayed Wwise layer of an FX sound event.
#[derive(Component)]
pub struct FxLayerDriver {
    pub choices: Vec<Handle<AudioSource>>,
    pub remaining: Option<u16>,
    pub gap: swtor_world::sfx::Gap,
    pub next_at: f64,
    pub current: Option<(Entity, bool, f64)>,
    pub ev: viewer_bodies::fx::AttenuatedSoundEvent,
    pub effects_volume: f32,
    pub fade_in: f32,
    pub looping_entity: bool,
    /// When the event itself ends the layer.
    pub end: Option<viewer_music::sfx::LayerEnd>,
}

/// Background WEM→OGG decode tasks for `load_kit_sounds`.
#[derive(Component)]
pub struct PendingKitSound {
    pub tasks: Vec<bevy::tasks::Task<(swtor_world::sfx::SoundRef, Option<Vec<u8>>)>>,
    pub events: Vec<(String, Vec<swtor_world::sfx::EventLayer>)>,
}

/// Background WEM→OGG decode task for a first-time FX sound event.
#[derive(Component)]
pub struct PendingFxSound {
    pub event_key: String,
    pub switches: Vec<(u32, u32)>,
    /// Everyone who asked for it so far, each with what stopped it before it
    /// was ready to play.
    pub asked: Vec<(
        viewer_bodies::fx::AttenuatedSoundEvent,
        Option<StoppedEarly>,
    )>,
    pub plan: Vec<swtor_world::sfx::EventLayer>,
    #[allow(clippy::type_complexity)]
    pub task: bevy::tasks::Task<Vec<Vec<(swtor_world::sfx::SoundRef, Option<Vec<u8>>)>>>,
}

/// The most who wait for one sound while it is decoded.
const MOST_WAITING: usize = 8;

impl PendingFxSound {
    /// Lets `ev` play the sound too once it is decoded. Several hits of the
    /// same kind can land before the first is ready.
    fn also(&mut self, ev: viewer_bodies::fx::AttenuatedSoundEvent) {
        self.asked
            .retain(|(_, stopped)| *stopped != Some(StoppedEarly::All));
        if self.asked.len() < MOST_WAITING {
            self.asked.push((ev, None));
        }
    }
}

/// How much of a sound was stopped while it was still being decoded.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum StoppedEarly {
    /// Its stop event came: none of it plays.
    All,
    /// Its effect ended: the layers that never end do not play.
    Loops,
}

/// Whether the stop cue `stop` stops the sound `ev` asks for, whose layers
/// have the Wwise object paths `paths`, and how much of it.
fn stops_early<'a>(
    stop: &viewer_bodies::fx::AttenuatedSoundEvent,
    stops: &[swtor_world::sfx::StopTarget],
    ev: &viewer_bodies::fx::AttenuatedSoundEvent,
    mut paths: impl Iterator<Item = &'a [u32]>,
) -> Option<StoppedEarly> {
    if stop.stop_event.is_empty() {
        return (stop.owner.is_some() && stop.owner == ev.owner).then_some(StoppedEarly::Loops);
    }
    if stop.source_entity.is_some() && stop.source_entity != ev.source_entity {
        return None;
    }
    (ev.stop_event.eq_ignore_ascii_case(&stop.stop_event)
        || paths.any(|p| stops.iter().any(|s| p.contains(&s.target))))
    .then_some(StoppedEarly::All)
}

fn entity_audio_switches(
    entity_id: Option<EntityId>,
    skinned_bodies: &Query<(&Body, &viewer_bodies::SkinnedBody)>,
    sound_types: &swtor_world::sfx::ItemSoundTypes,
    rtpc: Option<&viewer_music::sfx::CombatAudioRuntime>,
) -> Vec<(u32, u32)> {
    let mut out = Vec::new();
    if let Some(eid) = entity_id
        && let Some((_, sk)) = skinned_bodies.iter().find(|(b, _)| b.0 == eid)
    {
        out.extend(sound_types.switches_for_weapons(
            sk.melee_sound_type.as_deref(),
            sk.melee_offhand_sound_type.as_deref(),
            sk.ranged_sound_type.as_deref(),
            sk.ranged_offhand_sound_type.as_deref(),
        ));
    }
    if let Some(rtpc) = rtpc {
        out.push((
            swtor_world::music::fnv1_32(swtor_combat_data::combat_audio::SWITCH_GROUP_SURFACE),
            rtpc.0.surface.wwise_switch_id(),
        ));
    }
    out
}

#[allow(clippy::too_many_arguments)]
pub fn spawn_fx_sound_entity(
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
        let mut sound = commands.spawn((
            viewer_music::sfx::AbilitySound,
            viewer_music::sfx::ActiveVoiceMeta {
                priority,
                effective_gain: initial_vol,
                started_at,
                is_loop: looping,
                is_player,
            },
            settings.with_volume(bevy::audio::Volume::Linear(start_vol)),
        ));
        viewer_music::sfx::play_file(&mut sound, handle, audio_sources, scaled_audio);
        (sound, 1.0)
    };
    ec.insert((
        FxVoice {
            path: path.to_vec(),
            stop_event: ev.stop_event.clone(),
            source_entity: ev.source_entity,
            owner: ev.owner,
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
    use swtor_world::sfx::Gap;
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
        let (remaining, gap, end) = layer.repeat.plan();
        if remaining == Some(1) && layer.delay <= 0.01 && end.is_none() {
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
                owner: ev.owner,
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
                end: viewer_music::sfx::LayerEnd::after(app_now, end),
            },
            // An area change takes away what has a place in the world.
            Transform::default(),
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

/// Ends the endless sounds the effect `owner` started.
#[allow(clippy::type_complexity)]
fn end_owned_loops(
    commands: &mut Commands,
    owner: Entity,
    fade_out: f32,
    effects_volume: f32,
    voices: &mut Query<(
        Entity,
        &FxVoice,
        Option<&FxLayerDriver>,
        Option<&mut FxSoundFade>,
        Option<&FxSoundScale>,
    )>,
) {
    let mut playing = Vec::new();
    for (ent, voice, driver, _, _) in voices.iter() {
        if voice.owner == Some(owner)
            && let Some(driver) = driver
            && driver.remaining.is_none()
        {
            playing.extend(driver.current.map(|(sound, _, _)| sound));
            commands.entity(ent).try_despawn();
        }
    }
    for sound in playing {
        if let Ok((_, _, _, fade, scale)) = voices.get_mut(sound) {
            stop_fx_sound_entity(commands, sound, fade, scale, fade_out, effects_volume);
        } else {
            commands.entity(sound).try_despawn();
        }
    }
}

/// Drains `viewer_bodies::fx::FxSoundQueue` and plays 3D-attenuated `_fx3DSoundList`
/// / `_fxSoundList` events through Bevy's audio player with async WEM decoding.
/// A sound event written as a start and stop pair, `Play_x,Stop_x`: the
/// two events. `None` for a single event.
pub fn split_event_pair(event: &str) -> Option<(String, String)> {
    let (start, stop) = event.split_once(',')?;
    let (start, stop) = (start.trim(), stop.trim());
    (!start.is_empty()).then(|| (start.to_string(), stop.to_string()))
}

/// The sound sets of the character `npc`, read from the game's data once.
fn npc_soundsets<'a>(
    cache: &'a mut std::collections::HashMap<String, fmt_swtor::gom::known::NppSoundsets>,
    catalog: &swtor_world::catalog::PrototypeCatalog,
    install: &tor_vfs::Install,
    npc: &str,
) -> &'a fmt_swtor::gom::known::NppSoundsets {
    cache.entry(npc.to_string()).or_insert_with(|| {
        catalog
            .npp_fields_for_npc(install, npc)
            .map(|f| fmt_swtor::gom::known::NppSoundsets::from_fields(&f))
            .unwrap_or_default()
    })
}

/// Whether a character with these sound sets sounds like metal when it is hit.
fn sounds_like_metal(
    sets: &fmt_swtor::gom::known::NppSoundsets,
    sounds: &viewer_music::sfx::AbilitySounds,
) -> bool {
    sets.sound_package
        .as_deref()
        .is_some_and(|package| sounds.soundset_packages.is_metal(package))
}

/// Tells the effects which characters are made of metal, by the sound they make
/// when they are hit. Shots strike sparks from those. One kind of character is
/// read each frame, because the first read of one takes a moment.
pub fn note_metal_bodies(
    mut scripts: ResMut<viewer_fx::fx::FxScripts>,
    game: Option<Res<Game>>,
    install: Option<Res<viewer::SharedInstall>>,
    catalog: Option<Res<viewer::SharedCatalog>>,
    sounds: Option<Res<viewer_music::sfx::AbilitySounds>>,
) {
    let (Some(game), Some(install), Some(catalog), Some(sounds)) = (game, install, catalog, sounds)
    else {
        return;
    };
    // The table of the sounds is read in the background.
    if sounds.soundset_packages.is_empty() {
        return;
    }
    let Some(npc) = scripts.unknown_record(&game) else {
        return;
    };
    let mut read = std::collections::HashMap::new();
    let sets = npc_soundsets(&mut read, &catalog.0, &install.0, npc);
    scripts.set_metal(npc, sounds_like_metal(sets, &sounds));
}

#[allow(clippy::too_many_arguments, clippy::type_complexity)]
pub fn play_fx_sounds(
    mut commands: Commands,
    time: Res<Time>,
    mut queue: ResMut<viewer_bodies::fx::FxSoundQueue>,
    install: Option<Res<viewer::SharedInstall>>,
    banks: Option<Res<viewer_music::sfx::SfxBanks>>,
    sounds: Option<ResMut<viewer_music::sfx::AbilitySounds>>,
    world_ctx: (
        Option<Res<Game>>,
        Option<Res<viewer::Walk>>,
        Option<Res<viewer_music::sfx::CombatAudioRuntime>>,
        Option<Res<viewer::SharedCatalog>>,
        Query<(&Body, &viewer_bodies::SkinnedBody)>,
    ),
    mut audio: ResMut<Assets<AudioSource>>,
    mut scaled_audio: ResMut<Assets<viewer_music::sfx::ScaledAudio>>,
    cameras: Query<&GlobalTransform, With<MainCamera>>,
    bodies: Query<(&Body, &GlobalTransform)>,
    playing: Query<
        (Entity, Option<&viewer_music::sfx::ActiveVoiceMeta>),
        With<viewer_music::sfx::AbilitySound>,
    >,
    mut voices: Query<(
        Entity,
        &FxVoice,
        Option<&FxLayerDriver>,
        Option<&mut FxSoundFade>,
        Option<&FxSoundScale>,
    )>,
    pending_q: (
        Query<(Entity, &mut DelayedFxSound)>,
        Query<(Entity, &mut PendingFxSound)>,
        Query<(Entity, &mut PendingKitSound)>,
    ),
    bark_state: (
        Local<AcbBarkCache>,
        Local<std::collections::HashMap<String, fmt_swtor::gom::known::NppSoundsets>>,
        Local<std::collections::HashMap<EntityId, f64>>,
    ),
) {
    let _slow = SlowSystem::new("play_fx_sounds");
    let (mut delayed, mut pending, mut pending_kits) = pending_q;
    let (mut acb_barks, mut npc_soundset_cache, mut bark_cooldowns) = bark_state;
    let (game, walk, audio_rtpc, catalog, skinned_bodies) = world_ctx;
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

    // Poll any in-flight async `.acb` combat bark decode tasks first.
    for (bark_handle, play) in acb_barks.poll_pending(&mut audio, app_now) {
        let bark_prio = fmt_swtor::wwise::AudioPriorityClass::VocalBark.base_priority();
        if !ensure_voice_slot(
            &mut commands,
            &mut active_voices,
            &mut count,
            bark_prio,
            play.incoming_gain,
        ) {
            continue;
        }
        if let Some(ent) = spawn_fx_sound_entity_with_meta(
            &mut commands,
            bark_handle,
            &[],
            &play.ev,
            tune.effects_volume,
            0.0,
            false,
            cam_pos,
            &bodies,
            &audio,
            &mut scaled_audio,
            collision,
            bark_prio,
            app_now,
            play.is_player,
        ) {
            active_voices.push((ent, bark_prio, play.incoming_gain, app_now, false));
            count += 1;
        }
    }

    // Poll any in-flight async FX sound decode tasks first.
    if let Some(mut sounds) = sounds {
        for (ent, mut pk) in &mut pending_kits {
            let mut still_running = Vec::new();
            for mut task in pk.tasks.drain(..) {
                if let Some((sref, ogg_opt)) =
                    bevy::tasks::futures_lite::future::block_on(bevy::tasks::poll_once(&mut task))
                {
                    if !sounds.files.contains_key(&sref) {
                        let handle = match ogg_opt {
                            Some(ogg) => Some(audio.add(AudioSource { bytes: ogg.into() })),
                            None => {
                                sounds.failed += 1;
                                None
                            }
                        };
                        sounds.insert_file(sref, handle);
                    } else {
                        sounds.touch_file(&sref);
                    }
                } else {
                    still_running.push(task);
                }
            }
            pk.tasks = still_running;
            if pk.tasks.is_empty() {
                for (key, plan) in pk.events.drain(..) {
                    if sounds.fx_layers.contains_key(&key) {
                        continue;
                    }
                    let fx_layers: Vec<viewer_music::sfx::CachedFxLayer> = plan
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
                commands.entity(ent).try_despawn();
            }
        }
        // The sounds started in this run: their voices are not there to be
        // stopped until the next one.
        let mut just_started: Vec<viewer_bodies::fx::AttenuatedSoundEvent> = Vec::new();
        for (ent, mut p) in &mut pending {
            if let Some(decoded_layers) =
                bevy::tasks::futures_lite::future::block_on(bevy::tasks::poll_once(&mut p.task))
            {
                let mut cached_layers = Vec::new();
                for (meta, decoded_choices) in p.plan.iter().zip(decoded_layers) {
                    let mut choices = Vec::new();
                    for (sref, ogg_opt) in decoded_choices {
                        let handle = if let Some(existing) = sounds.files.get(&sref).cloned() {
                            sounds.touch_file(&sref);
                            existing
                        } else {
                            let h = ogg_opt.map(|ogg| audio.add(AudioSource { bytes: ogg.into() }));
                            sounds.insert_file(sref, h.clone());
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
                for (ev, stopped) in std::mem::take(&mut p.asked) {
                    let to_play: Vec<viewer_music::sfx::CachedFxLayer> = match stopped {
                        None => cached_layers.clone(),
                        Some(StoppedEarly::All) => Vec::new(),
                        Some(StoppedEarly::Loops) => cached_layers
                            .iter()
                            .filter(|l| !l.repeat.loops())
                            .cloned()
                            .collect(),
                    };
                    if to_play.is_empty() {
                        continue;
                    }
                    spawn_fx_layers(
                        &mut commands,
                        &to_play,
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
                    just_started.push(ev);
                }
                if p.switches.is_empty() {
                    sounds.fx_layers.insert(p.event_key.clone(), cached_layers);
                } else {
                    sounds.insert_switched_fx_layers(
                        (p.event_key.clone(), p.switches.clone()),
                        cached_layers,
                    );
                }
                commands.entity(ent).try_despawn();
            }
        }

        if queue.0.is_empty() {
            return;
        }
        let mut events = std::mem::take(&mut queue.0);
        let (Some(install), Some(banks)) = (install, banks) else {
            return;
        };
        for mut ev in events.drain(..) {
            // Some effects write their loop's start and stop as one pair
            // (`Play_…loop,Stop_…loop`): the bank knows them apart.
            if let Some((start, stop)) = split_event_pair(&ev.start_event) {
                if ev.stop_event.is_empty() {
                    ev.stop_event = stop;
                }
                ev.start_event = start;
            }
            if ev.delay > 0.01 && !ev.start_event.is_empty() {
                commands.spawn((
                    DelayedFxSound {
                        remaining: ev.delay,
                        ev,
                    },
                    Transform::default(),
                ));
                continue;
            }
            // A bark is a line of a conversation. The background speech system
            // plays its voice and moves the speaker's face.
            if let Some((conversation, node)) = viewer_talk::background::bark_of(&ev.start_event) {
                viewer_talk::background::ask(viewer_talk::background::SpeechAsk {
                    conversation: conversation.to_string(),
                    opening: viewer_talk::background::Opening::Line(node),
                    unit: ev.source_entity,
                    target: None,
                });
                continue;
            }
            // Stop-only cue emitted when an FxInstance ends or is cancelled.
            if ev.start_event.is_empty() {
                let stops = if ev.stop_event.is_empty() {
                    Vec::new()
                } else {
                    banks.0.event_stops(&ev.stop_event.to_ascii_lowercase())
                };
                if just_started
                    .iter()
                    .any(|s| stops_early(&ev, &stops, s, std::iter::empty()).is_some())
                {
                    queue.0.push(ev);
                    continue;
                }
                for (ent, d) in &delayed {
                    if stops_early(&ev, &stops, &d.ev, std::iter::empty()).is_some() {
                        commands.entity(ent).try_despawn();
                    }
                }
                for (_, mut p) in &mut pending {
                    let PendingFxSound { asked, plan, .. } = &mut *p;
                    for (asked, stopped) in asked {
                        let paths = plan.iter().map(|l| l.path.as_slice());
                        let how = stops_early(&ev, &stops, asked, paths);
                        if how.is_some() && *stopped != Some(StoppedEarly::All) {
                            *stopped = how;
                        }
                    }
                }
                if let Some(owner) = ev.owner {
                    end_owned_loops(
                        &mut commands,
                        owner,
                        ev.fade_out,
                        tune.effects_volume,
                        &mut voices,
                    );
                }
                if !ev.stop_event.is_empty() {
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
            if swtor_world::sfx::is_bolt_impact(&ev.start_event)
                && banks.0.has_event(swtor_world::sfx::HARD_BOLT_IMPACT)
            {
                // A sound that names nobody, as one in a cutscene, stays as it is.
                let hard = ev.source_entity.is_some_and(|who| {
                    let record = game.as_deref().and_then(|g| {
                        g.foe_records
                            .get(&who)
                            .or_else(|| g.companion_records.get(&who))
                    });
                    who == viewer_fx::fx::WORLD
                        || record.zip(catalog.as_deref()).is_some_and(|(npc, cat)| {
                            let sets =
                                npc_soundsets(&mut npc_soundset_cache, &cat.0, &install.0, npc);
                            sounds_like_metal(sets, &sounds)
                        })
                });
                if hard {
                    ev.start_event = swtor_world::sfx::HARD_BOLT_IMPACT.to_string();
                }
            }
            just_started.push(ev.clone());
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
            if !ensure_voice_slot(
                &mut commands,
                &mut active_voices,
                &mut count,
                priority,
                incoming_gain,
            ) {
                continue;
            }
            // Combat bark resolution: resolve the speaker's vocal soundset from
            // `npp.*` (`nppVocalSoundsetOverride` / `nppSoundPackage` ->
            // `sndSoundsetPackagePrototype`), enforce per-speaker cooldowns, and
            // prefer Wwise `.bnk` playback (`Play_voc_*` switched by
            // `VOCAL_SWITCH_GROUP_ID`) when the event exists in `SoundBanks`.
            let bark_kind = fmt_swtor::acb::classify_bark_name(&ev.start_event);
            let mut vocal_switch: Option<(u32, u32)> = None;
            if let Some(bark_kind) = bark_kind {
                if let Some(id) = ev.source_entity
                    && bark_kind != fmt_swtor::acb::CombatBarkKind::Defeat
                    && let Some(&prev) = bark_cooldowns.get(&id)
                    && app_now - prev < 2.2
                {
                    continue;
                }
                let vocal_soundset = ev.source_entity.and_then(|id| {
                    let g = game.as_deref()?;
                    if id == PLAYER {
                        return Some(g.menu.gameplay.discipline_key().to_ascii_lowercase());
                    }
                    let npc_fqn = g.foe_records.get(&id)?;
                    let cat = catalog.as_deref()?;
                    let npp_sets =
                        npc_soundsets(&mut npc_soundset_cache, &cat.0, &install.0, npc_fqn);
                    npp_sets.vocal_soundset_override.clone().or_else(|| {
                        npp_sets.sound_package.as_deref().and_then(|pkg| {
                            sounds
                                .soundset_packages
                                .vocal_soundset(pkg)
                                .map(str::to_string)
                        })
                    })
                });
                if let Some(vs) = vocal_soundset.as_deref() {
                    vocal_switch =
                        Some(swtor_world::sfx::SoundsetPackages::switch_for_vocal_soundset(vs));
                    if !banks.0.has_event(&ev.start_event) {
                        match acb_barks.resolve_or_queue(
                            &install.0,
                            vs,
                            bark_kind,
                            &ev,
                            is_player,
                            incoming_gain,
                            app_now,
                        ) {
                            BarkResolve::Ready(bark_handle) => {
                                if let Some(ent) = spawn_fx_sound_entity_with_meta(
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
                                ) {
                                    if let Some(id) = ev.source_entity {
                                        bark_cooldowns.insert(id, app_now);
                                    }
                                    active_voices.push((
                                        ent,
                                        fmt_swtor::wwise::AudioPriorityClass::VocalBark
                                            .base_priority(),
                                        incoming_gain,
                                        app_now,
                                        false,
                                    ));
                                    count += 1;
                                    continue;
                                }
                            }
                            BarkResolve::Pending => continue,
                            BarkResolve::Missing => {}
                        }
                    }
                }
                if let Some(id) = ev.source_entity {
                    bark_cooldowns.insert(id, app_now);
                }
            }
            let mut switches = entity_audio_switches(
                ev.source_entity,
                &skinned_bodies,
                &sounds.item_sound_types,
                audio_rtpc.as_deref(),
            );
            if let Some(vsw) = vocal_switch {
                switches.push(vsw);
            }
            if !switches.is_empty()
                && let Some(layers) = sounds
                    .switched_fx_layers
                    .get(&(key.clone(), switches.clone()))
                    .cloned()
            {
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
            if switches.is_empty()
                && let Some(layers) = sounds.fx_layers.get(&key).cloned()
            {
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
            if switches.is_empty() {
                // Legacy/preloaded fallback for events stored only in `sounds.layers` or `sounds.by_event`.
                if let Some(layers) = sounds.layers.get(&key).filter(|l| !l.is_empty()) {
                    for choices in layers {
                        if !ensure_voice_slot(
                            &mut commands,
                            &mut active_voices,
                            &mut count,
                            priority,
                            incoming_gain,
                        ) {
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
            }
            let plan = decode_fx_plan(
                banks
                    .0
                    .event_layers_with_switches(&ev.start_event, &switches),
            );
            if plan.is_empty() {
                if std::env::var("OPENHERO_FX_LOG").is_ok_and(|v| v == "1") && stops.is_empty() {
                    eprintln!("fx sound {key}: no such event in the banks");
                }
                if switches.is_empty() {
                    sounds.fx_layers.insert(key, Vec::new());
                } else {
                    sounds.insert_switched_fx_layers((key, switches), Vec::new());
                }
                continue;
            }
            // Join an in-flight decode of the same event key + switches.
            if let Some((_, mut p)) = pending
                .iter_mut()
                .find(|(_, p)| p.event_key == key && p.switches == switches)
            {
                p.also(ev);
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
                            .map(|s| {
                                let ogg = banks_arc.ogg(&install_arc, s).ok();
                                (s, ogg.map(with_tables_read))
                            })
                            .collect()
                    })
                    .collect()
            });
            commands.spawn((
                PendingFxSound {
                    event_key: key,
                    switches,
                    asked: vec![(ev, None)],
                    plan,
                    task,
                },
                Transform::default(),
            ));
        }
    } else {
        queue.0.clear();
    }
}

#[allow(clippy::too_many_arguments)]
pub fn drive_fx_layers(
    mut commands: Commands,
    time: Res<Time>,
    cameras: Query<&GlobalTransform, With<MainCamera>>,
    bodies: Query<(&Body, &GlobalTransform)>,
    audio: Res<Assets<AudioSource>>,
    mut scaled_audio: ResMut<Assets<viewer_music::sfx::ScaledAudio>>,
    mut drivers: Query<(Entity, &FxVoice, &mut FxLayerDriver)>,
    mut alive: Query<
        (Option<&mut FxSoundFade>, Option<&FxSoundScale>),
        With<viewer_music::sfx::AbilitySound>,
    >,
) {
    use swtor_world::sfx::Gap;
    let now = time.elapsed_secs_f64();
    let cam_pos = cameras.iter().next().map(|xf| xf.translation());
    let mut count = alive.iter().count();
    for (entity, voice, mut d) in &mut drivers {
        // The event's own end stops the layer, whatever is left of it.
        if let Some(fade_out) = d.end.and_then(|end| end.due(now)) {
            if let Some((sound, ..)) = d.current
                && let Ok((fade, scale)) = alive.get_mut(sound)
            {
                stop_fx_sound_entity(
                    &mut commands,
                    sound,
                    fade,
                    scale,
                    fade_out,
                    d.effects_volume,
                );
            }
            commands.entity(entity).try_despawn();
            continue;
        }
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
            if d.current.is_none() || (d.end.is_none() && matches!(d.gap, Gap::StartToStart { .. }))
            {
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
    (
        (vol * atten / sink_scale).clamp(0.0, 4.0),
        false,
        remove_fade,
    )
}

pub fn step_fx_sound_fades(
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
pub struct CombatLoopSound {
    pub owner: EntityId,
    pub kind: viewer_bodies::driven::LoopKind,
}

/// The sound a voice made last (see `CombatSoundEvent::voice`).
#[derive(Component)]
pub struct CombatVoice(pub Entity);

/// Drains `viewer_bodies::driven::CombatSoundQueue` and plays 3D-attenuated
/// combat and footstep Wwise events (including looping saber hum and saberlock
/// clash loops).
#[allow(clippy::too_many_arguments, clippy::type_complexity)]
pub fn play_combat_sounds(
    mut commands: Commands,
    time: Res<Time>,
    mut queue: ResMut<viewer_bodies::driven::CombatSoundQueue>,
    mut sounds: Option<ResMut<viewer_music::sfx::AbilitySounds>>,
    world_ctx: (
        Option<Res<Game>>,
        Option<Res<viewer::Walk>>,
        Option<Res<Armory>>,
        Option<Res<viewer::SharedInstall>>,
        Option<Res<viewer_music::sfx::SfxBanks>>,
        Query<(&Body, &viewer_bodies::SkinnedBody)>,
    ),
    mut music: Option<ResMut<viewer_music::MusicPlayer>>,
    mut audio_rtpc: Option<ResMut<viewer_music::sfx::CombatAudioRuntime>>,
    mut audio_sources: ResMut<Assets<AudioSource>>,
    mut scaled_audio: ResMut<Assets<viewer_music::sfx::ScaledAudio>>,
    camera: Query<&GlobalTransform, With<MainCamera>>,
    playing: Query<
        (Entity, Option<&viewer_music::sfx::ActiveVoiceMeta>),
        With<viewer_music::sfx::AbilitySound>,
    >,
    (loops, voices): (
        Query<(Entity, &CombatLoopSound)>,
        Query<(Entity, &CombatVoice)>,
    ),
    mut rng: Local<u64>,
    mut bags: Local<std::collections::HashMap<String, Vec<usize>>>,
    mut last_pick: Local<std::collections::HashMap<String, usize>>,
) {
    let (game, walk, armory, install, banks, skinned_bodies) = world_ctx;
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
        let surface = swtor_combat_data::combat_audio::SurfaceMaterial::from_tag(surface_tag);
        rtpc.0
            .update_combat_telemetry(hp_ratio, in_combat, engaged, surface);
    }

    if queue.0.is_empty() {
        return;
    }
    let events = std::mem::take(&mut queue.0);
    let Some(sounds) = sounds.as_deref_mut() else {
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
    let mut same_frame_loops: std::collections::HashMap<
        (EntityId, viewer_bodies::driven::LoopKind),
        Entity,
    > = std::collections::HashMap::new();
    for ev in events {
        if let Some((owner, kind)) = ev.stop_loop.or(ev.start_loop) {
            for (ent, tag) in &loops {
                if tag.owner == owner && tag.kind == kind {
                    commands.entity(ent).try_despawn();
                    active_voices.retain(|(e, ..)| *e != ent);
                    count = count.saturating_sub(1);
                }
            }
            if let Some(ent) = same_frame_loops.remove(&(owner, kind)) {
                commands.entity(ent).try_despawn();
                active_voices.retain(|(e, ..)| *e != ent);
                count = count.saturating_sub(1);
            }
            if ev.stop_loop.is_some() && ev.event.is_empty() {
                continue;
            }
        }
        if ev.event.is_empty() {
            continue;
        }
        let key = ev.event.to_ascii_lowercase();
        let switches = if ev.owner.is_some() {
            entity_audio_switches(
                ev.owner,
                &skinned_bodies,
                &sounds.item_sound_types,
                audio_rtpc.as_deref(),
            )
        } else {
            Vec::new()
        };
        let choices: Option<&viewer_music::sfx::Choices> = if !switches.is_empty() {
            let cache_key = (key.clone(), switches.clone());
            if !sounds.switched_by_event.contains_key(&cache_key)
                && let (Some(banks), Some(install)) = (banks.as_deref(), install.as_deref())
            {
                let mut handles = Vec::new();
                for sref in banks
                    .0
                    .event_with_switches(ev.event, &switches)
                    .into_iter()
                    .flatten()
                    .take(16)
                {
                    if let Some(existing) = sounds.files.get(&sref).cloned() {
                        sounds.touch_file(&sref);
                        if let Some(h) = existing {
                            handles.push(h);
                        }
                    } else {
                        let h = banks
                            .0
                            .ogg(&install.0, sref)
                            .ok()
                            .map(|ogg| audio_sources.add(AudioSource { bytes: ogg.into() }));
                        sounds.insert_file(sref, h.clone());
                        if let Some(h) = h {
                            handles.push(h);
                        }
                    }
                }
                sounds.insert_switched_by_event(cache_key.clone(), handles);
            }
            sounds
                .switched_by_event
                .get(&cache_key)
                .filter(|c| !c.is_empty())
                .or_else(|| sounds.by_event.get(&key))
        } else {
            sounds.by_event.get(&key)
        };
        let Some(choices) = choices else {
            continue;
        };
        if choices.is_empty() {
            continue;
        }
        let is_loco = matches!(
            ev.event,
            swtor_combat_data::combat_audio::FOOTSTEP_RUN
                | swtor_combat_data::combat_audio::FOOTSTEP_WALK
                | swtor_combat_data::combat_audio::ARMOR_FOLEY
                | swtor_combat_data::combat_audio::BODY_LAND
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
            swtor_combat_data::combat_audio::compute_audio_occlusion(blocked, dist, reach)
                .gain_scale
        } else {
            1.0
        };
        let vol =
            (tune.effects_volume * ev.gain * loco_scale * fade * fade * occ_scale).clamp(0.0, 1.5);
        if vol <= 0.0002 {
            continue;
        }
        if let Some(voice) = ev.voice {
            for (ent, _) in voices.iter().filter(|(_, v)| v.0 == voice) {
                commands.entity(ent).try_despawn();
                let before = active_voices.len();
                active_voices.retain(|(e, ..)| *e != ent);
                count = count.saturating_sub(before - active_voices.len());
            }
        }
        let priority =
            classify_combat_voice_priority(is_loco, ev.start_loop.is_some(), dist, reach);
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
            let mut sound = commands.spawn((
                viewer_music::sfx::AbilitySound,
                viewer_music::sfx::ActiveVoiceMeta {
                    priority,
                    effective_gain: jitter_vol,
                    started_at: app_now,
                    is_loop: true,
                    is_player: false,
                },
                CombatLoopSound { owner, kind },
                PlaybackSettings::LOOP.with_volume(bevy::audio::Volume::Linear(jitter_vol)),
            ));
            viewer_music::sfx::play_file(&mut sound, handle, &audio_sources, &mut scaled_audio);
            let ent = sound.id();
            same_frame_loops.insert((owner, kind), ent);
            ent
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
        if let Some(voice) = ev.voice {
            commands.entity(spawned).insert(CombatVoice(voice));
        }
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

/// Queues the script sound events of every ability in `kit` that are not
/// decoded yet onto `AsyncComputeTaskPool`, inserting `AudioSource` handles
/// into `AbilitySounds` once ready without blocking `Update`.
pub fn load_kit_sounds(
    commands: &mut Commands,
    install: &std::sync::Arc<tor_vfs::Install>,
    source: &swtor_world::catalog::InstallSource,
    banks: &std::sync::Arc<swtor_world::sfx::SoundBanks>,
    sounds: &mut viewer_music::sfx::AbilitySounds,
    kit: &swtor_combat_data::arsenal::Kit,
) {
    let mut seen_events = std::collections::HashSet::new();
    let mut queued_refs = std::collections::HashSet::new();
    let mut pending_events = Vec::new();
    let mut tasks = Vec::new();
    for (_, name) in &kit.abilities {
        for event in ability_sound_events(install, source.catalog, source, name) {
            let key = event.to_ascii_lowercase();
            if sounds.fx_layers.contains_key(&key) || !seen_events.insert(key.clone()) {
                continue;
            }
            let plan = decode_fx_plan(banks.event_layers(&event));
            let mut missing = false;
            for meta in &plan {
                for &s in &meta.choices {
                    if !sounds.files.contains_key(&s) {
                        missing = true;
                        if queued_refs.insert(s) {
                            let install_arc = install.clone();
                            let banks_arc = banks.clone();
                            tasks
                                .push(bevy::tasks::AsyncComputeTaskPool::get().spawn(async move {
                                    let ogg = banks_arc.ogg(&install_arc, s).ok();
                                    (s, ogg.map(with_tables_read))
                                }));
                        }
                    }
                }
            }
            if !missing {
                let fx_layers: Vec<viewer_music::sfx::CachedFxLayer> = plan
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
            } else {
                pending_events.push((key, plan));
            }
        }
    }
    if !tasks.is_empty() || !pending_events.is_empty() {
        commands.spawn(PendingKitSound {
            tasks,
            events: pending_events,
        });
    }
}

/// Places the enemy the spawner asked for in front of the player: its kit
/// from its record, its clips and sounds, and its look. An enemy that cannot
/// be dressed (OpenHero dresses humanoids only so far) is not placed.
#[allow(clippy::too_many_arguments)]
pub fn spawn_enemy(
    mut commands: Commands,
    request: Option<Res<openhero_state::SpawnRequest>>,
    mut game: ResMut<Game>,
    armory: Option<Res<Armory>>,
    area: Option<Res<AreaMaterials>>,
    mut builder: Option<ResMut<TestBodyBuilder>>,
    mut walk: Option<ResMut<Walk>>,
    banks: Option<Res<viewer_music::sfx::SfxBanks>>,
    mut sounds: ResMut<viewer_music::sfx::AbilitySounds>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    mut images: ResMut<Assets<Image>>,
) {
    let Some(request) = request else { return };
    commands.remove_resource::<openhero_state::SpawnRequest>();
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
    let mut fight = swtor_combat_data::arsenal::npc_fight(
        &source,
        &armory.tables,
        &armory.keys,
        &fields,
        &armory.practice,
    );
    let extra = read_foe_extra(&source, &record);
    let combat_end =
        add_combat_end_ability(&extra, &source, &armory.tables, &armory.keys, &mut fight);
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
    let english = swtor_combat_data::abilities::english_names(install, &kit.name_refs);
    for (def, name) in &kit.abilities {
        let label = english
            .get(&def.id)
            .cloned()
            .unwrap_or_else(|| swtor_combat_data::arsenal::display_name(name));
        remember_name(def.id, label);
    }
    step("names");
    let weapons =
        viewer::appearance::weapon_meshes_for_record(install, &builder.catalog, &fields, "bmf");
    if let Some(table) = &armory.actions {
        register_kit_clips(
            install,
            &armory.catalog,
            &source,
            table,
            script_names(&kit),
            script_weapon(&weapons),
            KitOwner::Other,
        );
    }
    if let Some(banks) = &banks {
        step("clips");
        load_kit_sounds(&mut commands, install, &source, &banks.0, &mut sounds, &kit);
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
    let id = openhero_state::free_id(&g.world);
    let sim_at = viewer::from_bevy(at).map(|x| x.round() as i32);
    let health = max_hp;
    let mut unit = sim::Unit::new(id, health, sim_at, true);
    unit.level = level;
    unit.stats = sim::resolve::Stats::for_npc(toughness.max(0) as u8, fight.armour);
    unit.own_damage = own_damage(&kit);
    unit.dual_wielding = weapons.dual_wielding();
    unit.blade = blade_of_meshes(&weapons);
    unit.body_radius = body_radius_cm(&source, &fields);
    unit.speed = sim::ai::NPC_RUN_SPEED;
    let mut brain = sim::ai::Brain::swtor(
        sim_at,
        kit.bar.clone(),
        swtor_combat_data::arsenal::reach(&kit),
        (aggro * 100.0) as i32,
        None,
    );
    brain.chances = kit.chances.clone();
    brain.priorities = kit.priorities.clone();
    brain.thresholds = kit.thresholds.clone();
    brain.target_thresholds = kit.target_thresholds.clone();
    brain.attack_waves = kit.attack_waves.clone();
    unit.brain = Some(brain);
    unit.passives = kit.passives.as_slice().into();
    unit.knockback_immune = extra.npc.knockback_immune;
    unit.combat_end_ability = combat_end;
    g.world.units.push(unit);
    walk.foes.insert(
        id,
        FoeWalk {
            motion: first_motion(&extra, bevy_to_area(at)),
            moving: false,
            ..Default::default()
        },
    );
    let dressed = match viewer::appearance::appearance_for_record_seeded(
        install,
        &builder.catalog,
        &record,
        u64::from(id.0),
    ) {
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
pub fn area_enemy_aggro_and_friend_cm(npc: &fmt_swtor::gom::known::Npc) -> (i32, i32) {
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
pub fn area_enemy_aggro_cm(npc: &fmt_swtor::gom::known::Npc) -> i32 {
    area_enemy_aggro_and_friend_cm(npc).0
}

/// Whether the area `area_id` is a flashpoint played in its story mode.
/// Open-world and planetary areas always return `false` so their NPC HP
/// values remain completely untouched.
pub fn is_story_mode_flashpoint(area_id: &str) -> bool {
    let id = area_id.trim().parse::<u64>().ok();
    id.and_then(swtor_combat_data::level_sync::mode_of) == Some(PhaseMode::Story)
}

/// What an enemy kind's fight data depends on: its `npc.` record, whether the
/// player is on the Empire's side, and in a story mode flashpoint the level
/// the player fights at.
pub type EnemyKey = (String, bool, Option<u8>);

/// The key of an enemy kind's fight data in the area `area_id`, for a player
/// who fights at `player_level` there. The level counts only in a story mode
/// flashpoint, where the enemies follow it. Those armed after the player
/// gained a level get the new one, and those armed before keep theirs.
pub fn area_enemy_cache_key(
    record: &str,
    empire_player: bool,
    area_id: &str,
    player_level: u8,
) -> EnemyKey {
    (
        record.to_string(),
        empire_player,
        is_story_mode_flashpoint(area_id).then_some(player_level),
    )
}

/// Wires placed live area enemies to `sim::ai::Brain::swtor` once `Armory` and
/// `Walk` are ready. Friendly NPCs are left untouched as normal `AreaNpc`
/// entities; hostile NPCs receive a `sim::Unit`, `Brain::swtor`, `FoeWalk`,
/// combat abilities/clips/FX/sounds, and `Body(EntityId)` on their spawned root.
#[allow(clippy::too_many_arguments)]
pub fn arm_area_enemies(
    mut commands: Commands,
    mut pending: Option<ResMut<PendingAreaEnemies>>,
    mut game: ResMut<Game>,
    armory: Option<Res<Armory>>,
    (area, area_play): (Option<Res<AreaMaterials>>, Option<Res<AreaPlay>>),
    mut walk: Option<ResMut<Walk>>,
    banks: Option<Res<viewer_music::sfx::SfxBanks>>,
    mut sounds: ResMut<viewer_music::sfx::AbilitySounds>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    mut index: ResMut<crate::QuestIndex>,
    (area_patrols, mut pending_npcs, ledger, generation, shown, bodies): (
        Option<Res<viewer_area::area_stream::AreaNpcPatrols>>,
        Option<ResMut<viewer_area::area_stream::PendingAreaNpcs>>,
        Option<ResMut<SpawnLedger>>,
        Option<Res<openhero_state::AreaGeneration>>,
        Query<&Visibility>,
        Query<&Body>,
    ),
    mut phase_state: Option<ResMut<openhero_state::phases::PhaseState>>,
    mut spawner_factions_cache: Local<std::collections::HashMap<String, Option<i64>>>,
    mut combat_hydra_cache: Local<std::collections::HashMap<String, bool>>,
    mut reading: Local<std::collections::HashMap<EnemyKey, EnemySpecTask>>,
) {
    let Some(pending) = pending.as_deref_mut() else {
        return;
    };
    let Some(mut ledger) = ledger else {
        commands.init_resource::<SpawnLedger>();
        return;
    };
    ledger.enter(generation.as_deref().map(|g| g.0));
    let (Some(armory), Some(area), Some(walk)) = (armory, area, walk.as_deref_mut()) else {
        return;
    };
    let loadout = game.menu.gameplay.loadout;
    let empire_player =
        empire_player(input::options::LOADOUTS[loadout.min(input::options::LOADOUTS.len() - 1)].0);
    populate_world_factions(&mut game.world, &armory.factions, empire_player);
    if let Some(npcs) = &mut pending_npcs {
        let world = &game.world;
        let more = ledger.due_top_ups(world.now, |who| world.unit(who).map(|u| u.alive()));
        if !more.is_empty() {
            npcs.pending.extend(more);
        }
    }
    if pending.queue.is_empty() {
        return;
    }
    if std::env::var("OPENHERO_FOES").is_ok_and(|v| v == "0") {
        pending.queue.clear();
        return;
    }
    let install = &area.install;
    let source = swtor_world::catalog::InstallSource {
        catalog: &armory.catalog,
        install,
    };
    let area_id = area_play.as_deref().map_or("", |a| a.id.as_str());
    // Asked of the area itself rather than of the game's own limits, which may
    // still be those of the area before.
    let player_level = armory
        .fight_levels(install, Some(area_id))
        .at(game.player_level);

    const MAX_PER_FRAME: usize = 16;
    const BUDGET: std::time::Duration = std::time::Duration::from_millis(4);
    let started = std::time::Instant::now();
    let mut processed = 0usize;
    // One turn for each: those whose fight is still being read go back in.
    let mut turns = pending.queue.len();
    // Those armed in this frame, whose `Body` cannot be read yet.
    let mut armed_now: std::collections::HashMap<Entity, EntityId> = Default::default();

    while turns > 0
        && processed < MAX_PER_FRAME
        && started.elapsed() < BUDGET
        && let Some((entity, spawner)) = pending.queue.pop()
    {
        turns -= 1;
        if forget_despawned(&mut commands, pending, entity, &spawner.fqn) {
            continue;
        }
        let body = bodies.get(entity).ok().map(|body| body.0);
        if let Some(id) = armed_now.get(&entity).copied().or(body)
            && keep_armed(
                &mut game,
                pending,
                &armory.factions,
                empire_player,
                entity,
                id,
            )
        {
            info!("foes: {} has a unit already", spawner.fqn);
            continue;
        }
        if ledger.is_held(entity) {
            // Those on their way back keep their places.
            let coming: Vec<EntityId> = ledger.refilling().collect();
            let living = |group: u32| {
                let refilling = coming.iter().filter_map(|id| game.world.unit(*id));
                game.world
                    .units
                    .iter()
                    .chain(&game.phased_units)
                    .filter(|u| u.alive())
                    .chain(refilling)
                    .filter(|u| u.brain.as_ref().and_then(|b| b.aggro_group) == Some(group))
                    .count()
            };
            let Some(was_visible) = ledger.release(entity, game.world.now, living) else {
                // Something else may have shown it again.
                if shown.get(entity).is_ok_and(|v| *v != Visibility::Hidden) {
                    commands.entity(entity).try_insert(Visibility::Hidden);
                }
                pending.queue.insert(0, (entity, spawner));
                continue;
            };
            if was_visible {
                commands.entity(entity).try_insert(Visibility::Inherited);
            }
        }
        processed += 1;
        if let Ok(record) = swtor_combat_data::encounter::posted_record(&source, &spawner) {
            // Every placed NPC's nameplate colour, fighter or not.
            let attitude = record_attitude(&armory, install, &record, empire_player);
            game.npc_attitudes.insert(spawner.fqn.clone(), attitude);
            let cache_key = area_enemy_cache_key(&record, empire_player, area_id, player_level);
            let mut known = armory
                .area_enemies
                .lock()
                .ok()
                .and_then(|map| map.get(&cache_key).cloned());
            if known.is_none()
                && let Some(task) = reading.get_mut(&cache_key)
            {
                let Some(spec) = bevy::tasks::futures::check_ready(task) else {
                    pending.queue.insert(0, (entity, spawner));
                    continue;
                };
                reading.remove(&cache_key);
                keep_enemy_spec(
                    &armory,
                    cache_key.clone(),
                    &spec,
                    install,
                    &source,
                    banks.as_deref(),
                    &mut sounds,
                    &mut commands,
                );
                known = Some(spec);
            }
            // An NPC a mission's task has the player defeat is a foe, even
            // one whose faction is friendly: Dark Temptations' pilgrims
            // turn on the player once their step shows the ambush. Phasing
            // keeps it out of the fight until then.
            let forced = pending.forced.contains(&entity);
            let faction_override = pending.faction_overrides.get(&entity).copied();
            let is_mission_foe =
                mission_foe(&mut index, &game.world.quests, &spawner, Some(&record));
            let npc_fields = armory.catalog.fields_by_name(install, &record).ok();
            let npc_proto = npc_fields
                .as_ref()
                .map(fmt_swtor::gom::known::Npc::from_fields);
            let own_faction =
                faction_override.or_else(|| npc_proto.as_ref().and_then(|n| n.faction));
            let effective_faction = if forced || is_mission_foe {
                mission_foe_faction(&armory.factions, own_faction, empire_player)
            } else {
                own_faction
            };
            let has_combat_reason = faction_override.is_some()
                || effective_faction.is_some_and(|fid| {
                    has_opposing_spawner_within_45m(
                        &armory,
                        install,
                        fid,
                        spawner.position,
                        &pending.queue,
                        pending_npcs
                            .as_deref()
                            .map_or(&[][..], |npcs| npcs.pending.as_slice()),
                        &game,
                        &mut spawner_factions_cache,
                    )
                })
                || spawner_has_combat_hydra(
                    install,
                    &armory.catalog,
                    &spawner,
                    &record,
                    &mut combat_hydra_cache,
                );
            let script = swtor_world::catalog::spawner_script_from(&source, &spawner);
            let own = script.filter(|_| viewer_area::hydra_runner::owners::RUN_SCRIPTS);
            let stages =
                script.filter(|id| crate::staged_show::is_show(install, &armory.catalog, *id));
            // Whom a mission has the player defeat stays peaceful until then.
            let names = [
                spawner.fqn.clone(),
                spawner
                    .encounter
                    .as_ref()
                    .map_or_else(String::new, |e| e.fqn.clone()),
                record.clone(),
            ];
            let mission_target = index.missions().is_some_and(|missions| {
                names
                    .iter()
                    .any(|n| !n.is_empty() && !missions.kills(n).is_empty())
            });
            // A character of a staged scene needs a body in the fight, because
            // the scene's shots and parries go from body to body.
            let fights = attitude.0
                || forced
                || is_mission_foe
                || has_combat_reason
                || (stages.is_some() && !mission_target);
            // A character that is never to be seen would be an enemy that the
            // player cannot find. It fights only if a mission, a script or a
            // staged scene asks for it, or if it has a combat script of its own.
            // Some attacks of bosses come from such a helper.
            let asked_for =
                forced || is_mission_foe || faction_override.is_some() || stages.is_some();
            let fights = fights
                && (asked_for
                    || !is_never_seen(&armory, install, &record)
                    || spawner_has_combat_hydra(
                        install,
                        &armory.catalog,
                        &spawner,
                        &record,
                        &mut combat_hydra_cache,
                    ));
            if fights && known.is_none() {
                let reader = armory.enemy_reader(install.clone());
                let (record, key) = (record.clone(), cache_key.clone());
                let story_level = key.2;
                if tor_vfs::priority::playing() {
                    // Reading a new kind of enemy takes 50 to 150 ms, so it
                    // is done beside the frame, two kinds at a time.
                    // A finished one may stay unclaimed after the player
                    // left its area, and must not hold the others up.
                    if reading.values().filter(|t| !t.is_finished()).count() < 2 {
                        let task = bevy::tasks::AsyncComputeTaskPool::get().spawn(async move {
                            tor_vfs::priority::background();
                            reader.read(&record, story_level)
                        });
                        reading.insert(key, task);
                    }
                    pending.queue.insert(0, (entity, spawner));
                    continue;
                }
                let spec = reader.read(&record, story_level);
                keep_enemy_spec(
                    &armory,
                    key,
                    &spec,
                    install,
                    &source,
                    banks.as_deref(),
                    &mut sounds,
                    &mut commands,
                );
                known = Some(spec);
            }
            let post_key = viewer_area::area_stream::spawner_look_key(&spawner);
            let post = fights.then(|| ledger.record(&source, &spawner));
            // A foe a mission turns on the player is there already, and the
            // further ones of a spawner follow the first.
            if let Some(delay) = post
                .as_ref()
                .and_then(|p| p.spawn_delay)
                .and_then(|t| t.millis())
                .filter(|ms| *ms > 0)
                && !forced
                && !ledger.is_copy(&post_key)
                && !ledger.delay_served(entity)
            {
                let until = game.world.now + delay;
                // One made this frame cannot be read yet, and counts as shown.
                let was_visible = shown.get(entity).map_or(true, |v| *v != Visibility::Hidden);
                ledger.hold(entity, Hold::Delay { until }, was_visible);
                commands.entity(entity).try_insert(Visibility::Hidden);
                pending.queue.insert(0, (entity, spawner));
                continue;
            }
            pending.forced.remove(&entity);
            pending.faction_overrides.remove(&entity);
            let spec = known.flatten().filter(|_| fights);
            // A target only by its NPC record, or one whose task hasn't come up:
            // peaceful (talkable) until it does.
            if !fights && mission_target {
                pending.dormant.push((entity, spawner.clone(), names));
            }
            if spec.is_none() {
                keep_script(install, &armory.catalog, &spawner, own, None, false);
            }
            if spec.is_some() && !attitude.0 {
                info!("foes: {} fights as a combatant", spawner.fqn);
            }
            if let Some(spec) = spec {
                let is_hostile = effective_faction
                    .is_some_and(|f| armory.factions.is_hostile_to(f, empire_player))
                    || forced
                    || is_mission_foe;
                let post = post.unwrap_or_default();
                // A spawner can name an aggro package of its own, in place of
                // its NPC's (inferred from the field's name).
                let (aggro_cm, friend_aggro_cm) = match (&post.aggro_package, &npc_proto) {
                    (Some(package), Some(npc)) => {
                        let mut npc = npc.clone();
                        npc.aggro_package = Some(package.clone());
                        area_enemy_aggro_and_friend_cm(&npc)
                    }
                    _ => (spec.aggro_cm, spec.friend_aggro_cm),
                };
                let g = &mut *game;
                g.npc_attitudes.insert(
                    spawner.fqn.clone(),
                    (is_hostile, is_hostile && aggro_cm > 0),
                );
                add_kit(&mut g.world, &spec.fight.kit);
                let id = openhero_state::free_id(&g.world);
                let at = Vec3::from(spawner.position);
                let sim_at = viewer::from_bevy(at).map(|x| x.round() as i32);
                let mut unit = sim::Unit::new(id, spec.fight.max_hp, sim_at, is_hostile);
                unit.faction_id = effective_faction;
                unit.alignment = if is_hostile {
                    sim::Alignment::Mob
                } else {
                    sim::Alignment::FriendlyPop
                };
                unit.level = spec.fight.level;
                // Where the drawn body looks (its own +z, turned to the
                // spawner's forward); the sim's facing is 0 along its +y,
                // which is Bevy's -z.
                let ahead = viewer::model::npc_spawn_rotation(spawner.rotation) * Vec3::Z;
                unit.facing_deg =
                    (ahead.x.atan2(-ahead.z).to_degrees().round() as i32).rem_euclid(360);
                unit.own_damage = own_damage(&spec.fight.kit);
                unit.dual_wielding = spec.dual_wielding;
                unit.blade = spec.blade;
                unit.body_radius = spec.body_radius;
                unit.stats = sim::resolve::Stats::for_npc(
                    spec.fight.toughness.max(0) as u8,
                    spec.fight.armour,
                );
                unit.speed = sim::ai::NPC_RUN_SPEED;
                let aggro_group = pending.group_for(spawner.encounter_instance);
                let mut brain = sim::ai::Brain::swtor(
                    sim_at,
                    spec.fight.kit.bar.clone(),
                    spec.reach_cm,
                    aggro_cm,
                    aggro_group,
                );
                brain.friend_aggro = friend_aggro_cm;
                brain.non_lethal_floor_pct = effective_faction
                    .and_then(|f| armory.factions.packages.get(&f))
                    .and_then(|pkg| {
                        (!pkg.deal_real_damage_to_npcs
                            || pkg.name.ends_with("_staged")
                            || pkg.name.ends_with("_nokill"))
                        .then_some(35)
                    });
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
                    .and_then(|ap| swtor_story::patrols::match_spawner_patrol(&ap.0, &spawner))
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
                        fmt_swtor::gom::known::PathSpeed::Fast => sim::ai::PATROL_RUN_SPEED,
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
                        .remove::<viewer_area::area_stream::NpcPatrol>();
                }
                // Turned on the player by its task (the conversation that
                // came before is over): it fights at once.
                if forced {
                    brain.pull_delay_ms = 0;
                    brain.add_threat(crate::PLAYER, 1);
                    info!("foes: {} turns on the player", spawner.fqn);
                }
                // Without an encounter there is nothing that says it respawns.
                let mut encounter = EncounterFacts::default();
                if let Some(enc) = &spawner.encounter {
                    encounter = cached_encounter(&armory, install, &enc.fqn);
                    if let Some(delay_ms) = encounter.pull_delay_ms {
                        brain.pull_delay_ms = delay_ms;
                    }
                }
                let respawns = encounter.world_mob;
                // Every spawner serves the one player there is.
                let values = post.for_group(1);
                let mut extra = values.first_wave() - 1;
                if let (Some(group), Some(cap)) = (aggro_group, encounter.max_alive)
                    && cap > 0
                {
                    // Those of a group that is still out of sight count too.
                    // Without a refill the one left out is switched off for
                    // good by the group's own name, which must not happen to a
                    // group that is yet to come.
                    let holds = encounter.refill_ms.is_some() && !respawns;
                    let hidden = g.phased_units.iter().filter(|_| holds);
                    let living = g
                        .world
                        .units
                        .iter()
                        .chain(hidden)
                        .filter(|u| {
                            u.alive() && u.brain.as_ref().and_then(|b| b.aggro_group) == Some(group)
                        })
                        .count();
                    extra = extra.min((cap as usize).saturating_sub(living + 1) as u32);
                    if living >= cap as usize {
                        // A standing world encounter's own foes come back to
                        // their places, so nobody waits for one.
                        if let Some(refill_ms) = encounter.refill_ms.filter(|_| !respawns) {
                            let hold = Hold::Full {
                                group,
                                cap: cap as usize,
                                refill_ms,
                            };
                            // One made this frame cannot be read yet, and counts as shown.
                            let was_visible =
                                shown.get(entity).map_or(true, |v| *v != Visibility::Hidden);
                            ledger.hold(entity, hold, was_visible);
                            commands.entity(entity).try_insert(Visibility::Hidden);
                            if forced {
                                pending.forced.insert(entity);
                            }
                            if let Some(faction) = faction_override {
                                pending.faction_overrides.insert(entity, faction);
                            }
                            pending.queue.insert(0, (entity, spawner));
                            continue;
                        }
                        // The override goes by the record's name, which the
                        // further ones of a spawner share with the first.
                        if !ledger.is_copy(&post_key)
                            && let Some(ps) = phase_state.as_deref_mut()
                        {
                            ps.set_hydra_active(spawner.fqn.clone(), false, None);
                        }
                        // It does not come, so it does not count as sent.
                        ledger.refused(&post_key);
                        commands.entity(entity).try_insert(Visibility::Hidden);
                        continue;
                    }
                }
                let phase_visible = phase_state.as_deref().is_none_or(|ps| {
                    let missions_phase = index.missions().and_then(|m| {
                        let spn = m.phase(&spawner.fqn, &g.world.quests);
                        let enc = spawner
                            .encounter
                            .as_ref()
                            .and_then(|e| m.phase(&e.fqn, &g.world.quests));
                        match (spn, enc) {
                            (Some(false), _) | (_, Some(false)) => Some(false),
                            (Some(true), _) | (_, Some(true)) => Some(true),
                            _ => None,
                        }
                    });
                    let is_event = swtor_world::spawners::is_event_content(&spawner.fqn)
                        || spawner
                            .encounter
                            .as_ref()
                            .is_some_and(|e| swtor_world::spawners::is_event_content(&e.fqn));
                    let input = swtor_story::phases::VisibilityInput {
                        area_id,
                        record: &spawner.fqn,
                        is_companion_spawner: spawner.fqn.contains(".companion."),
                        is_event_content: is_event,
                        missions_phase,
                        default_visible: true,
                        place: Some(area_stream::move_points::NpcPlace::of(&spawner).0),
                        ..Default::default()
                    };
                    let rules = viewer_area::area_stream::cached_phase_rules();
                    swtor_story::phases::resolve_visibility(&input, &ps.0, rules).visible
                });
                unit.brain = Some(brain);
                unit.passives = spec.fight.kit.passives.as_slice().into();
                unit.knockback_immune = spec.extra.npc.knockback_immune;
                unit.combat_end_ability = spec.combat_end;
                if phase_visible {
                    g.world.units.push(unit);
                } else {
                    g.phased_units.push(unit);
                }
                walk.foes.insert(
                    id,
                    FoeWalk {
                        motion: first_motion(&spec.extra, bevy_to_area(at)),
                        moving: false,
                        active: phase_visible,
                        ..Default::default()
                    },
                );
                g.foe_records.insert(id, record.clone());
                g.foe_names.insert(id, foe_label(&record));
                g.foe_levels.insert(id, spec.fight.level);
                g.foe_toughness.insert(id, spec.fight.toughness);
                // Effects gate on the rank (`IfToughness`); Champions and
                // Bosses carry Boss Immunity.
                let unit_mut = if phase_visible {
                    g.world.units.iter_mut().find(|u| u.id == id)
                } else {
                    g.phased_units.iter_mut().find(|u| u.id == id)
                };
                if let Some(u) = unit_mut {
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
                let rules = PostRules::new(values, encounter.refill_ms);
                let first = ledger.arm(id, &post_key, rules, extra + 1);
                ledger.place(id, spawner.position, stages);
                let scene = stages.is_some();
                keep_script(install, &armory.catalog, &spawner, own, Some(id), scene);
                // A full encounter has no room for more. Without a limit or a
                // world encounter, more would come after everyone was defeated.
                if first && extra + 1 == values.first_wave() && (values.limit.is_some() || respawns)
                {
                    ledger.top_up(&post_key, &spawner, values, g.world.now);
                }
                if first && let Some(npcs) = pending_npcs.as_deref_mut() {
                    // The streamer dresses the further ones like any other
                    // NPC, and they come back here to be armed.
                    for copy in spawner.ring(extra) {
                        let key = viewer_area::area_stream::spawner_look_key(&copy);
                        ledger.add_copy(key, &post_key);
                        npcs.pending.push(copy);
                    }
                }
                let colour = Color::srgb(0.25, 0.45, 0.85);
                let paint = materials.add(StandardMaterial {
                    base_color: colour,
                    ..default()
                });
                if phase_visible {
                    commands
                        .entity(entity)
                        .try_insert((Body(id), viewer_bodies::Tint(paint, colour)));
                } else {
                    commands.entity(entity).try_insert((
                        Body(id),
                        viewer_bodies::Tint(paint, colour),
                        Visibility::Hidden,
                    ));
                }
                armed_now.insert(entity, id);
                pending.armed_count += 1;
            }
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

/// Keeps the script `script` that the spawner gives its character, so that the
/// character runs it. `unit` is the character's unit when it can fight, and
/// `stages` tells whether the unit's staged scenes play.
pub(crate) fn keep_script(
    install: &tor_vfs::Install,
    catalog: &swtor_world::catalog::PrototypeCatalog,
    spawner: &viewer::model::Spawner,
    script: Option<u64>,
    unit: Option<EntityId>,
    stages: bool,
) {
    use viewer_area::hydra_runner::owners;
    let Some(id) = script else {
        return;
    };
    let name = catalog.name_by_id(install, id).or_else(|| {
        let read = catalog.fields_and_name_by_id(install, id);
        read.ok().map(|(name, _)| name)
    });
    let Some(script) = name.filter(|name| name.starts_with("hyd.")) else {
        return;
    };
    owners::register(owners::Owner {
        record: spawner.fqn.clone(),
        place: area_stream::move_points::NpcPlace::of(spawner).0,
        script,
        unit,
        stages,
    });
}

/// The faction a mission's target fights the player under. The sim asks the
/// faction table who is an enemy, so a target whose own faction is friendly
/// could neither attack the player nor be attacked. Such a target joins the
/// game's plain `hostile1` faction (inferred: the game's encounter scripts
/// change the faction on its server).
fn mission_foe_faction(
    factions: &fmt_swtor::gom::known::FactionTable,
    own: Option<i64>,
    empire_player: bool,
) -> Option<i64> {
    match own {
        Some(f) if factions.is_hostile_to(f, empire_player) => own,
        // No faction at all: the unit's own hostile mark decides.
        None => None,
        Some(_) => factions.by_name("hostile1").map(|p| p.id),
    }
}

/// Takes an NPC off the list when its body was despawned while it waited there.
/// A unit made for it would fight on without anything to see. A body that was
/// made in this frame is not spawned yet, but it counts as there.
fn forget_despawned(
    commands: &mut Commands,
    pending: &mut PendingAreaEnemies,
    entity: Entity,
    spawner: &str,
) -> bool {
    if commands.get_entity(entity).is_ok() {
        return false;
    }
    pending.forced.remove(&entity);
    pending.faction_overrides.remove(&entity);
    warn!("foes: the body of {spawner} is gone, so it does not join the fight");
    true
}

/// Whether the appearance of the character `record` is meant to be invisible.
/// The game uses such characters as helpers, for example as the target of a
/// boss's beam.
fn is_never_seen(armory: &Armory, install: &tor_vfs::Install, record: &str) -> bool {
    let appearance = armory.catalog.npp_fields_for_npc(install, record);
    appearance.is_some_and(|fields| marks_never_seen(&fields))
}

fn marks_never_seen(appearance: &fmt_swtor::gom::fields::Fields) -> bool {
    appearance.fields.iter().any(|field| {
        field.id == swtor_world::catalog::NPP_IS_INVISIBLE_APPEARANCE
            && field.value == fmt_swtor::gom::fields::Value::Bool(true)
    })
}

/// Looks at an NPC in the queue whose body belongs to the unit `id`. If that
/// unit exists, it gets the side that was asked for and this returns true. A
/// second unit would take the body over, and the first would fight on unseen.
fn keep_armed(
    g: &mut Game,
    pending: &mut PendingAreaEnemies,
    factions: &fmt_swtor::gom::known::FactionTable,
    empire_player: bool,
    entity: Entity,
    id: EntityId,
) -> bool {
    let Some(unit) = g
        .world
        .units
        .iter_mut()
        .chain(&mut g.phased_units)
        .find(|u| u.id == id)
    else {
        return false;
    };
    let forced = pending.forced.remove(&entity);
    let faction = pending.faction_overrides.remove(&entity);
    if forced {
        let own = faction.or(unit.faction_id);
        turn_on_player(unit, mission_foe_faction(factions, own, empire_player));
        if let Some((spawner, _)) = g.foe_spawners.get(&id) {
            g.npc_attitudes.insert(spawner.clone(), (true, true));
        }
    } else if let Some(faction) = faction {
        let hostile = factions.is_hostile_to(faction, empire_player);
        crate::script_requests::change_side(g, id, hostile, Some(faction));
    }
    true
}

/// Turns an armed but peaceful unit on the player, once a mission's step has
/// the player defeat it.
fn turn_on_player(unit: &mut sim::Unit, faction: Option<i64>) {
    unit.faction_id = faction;
    unit.hostile = true;
    unit.alignment = sim::Alignment::Mob;
    if let Some(brain) = &mut unit.brain {
        brain.pull_delay_ms = 0;
        brain.add_threat(crate::PLAYER, 1);
    }
}

/// Arms the peaceful mission targets ([`PendingAreaEnemies::dormant`])
/// whose task has come up: the game's encounter scripts turn them on the
/// player when the step that has them defeated starts (Callef once his
/// conversation moves "Attack of the Flesh Raiders" to "Defeat Callef").
/// Looked at again whenever the log changes.
pub fn wake_mission_targets(
    mut game: ResMut<Game>,
    armory: Option<Res<Armory>>,
    mut pending: Option<ResMut<PendingAreaEnemies>>,
    mut index: ResMut<crate::QuestIndex>,
    mut last: Local<Option<(sim::quests::Log, usize, usize)>>,
) {
    let (Some(pending), Some(armory)) = (pending.as_deref_mut(), armory) else {
        return;
    };
    if game.talk.is_some()
        || last.as_ref().is_some_and(|(l, n, f)| {
            *l == game.world.quests && *n == pending.dormant.len() && *f == game.foe_spawners.len()
        })
    {
        return;
    }
    let Some(missions) = index.loaded() else {
        return;
    };
    // The ones already armed as peaceful, because an enemy of theirs stood
    // near: they turn where they stand.
    let empire_player = game.world.factions.empire_player;
    let turned: Vec<(play::EntityId, String)> = {
        let g = &*game;
        g.world
            .units
            .iter()
            .chain(&g.phased_units)
            .filter(|u| u.brain.is_some() && !u.hostile && u.alive())
            .filter_map(|u| {
                let (spawner, encounter) = g.foe_spawners.get(&u.id)?;
                let record = g.foe_records.get(&u.id);
                [Some(spawner), encounter.as_ref(), record]
                    .into_iter()
                    .flatten()
                    .any(|n| missions.current_kill_target(&g.world.quests, n))
                    .then(|| (u.id, spawner.clone()))
            })
            .collect()
    };
    for (id, spawner) in turned {
        info!("foes: {spawner} turns on the player");
        game.npc_attitudes.insert(spawner, (true, true));
        let g = &mut *game;
        if let Some(u) = g
            .world
            .units
            .iter_mut()
            .chain(&mut g.phased_units)
            .find(|u| u.id == id)
        {
            let faction = mission_foe_faction(&armory.factions, u.faction_id, empire_player);
            turn_on_player(u, faction);
        }
    }
    let log = &game.world.quests;
    let (wake, keep): (Vec<_>, Vec<_>) = std::mem::take(&mut pending.dormant)
        .into_iter()
        .partition(|(_, _, names)| {
            names
                .iter()
                .any(|n| !n.is_empty() && missions.current_kill_target(log, n))
        });
    pending.dormant = keep;
    *last = Some((
        game.world.quests.clone(),
        pending.dormant.len(),
        game.foe_spawners.len(),
    ));
    for (entity, spawner, _) in wake {
        info!("foes: {} is now a mission's target", spawner.fqn);
        pending.forced.insert(entity);
        pending.queue.push((entity, spawner));
    }
}

/// Whether an active mission's current kill step names this spawner, its
/// encounter, or its NPC record.
fn mission_foe(
    index: &mut crate::QuestIndex,
    log: &sim::quests::Log,
    spawner: &viewer::model::Spawner,
    npc_fqn: Option<&str>,
) -> bool {
    let Some(missions) = index.missions() else {
        return false;
    };
    missions.current_kill_target(log, &spawner.fqn)
        || spawner
            .encounter
            .as_ref()
            .is_some_and(|e| missions.current_kill_target(log, &e.fqn))
        || npc_fqn.is_some_and(|n| missions.current_kill_target(log, n))
}

fn populate_world_factions(
    world: &mut sim::World,
    factions: &fmt_swtor::gom::known::FactionTable,
    empire_player: bool,
) {
    if !world.factions.entries.is_empty() && world.factions.empire_player == empire_player {
        return;
    }
    let mut matrix = sim::factions::FactionMatrix::new(empire_player);
    for (&id, pkg) in &factions.packages {
        matrix.insert(
            id,
            sim::factions::FactionEntry {
                republic_hostile: pkg.republic_attitude
                    == Some(fmt_swtor::gom::known::FactionAttitude::Hostile),
                empire_hostile: pkg.empire_attitude
                    == Some(fmt_swtor::gom::known::FactionAttitude::Hostile),
                deal_real_damage_to_npcs: pkg.deal_real_damage_to_npcs,
                opposing_factions: pkg.opposing_factions.iter().copied().collect(),
                defended_factions: pkg.defended_factions.iter().copied().collect(),
            },
        );
    }
    world.factions = matrix;
}

fn has_opposing_spawner_within_45m(
    armory: &Armory,
    install: &tor_vfs::Install,
    faction_id: i64,
    pos: [f32; 3],
    queue: &[(Entity, viewer::model::Spawner)],
    streaming: &[viewer::model::Spawner],
    game: &Game,
    spawner_factions_cache: &mut std::collections::HashMap<String, Option<i64>>,
) -> bool {
    let Some(pkg) = armory.factions.packages.get(&faction_id) else {
        return false;
    };
    if pkg.opposing_factions.is_empty() && pkg.defended_factions.is_empty() {
        return false;
    }
    let opposes = |other_fid: i64| -> bool {
        pkg.opposing_factions.contains(&other_fid)
            || armory
                .factions
                .packages
                .get(&other_fid)
                .is_some_and(|opkg| opkg.opposing_factions.contains(&faction_id))
    };
    let pos_v = Vec3::from(pos);
    let max_dist_sq = 45.0_f32 * 45.0_f32;
    if game.world.units.iter().any(|u| {
        u.alive()
            && u.faction_id.is_some_and(opposes)
            && viewer::to_bevy(u.position).distance_squared(pos_v) <= max_dist_sq
    }) {
        return true;
    }
    let source = swtor_world::catalog::InstallSource {
        catalog: &armory.catalog,
        install,
    };
    // Those who are not shown yet count too, or the first of two sides to be
    // shown would never fight.
    queue
        .iter()
        .map(|(_, other)| other)
        .chain(streaming)
        .any(|other| {
            if other.kind != viewer::model::SpawnerKind::Creature
                || Vec3::from(other.position).distance_squared(pos_v) > max_dist_sq
            {
                return false;
            }
            let other_faction = *spawner_factions_cache
                .entry(match &other.encounter {
                    Some(e) => format!("{}|{}", e.fqn, e.slot),
                    None => other.fqn.clone(),
                })
                .or_insert_with(|| {
                    let rec = swtor_combat_data::encounter::posted_record(&source, other).ok()?;
                    let fields = armory.catalog.fields_by_name(install, &rec).ok()?;
                    fmt_swtor::gom::known::Npc::from_fields(&fields).faction
                });
            other_faction.is_some_and(opposes)
        })
}

fn spawner_has_combat_hydra(
    install: &tor_vfs::Install,
    catalog: &swtor_world::catalog::PrototypeCatalog,
    spawner: &viewer::model::Spawner,
    npc_record: &str,
    combat_hydra_cache: &mut std::collections::HashMap<String, bool>,
) -> bool {
    if let Some(&cached) = combat_hydra_cache.get(&spawner.fqn) {
        return cached;
    }
    const SPN_HYDRA: u64 = 0x4000_000a_4fa1_4a23;
    const NPC_HYDRA: u64 = 0x4000_000a_4fa1_4a24;
    const ENC_HYDRA: u64 = 0x4000_000a_4fa1_4a26;
    let check_script = |record: &str, field_id: u64| -> bool {
        let Ok(fields) = catalog.fields_by_name(install, record) else {
            return false;
        };
        let Some(script_id) = fields.fields.iter().find_map(|f| {
            (f.id == field_id)
                .then_some(match f.value {
                    fmt_swtor::gom::fields::Value::Ref(id) => Some(id),
                    _ => None,
                })
                .flatten()
        }) else {
            return false;
        };
        let Some(script_name) = catalog.name_by_id(install, script_id) else {
            return false;
        };
        let Some(script) = viewer_area::hydra_runner::script_named(install, catalog, &script_name)
        else {
            return false;
        };
        let is_combat_action = |a: &swtor_story::hydra::Action| {
            let name = a.name.trim();
            name.eq_ignore_ascii_case("Set Target")
                || name.eq_ignore_ascii_case("Use Ability")
                || name.eq_ignore_ascii_case("Execute Ability")
                || name.eq_ignore_ascii_case("Set Faction")
        };
        script.events.iter().any(|ev| {
            ev.actions.iter().any(is_combat_action)
                || ev
                    .groups
                    .iter()
                    .any(|g| g.actions.iter().any(is_combat_action))
        })
    };
    let result = check_script(&spawner.fqn, SPN_HYDRA)
        || check_script(npc_record, NPC_HYDRA)
        || spawner
            .encounter
            .as_ref()
            .is_some_and(|e| check_script(&e.fqn, ENC_HYDRA));
    combat_hydra_cache.insert(spawner.fqn.clone(), result);
    result
}

/// An enemy kind's fight data being read beside the frame.
type EnemySpecTask = bevy::tasks::Task<Option<std::sync::Arc<AreaEnemySpec>>>;

/// Keeps an enemy kind's fight data for the next one of its kind, and has its
/// abilities' sounds read.
#[allow(clippy::too_many_arguments)]
fn keep_enemy_spec(
    armory: &Armory,
    key: EnemyKey,
    spec: &Option<std::sync::Arc<AreaEnemySpec>>,
    install: &std::sync::Arc<tor_vfs::Install>,
    source: &swtor_world::catalog::InstallSource,
    banks: Option<&viewer_music::sfx::SfxBanks>,
    sounds: &mut viewer_music::sfx::AbilitySounds,
    commands: &mut Commands,
) {
    if let (Some(banks), Some(spec)) = (banks, spec) {
        load_kit_sounds(commands, install, source, &banks.0, sounds, &spec.fight.kit);
    }
    if let Ok(mut map) = armory.area_enemies.lock() {
        map.insert(key, spec.clone());
    }
}

#[cfg(test)]
impl Armory {
    /// An armory that knows the game's records and nothing about a fight.
    pub fn for_scenes(catalog: std::sync::Arc<swtor_world::catalog::PrototypeCatalog>) -> Self {
        Self {
            player: Default::default(),
            foes: Default::default(),
            practice: Default::default(),
            tables: Default::default(),
            keys: Default::default(),
            actions: None,
            catalog,
            factions: Default::default(),
            area_enemies: Default::default(),
            encounter_delays: Default::default(),
            encounter_music: Default::default(),
            attitudes: Default::default(),
            fight_levels: Default::default(),
            area: Default::default(),
        }
    }
}

impl Armory {
    /// What reads an enemy kind's fight data, for a thread of its own.
    fn enemy_reader(&self, install: std::sync::Arc<tor_vfs::Install>) -> EnemyReader {
        EnemyReader {
            install,
            catalog: self.catalog.clone(),
            tables: self.tables.clone(),
            keys: self.keys.clone(),
            actions: self.actions.clone(),
            practice: self.practice.clone(),
        }
    }
}

/// The part of the [`Armory`] that reads an enemy kind's fight data.
struct EnemyReader {
    install: std::sync::Arc<tor_vfs::Install>,
    catalog: std::sync::Arc<swtor_world::catalog::PrototypeCatalog>,
    tables: std::sync::Arc<swtor_combat_data::combat::Tables>,
    keys: std::sync::Arc<swtor_combat_data::combat::Keys>,
    actions: Option<std::sync::Arc<fmt_swtor::aam::ActionTable>>,
    practice: std::sync::Arc<swtor_combat_data::arsenal::Practice>,
}

impl EnemyReader {
    /// Reads the enemy kind `record`. `story_level` is the level the player
    /// fights at in a story mode flashpoint, and `None` anywhere else.
    fn read(&self, record: &str, story_level: Option<u8>) -> Option<std::sync::Arc<AreaEnemySpec>> {
        let (install, armory) = (&self.install, self);
        let source = &swtor_world::catalog::InstallSource {
            catalog: &self.catalog,
            install,
        };
        let fields = armory.catalog.fields_by_name(install, record).ok()?;
        let npc = fmt_swtor::gom::known::Npc::from_fields(&fields);
        debug!("foes: {record} fights");
        let (tables, keys, practice) = (&armory.tables, &armory.keys, &armory.practice);
        let mut fight = match story_level {
            Some(level) => swtor_combat_data::arsenal::npc_fight_in_story(
                source, tables, keys, &fields, practice, level,
            ),
            None => swtor_combat_data::arsenal::npc_fight(source, tables, keys, &fields, practice),
        };
        let extra = read_foe_extra(source, record);
        let combat_end =
            add_combat_end_ability(&extra, source, &armory.tables, &armory.keys, &mut fight);
        let weapons =
            viewer::appearance::weapon_meshes_for_record(install, &armory.catalog, &fields, "bmf");
        if fight.kit.bar.is_empty() {
            let is_ranged = weapons.melee.is_none() && weapons.ranged.is_some();
            let (abl_name, reach) = if is_ranged {
                ("abl.fallback.blaster_shot", 3_000)
            } else {
                ("abl.fallback.melee", 400)
            };
            let abl_id = play::rotation::ability(abl_name);
            let dmg = (fight.max_hp / 10).max(100);
            let mut def = sim::AbilityDef::instant(abl_id, dmg, reach);
            def.cooldown = 1_500;
            fight.kit.bar.push(abl_id);
            fight.kit.abilities.push((def, abl_name.to_string()));
        }
        register_aura_texts(install, &fight.kit.aura_texts);
        let english = swtor_combat_data::abilities::english_names(install, &fight.kit.name_refs);
        for (def, name) in &fight.kit.abilities {
            let label = english
                .get(&def.id)
                .cloned()
                .unwrap_or_else(|| swtor_combat_data::arsenal::display_name(name));
            remember_name(def.id, label);
        }
        if let Some(table) = &armory.actions {
            register_kit_clips(
                install,
                &armory.catalog,
                source,
                table,
                script_names(&fight.kit),
                script_weapon(&weapons),
                KitOwner::Other,
            );
        }
        let (aggro_cm, friend_aggro_cm) = area_enemy_aggro_and_friend_cm(&npc);
        let reach_cm = swtor_combat_data::arsenal::reach(&fight.kit);
        Some(std::sync::Arc::new(AreaEnemySpec {
            fight,
            aggro_cm,
            friend_aggro_cm,
            reach_cm,
            dual_wielding: weapons.dual_wielding(),
            blade: blade_of_meshes(&weapons),
            body_radius: body_radius_cm(source, &fields),
            extra,
            combat_end,
        }))
    }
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

/// What an encounter's record says about its members, read once.
fn cached_encounter(
    armory: &Armory,
    install: &tor_vfs::Install,
    encounter_fqn: &str,
) -> EncounterFacts {
    if let Ok(cache) = armory.encounter_delays.lock()
        && let Some(cached) = cache.get(encounter_fqn)
    {
        return *cached;
    }
    let fields = armory.catalog.fields_by_name(install, encounter_fqn).ok();
    let enc_opt = fields
        .as_ref()
        .map(fmt_swtor::gom::known::Encounter::from_fields);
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
    let refill_ms = fields
        .as_ref()
        .and_then(|f| fmt_swtor::gom::spawner::EncounterRefill::from_fields(f).refill_ms());
    let facts = enc_opt.map_or_else(EncounterFacts::default, |e| EncounterFacts {
        pull_delay_ms: e.pull_delay_ms(),
        world_mob: e.world_mob,
        max_alive: e.max_alive,
        refill_ms,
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
        Some(1) => Some("Play_voc_AttackNormal"),
        Some(2) => Some("Play_voc_AttackSuccess"),
        Some(3) => Some("Play_voc_Blinded"),
        Some(4) => Some("Play_voc_Burned"),
        Some(5) => Some("Play_voc_DeathShort"),
        Some(6) => Some("Play_voc_Electrocuted"),
        Some(7) => Some("Play_voc_Fear"),
        Some(8) => Some("Play_voc_ForceChoked"),
        Some(9) => Some("Play_voc_PainCritical"),
        Some(10) => Some("Play_voc_PainLight"),
        Some(11) => Some("Play_voc_PainNormal"),
        Some(12) => Some("Play_voc_Stun"),
        Some(13) => Some("Play_voc_TauntReaction"),
        Some(14) => Some("Play_voc_AttackAggro"),
        Some(15) => Some("Play_voc_DeathMedium"),
        Some(16) => Some("Play_voc_GroinKicked"),
        Some(17) => Some("Play_voc_NoticeClose"),
        Some(18) => Some("Play_voc_Bored"),
        Some(19) => Some("Play_voc_Cheer"),
        Some(20) => Some("Play_voc_Chuckle"),
        Some(21) => Some("Play_voc_Cough"),
        Some(22) => Some("Play_voc_Cry"),
        Some(23) => Some("Play_voc_Exclamation"),
        Some(24) => Some("Play_voc_Fidget"),
        Some(25) => Some("Play_voc_Grumble"),
        Some(26) => Some("Play_voc_LaughMedium"),
        Some(27) => Some("Play_voc_LaughShort"),
        Some(28) => Some("Play_voc_Murmur"),
        Some(29) => Some("Play_voc_Sneeze"),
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

pub fn ability_sound_events(
    install: &tor_vfs::Install,
    catalog: &swtor_world::catalog::PrototypeCatalog,
    source: &swtor_world::catalog::InstallSource,
    name: &str,
) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let Ok(fields) = catalog.fields_by_name(install, name) else {
        return out;
    };
    let ability =
        swtor_combat_data::abilities::Ability::from_record(name, &fields).with_effects(source);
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
        let on_target = start != swtor_combat_data::appearance_script::Start::Use;
        for fx in &parsed.effects {
            if swtor_world::sfx::is_sound_dummy(&fx.fx) {
                if let Some(dummy) = swtor_combat_data::fx::resolve_sound_dummy(
                    install, &fx.fx, on_target, &fx.params,
                ) {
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
pub fn own_damage(
    kit: &swtor_combat_data::arsenal::Kit,
) -> Vec<(play::AbilityId, swtor_prep::combat::Centi)> {
    kit.abilities
        .iter()
        .map(|(def, _)| (def.id, def.damage))
        .collect()
}

pub fn add_kit(world: &mut sim::World, kit: &swtor_combat_data::arsenal::Kit) {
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
            game_name(def.id).unwrap_or_else(|| swtor_combat_data::arsenal::display_name(name)),
        );
        if world.ability(def.id).is_none() {
            world.abilities.push(def.clone());
        }
    }
}

/// The advanced class a class's discipline belongs to, as its kit. Each
/// discipline key belongs to one of the class's two advanced classes.
pub fn kit_of(class: &str, discipline: &str) -> swtor_combat_data::arsenal::ClassKit {
    let advanced = input::options::disciplines_of(class)
        .iter()
        .find(|d| d.key == discipline)
        .map_or("", |d| d.advanced);
    swtor_combat_data::arsenal::advanced_kit(class, advanced)
}

/// Returns the player's armor proficiency weight constant for adaptive armor
/// rating calculation based on their active loadout and discipline.
pub fn player_armor_weight(loadout: usize, discipline: &str) -> i64 {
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
    let kit = swtor_combat_data::arsenal::advanced_kit(class, advanced);
    swtor_combat_data::arsenal::armor_weight(kit.advanced)
}

use fmt_swtor::gom::phase_modes::PhaseMode;
use swtor_combat_data::level_sync::{FightLevels, GearShift};
pub use swtor_combat_data::level_sync::{PlayerGear, WornPart};

/// What the player wears, as their items have it: a level shift is worked
/// out each time the sheet is set, so leaving the area gives everything
/// back. `None` until the inventory has been read once.
static PLAYER_GEAR: std::sync::Mutex<Option<PlayerGear>> = std::sync::Mutex::new(None);
/// The weapon the player's kit strikes with, set by [`arm_player`].
static PLAYER_WEAPON: std::sync::Mutex<Option<fmt_swtor::gom::known::WeaponDamage>> =
    std::sync::Mutex::new(None);
/// The player's ratings and sheet as last set by [`sync_player_gear`], for
/// the character sheet's Details window.
static PLAYER_SHEET: std::sync::Mutex<
    Option<(swtor_prep::stats::Ratings, swtor_prep::stats::Sheet)>,
> = std::sync::Mutex::new(None);

static EQUIPPED_MAINHAND_RECORD: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);

/// Records the currently equipped mainhand item record FQN so `player_kit`
/// reads weapon damage from the equipped item when available. Returns `true`
/// when the equipped mainhand record changed.
pub fn set_equipped_mainhand_record(record: Option<String>) -> bool {
    if let Ok(mut guard) = EQUIPPED_MAINHAND_RECORD.lock()
        && *guard != record
    {
        *guard = record;
        return true;
    }
    false
}

/// The player's ratings and sheet as last set by [`sync_player_gear`].
pub fn player_sheet() -> Option<(swtor_prep::stats::Ratings, swtor_prep::stats::Sheet)> {
    PLAYER_SHEET.lock().ok().and_then(|s| *s)
}

/// Updates `PLAYER`'s `sim::Unit.stats.armour` damage reduction in per mille from
/// the equipped gear's total armor rating and the player's level. This is
/// the fallback with no combat tables read; [`sync_player_gear`] sets the
/// whole sheet.
pub fn sync_player_armor(game: &mut Game, total_armor_rating: u32, level: u8) {
    if let Ok(mut gear) = PLAYER_GEAR.lock() {
        gear.get_or_insert_with(PlayerGear::default).armor_rating = total_armor_rating;
    }
    let reduction =
        sim::resolve::armour_reduction(i64::from(total_armor_rating), i64::from(level.max(1)));
    if let Some(me) = game.world.units.iter_mut().find(|u| u.id == PLAYER) {
        me.stats.armour = reduction;
        me.armour_rating = i64::from(total_armor_rating);
    }
}

/// Sets `PLAYER`'s combat numbers from what they wear at `level`: their
/// stats, maximum health and alacrity, through the game's own curves
/// (`swtor_combat_data::arsenal::player_sheet`). Health keeps its share of the
/// maximum, so putting on an Endurance piece does not heal or hurt. A
/// `level` other than the one the kit was armed for (`Game::kit_level`) is
/// level sync or a flashpoint's raised level, and shifts the gear too.
pub fn sync_player_gear(game: &mut Game, armory: &Armory, gear: PlayerGear, level: u8) {
    let shifted = GearShift::of(&armory.tables, game.kit_level, level)
        .map(|shift| gear.shifted(&armory.tables, shift));
    let worn = shifted.as_ref().unwrap_or(&gear);
    let mut ratings =
        swtor_combat_data::arsenal::player_ratings(level, worn.stats(), worn.armor_rating as f32);
    // The kit's weapon adds the Force or tech power its row in the weapon
    // table carries, unless a worn item names its own power.
    let worn_power = worn
        .stats()
        .any(|(stat, v)| matches!(stat, 158 | 161) && v > 0.0);
    if !worn_power && let Some(w) = PLAYER_WEAPON.lock().ok().and_then(|w| *w) {
        ratings.force_power += w.force_power.max(w.tech_power).max(0.0);
    }
    let sheet = swtor_combat_data::arsenal::player_sheet(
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
        me.armour_rating = ratings.armour.round() as i64;
    }
}

/// What the worn items `records` (game record names) give, as
/// [`PlayerGear`]: every stat each item carries, a shield generator's
/// shield chance and absorption by its kind and quality, and the worn
/// armour's total rating. `armor_weight` is the weight adaptive armour takes
/// on this character ([`player_armor_weight`]).
pub fn gear_of(
    armory: &Armory,
    install: &tor_vfs::Install,
    catalog: &swtor_world::catalog::PrototypeCatalog,
    records: &[String],
    armor_weight: i64,
    armor_rating: u32,
) -> PlayerGear {
    use fmt_swtor::gom::known;
    let mut parts = Vec::new();
    for record in records {
        let Ok(fields) = catalog.fields_by_name(install, record) else {
            continue;
        };
        let item_rec = known::ItemRecord::from_fields(&fields);
        let slot = item_rec
            .slot_types
            .iter()
            .copied()
            .find(|slot| known::ARMOR_SLOTS.contains(slot));
        let mut part = WornPart {
            grade: known::ItemGrade::from_fields(&fields),
            stats: swtor_combat_data::combat::item_stats(&fields),
            armour: item_rec.armor_spec.zip(slot).map(|(weight, slot)| {
                let adaptive = weight == known::ARMOR_ADAPTIVE;
                (if adaptive { armor_weight } else { weight }, slot)
            }),
        };
        for mod_id in item_rec.enhancement_defaults {
            if let Ok((_, mod_fields)) = catalog.fields_and_name_by_id(install, mod_id) {
                parts.push(WornPart {
                    grade: known::ItemGrade::from_fields(&mod_fields),
                    stats: swtor_combat_data::combat::item_stats(&mod_fields),
                    armour: None,
                });
            }
        }
        // A shield generator blocks by its kind and quality; a focus or a
        // generator does not.
        if let Some(tier) = known::shield_item(&fields)
            .and_then(|(spec, quality)| armory.tables.shield.for_off_hand(spec, quality))
        {
            part.stats.push((118, tier.melee_chance));
            part.stats.push((119, tier.melee_absorb));
        }
        parts.push(part);
    }
    PlayerGear {
        parts,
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

/// Whether the player's basic attack reaches past melee. A ranged character
/// aims where a melee one blocks.
pub fn ranged_basic(g: &Game) -> bool {
    g.world
        .ability(g.basic)
        .is_some_and(|d| d.range > sim::MELEE_REACH)
}

/// How a basic attack feels to aim, from the weapon it is made with. No
/// class's basic attack uses the shotgun: a Scoundrel fires the pistol.
pub fn weapon_feel(
    weapon: swtor_combat_data::arsenal::Weapon,
    basic: Option<&sim::AbilityDef>,
) -> play::weapon_feel::WeaponFeel {
    use play::weapon_feel::WeaponFeel;
    use sim::resolve::Attack;
    use swtor_combat_data::arsenal::Weapon;
    let Some(basic) = basic.filter(|d| d.range > sim::MELEE_REACH) else {
        return WeaponFeel::Melee;
    };
    if matches!(basic.attack, Attack::Force | Attack::Tech) {
        return WeaponFeel::Caster;
    }
    match weapon {
        Weapon::BlasterPistol | Weapon::DualBlasterPistols => WeaponFeel::Pistol,
        Weapon::BlasterRifle => WeaponFeel::Rifle,
        Weapon::SniperRifle => WeaponFeel::Sniper,
        Weapon::AssaultCannon => WeaponFeel::Cannon,
        // A Sage or a Sorcerer carries a lightsaber and attacks from afar.
        Weapon::Lightsaber | Weapon::DualLightsabers | Weapon::DoubleBladedLightsaber => {
            WeaponFeel::Caster
        }
    }
}

/// Tells the sim and the crosshair what the player fights with: whether the
/// basic attack is ranged, how it feels to aim, and whether the character can
/// use natural cover. It runs when a kit is put on and before every sim step,
/// so a new class, discipline or player unit counts at once.
pub fn sync_weapon_style(g: &mut Game) {
    let gameplay = &g.menu.gameplay;
    let class = kit_of(gameplay.loadout_key(), gameplay.discipline_key());
    let covers = matches!(gameplay.advanced_key(), "sniper" | "gunslinger");
    let ranged = ranged_basic(g);
    g.weapon_feel = weapon_feel(class.weapon, g.world.ability(g.basic));
    if let Some(me) = g.world.units.iter_mut().find(|u| u.id == PLAYER) {
        me.ranged_style = ranged;
        me.can_take_cover = covers;
        // A new class does not keep the other kind's stance.
        if ranged {
            me.blocking = false;
        } else {
            me.aiming = false;
        }
    }
}

/// Gives the player the kit for a class and discipline: its bar, basic
/// attack, health and resource, and a rotation that uses the bar's hardest
/// hitters first. `level` is the character's own level, or `None` for the
/// practice arena's; the area can have them fight at another one.
pub fn arm_player(
    g: &mut Game,
    armory: &Armory,
    install: &tor_vfs::Install,
    loadout: usize,
    discipline: &str,
    level: Option<u8>,
) {
    follow_ability_setting(g);
    let loadouts = input::options::loadouts();
    let class = kit_of(
        loadouts[loadout.min(loadouts.len().saturating_sub(1))].0,
        discipline,
    );
    // In an area or story the character fights at their own level; the
    // practice arena keeps its own.
    let level = level.unwrap_or(armory.practice.level);
    let combat_level = g.synced_level(level);
    let utilities = g.menu.gameplay.utilities;
    let Some(kit) = armory.player_kit(
        install,
        class,
        discipline,
        level,
        combat_level,
        Some(utilities),
    ) else {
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
    g.bar = play::bar::arrange(&g.bar_layout, &kit.bar);
    g.basic = kit.basic.unwrap_or(kit.bar[0]);
    g.known = kit.abilities.iter().map(|(def, _)| def.id).collect();
    sync_weapon_style(g);
    (openhero_state::hooks().set_player_interrupt)(kit.interrupt);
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
    (openhero_state::hooks().set_proc_abilities_from_kit)(&kit);
    g.player_weapons = Some(weapon_record(class));
    let now = g.world.now;
    if let Ok(mut w) = PLAYER_WEAPON.lock() {
        *w = kit.weapon;
    }
    // The player's numbers from what they wear (nothing yet, before the
    // inventory is read), at full health.
    let gear = PLAYER_GEAR
        .lock()
        .ok()
        .and_then(|g| g.clone())
        .unwrap_or_default();
    g.kit_level = level;
    g.stats_level = combat_level;
    sync_player_gear(g, armory, gear, combat_level);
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
        me.resource_debt = 0;
        me.resource = match class.resource {
            swtor_combat_data::arsenal::Resource::Focus
            | swtor_combat_data::arsenal::Resource::Rage => {
                swtor_prep::combat::Pool::new(0, 1_200, 0, now)
            }
            swtor_combat_data::arsenal::Resource::Force { max } => {
                let per_second = if max >= 600 { 800 } else { 1_000 };
                let max_centi = i64::from(max) * 100;
                swtor_prep::combat::Pool::new(max_centi, max_centi, per_second, now)
            }
            swtor_combat_data::arsenal::Resource::Energy
            | swtor_combat_data::arsenal::Resource::Cells => armory.practice.energy_pool(now),
            swtor_combat_data::arsenal::Resource::Heat => armory.practice.heat_pool(now),
        };
        // Focus and Rage drain away out of combat; the other pools refill.
        me.out_of_combat_drain = match class.resource {
            swtor_combat_data::arsenal::Resource::Focus
            | swtor_combat_data::arsenal::Resource::Rage => sim::tuning::OUT_OF_COMBAT_FOCUS_DRAIN,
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
    let synced = match combat_level.cmp(&level) {
        std::cmp::Ordering::Less => format!(", synced to {combat_level}"),
        std::cmp::Ordering::Greater => format!(", raised to {combat_level}"),
        std::cmp::Ordering::Equal => String::new(),
    };
    g.log.push(format!(
        "loadout: {} {}, {} abilities on the bar, level {level}{synced}",
        swtor_combat_data::arsenal::display_name(class.class),
        swtor_combat_data::arsenal::display_name(discipline),
        g.bar.len()
    ));
}

/// In an area or story, keeps the player's combat numbers at the
/// character's level, or at the level the area holds or raises them to
/// (`Game::combat_level`): once the area is in play, and again at each level
/// gained, the kit and health are set for the new level. A level gained
/// heals fully, as in SWTOR. The new kit is read on a background thread and
/// put on when it is there, because reading it takes about half a second.
pub fn follow_player_level(
    mut reading: Local<Option<bevy::tasks::Task<()>>>,
    mut game: ResMut<Game>,
    armory: Option<Res<Armory>>,
    shared_install: Option<Res<viewer::SharedInstall>>,
    area: Option<Res<viewer::AreaPlay>>,
) {
    let level = game.player_level;
    let set = game.kit_level == level && game.stats_level == game.combat_level();
    if area.is_none() || game.stats_level == 0 || set {
        return;
    }
    let (Some(armory), Some(install)) = (armory.as_deref(), shared_install.as_deref()) else {
        return;
    };
    let loadout = game.menu.gameplay.loadout;
    let discipline = game.menu.gameplay.discipline_key().to_string();
    if let Some(task) = reading.as_mut() {
        if !task.is_finished() {
            return;
        }
        *reading = None;
    } else {
        let loadouts = input::options::loadouts();
        let class = kit_of(
            loadouts[loadout.min(loadouts.len().saturating_sub(1))].0,
            &discipline,
        );
        let combat_level = game.synced_level(level);
        let utilities = Some(game.menu.gameplay.utilities);
        follow_ability_setting(&game);
        let reader = armory.kit_reader();
        let key = kit_key(
            class,
            &discipline,
            level,
            combat_level,
            utilities,
            reader.area,
        );
        if !reader.has(&key) {
            let (install, discipline) = (install.0.clone(), discipline.clone());
            *reading = Some(bevy::tasks::AsyncComputeTaskPool::get().spawn(async move {
                tor_vfs::priority::background();
                reader.player_kit(&install, class, &discipline, level, combat_level, utilities);
            }));
            return;
        }
    }
    let discipline = game.menu.gameplay.discipline_key().to_string();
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
pub fn arm_foes(g: &mut Game, armory: &Armory, install: &tor_vfs::Install) {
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
        let fields = armory.catalog.fields_by_name(install, record).ok();
        let weapons = fields.as_ref().map(|fields| {
            viewer::appearance::weapon_meshes_for_record(install, &armory.catalog, fields, "bmf")
        });
        let dual_wielding = weapons.as_ref().is_some_and(|w| w.dual_wielding());
        let blade = weapons.as_ref().map_or(sim::Blade::None, blade_of_meshes);
        let kit = &fight.kit;
        if kit.bar.is_empty() {
            continue;
        }
        add_kit(&mut g.world, kit);
        let source = swtor_world::catalog::InstallSource {
            catalog: &armory.catalog,
            install,
        };
        let extra = read_foe_extra(&source, record);
        let body_radius = fields
            .as_ref()
            .map_or(sim::DEFAULT_BODY_RADIUS_CM, |f| body_radius_cm(&source, f));
        // The last look's passives come off before this one's go in.
        g.world.settle(id);
        let health = fight.max_hp;
        if let Some(u) = g.world.units.iter_mut().find(|u| u.id == id) {
            let home = u.brain.as_ref().map_or(u.position, |b| b.home);
            let group = u.brain.as_ref().and_then(|b| b.aggro_group);
            u.max_hp = health;
            u.hp = health;
            u.stats = sim::resolve::Stats::for_npc(fight.toughness.max(0) as u8, fight.armour);
            u.own_damage = own_damage(kit);
            u.dual_wielding = dual_wielding;
            u.blade = blade;
            u.body_radius = body_radius;
            let mut brain = sim::ai::Brain::swtor(
                home,
                kit.bar.clone(),
                swtor_combat_data::arsenal::reach(kit),
                *aggro,
                group,
            );
            brain.chances = kit.chances.clone();
            brain.priorities = kit.priorities.clone();
            brain.thresholds = kit.thresholds.clone();
            brain.target_thresholds = kit.target_thresholds.clone();
            brain.attack_waves = kit.attack_waves.clone();
            u.brain = Some(brain);
            u.passives = kit.passives.as_slice().into();
            u.knockback_immune = extra.npc.knockback_immune;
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

/// Whether a loadout change was asked for and can be made now.
///
/// While an area is loading it waits. [`arm`] makes it when the area starts,
/// with the abilities that a worker has read meanwhile. Made at once, the same
/// abilities were read on the main thread as well, and for the level of the
/// practice arena, because no area is in play then. That froze the game for 0.8
/// to 2.8 seconds on a Steam Deck, before the loading screen came up.
pub fn loadout_can_change(
    request: Option<Res<LoadoutRequest>>,
    load: Option<Res<AreaLoad>>,
) -> bool {
    request.is_some() && load.is_none()
}

/// Swaps the player's loadout when the options screen asks: the bar, the
/// basic attack and the resource, and the weapon in the body's hands. The
/// body is built again with the new weapon, because a body's parts are made
/// once when it is dressed.
#[allow(clippy::too_many_arguments)]
pub fn swap_loadout(
    mut commands: Commands,
    mut game: ResMut<Game>,
    armory: Option<Res<Armory>>,
    shared_install: Option<Res<viewer::SharedInstall>>,
    banks: Option<Res<viewer_music::sfx::SfxBanks>>,
    mut sounds: Option<ResMut<viewer_music::sfx::AbilitySounds>>,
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
            game.kit_level.max(1),
            game.stats_level.max(1),
            Some(game.menu.gameplay.utilities),
        ) {
            let source = swtor_world::catalog::InstallSource {
                catalog: &armory.catalog,
                install,
            };
            load_kit_sounds(&mut commands, &shared.0, &source, banks, sounds, &kit);
        }
    }
    if game.player_weapons == before {
        return;
    }
    // Every built test body carries the old weapon, so all are rebuilt when
    // next shown; the one on screen is rebuilt now. The old bodies
    // go after `switch_test_player`, so it never queues commands on a despawned
    // entity. The one on screen stays until its new look can be drawn.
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
        viewer::look_swap::let_go(&mut commands, old);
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
        assert!(super::is_story_mode_flashpoint("4611686059528731402")); // Kaon Under Siege
        assert!(!super::is_story_mode_flashpoint("4611686019869492753")); // Tython
        assert!(!super::is_story_mode_flashpoint("4611686022825732973")); // Korriban
        assert!(!super::is_story_mode_flashpoint("4611686019047870293")); // Coruscant
        assert!(!super::is_story_mode_flashpoint(""));

        let key = |area, level| super::area_enemy_cache_key("npc.shared.boss", false, area, level);
        let (coruscant, esseles) = ("4611686019047870293", "4611686033507370314");
        let open_key = key(coruscant, 10);
        let fp_key = key(esseles, 10);
        assert_ne!(open_key, fp_key);
        // Only a flashpoint's enemies follow the player's level.
        assert_eq!(open_key, key(coruscant, 4));
        assert_ne!(fp_key, key(esseles, 4));

        let mut cache: std::collections::HashMap<
            super::EnemyKey,
            std::sync::Arc<super::AreaEnemySpec>,
        > = std::collections::HashMap::new();
        let make_spec = |hp| {
            std::sync::Arc::new(super::AreaEnemySpec {
                fight: swtor_combat_data::arsenal::NpcFight {
                    kit: swtor_combat_data::arsenal::Kit::default(),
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
                body_radius: sim::DEFAULT_BODY_RADIUS_CM,
                extra: Default::default(),
                combat_end: None,
            })
        };
        cache.insert(open_key.clone(), make_spec(400_000));
        cache.insert(fp_key.clone(), make_spec(100_000));
        assert_eq!(cache[&open_key].fight.max_hp, 400_000);
        assert_eq!(cache[&fp_key].fight.max_hp, 100_000);
    }
}

#[cfg(test)]
mod script_weapon_tests {
    use super::*;
    use swtor_world::appearance::WeaponMeshes;

    #[test]
    fn the_scripts_know_every_kind_of_weapon() {
        let gun = |main: &str, off_hand: Option<&str>| {
            script_weapon_slots(script_weapon(&WeaponMeshes {
                ranged: Some(main.into()),
                ranged_offhand: off_hand.map(str::to_string),
                ..Default::default()
            }))
        };
        assert_eq!(gun("/art/rifle_a01.gr2", None), vec![(2, 6)]);
        assert_eq!(gun("/art/pistol_a01.gr2", None), vec![(2, 2)]);
        assert_eq!(
            gun("/art/pistol_a01.gr2", Some("/art/pistol_a01.gr2")),
            vec![(2, 2), (4, 2)]
        );
        // The assault cannon has a table value of its own.
        assert_eq!(script_weapon_slots("BFG"), vec![(2, 8)]);
        assert_eq!(script_weapon(&WeaponMeshes::default()), "Saber");
    }
}

#[cfg(test)]
mod kit_script_tests {
    use super::*;
    use fmt_swtor::gom::epp;
    use fmt_swtor::gom::fields::{Field, Fields, Value};
    use fmt_swtor::gom::write::{bucket_of, bucket_record};

    fn fields(values: Vec<(u64, Value)>) -> Vec<Field> {
        let field = |(id, value)| Field { id, kind: 0, value };
        values.into_iter().map(field).collect()
    }

    /// An install with `count` abilities. Each has a script of its own, with
    /// one animation in it. A third of them knock down, and a third stun.
    fn install_with_abilities(count: u64) -> (std::path::PathBuf, tor_vfs::Install) {
        let record = |id: u64, name: String, values: Vec<(u64, Value)>| {
            let fields = Fields {
                header_ids: vec![],
                class: 0,
                fields: fields(values),
            };
            bucket_record(id, &name, &fields)
        };
        let mut records = Vec::new();
        for n in 0..count {
            let script = fields(vec![(
                epp::SCRIPT_NAME,
                Value::Str(format!("epp.test.script{n}")),
            )]);
            let scripts = vec![(Value::Int(0), Value::Object(script))];
            records.push(record(
                2 * n + 1,
                format!("abl.test.ability{n}"),
                vec![(epp::ABILITY_SCRIPTS, Value::Map(scripts))],
            ));
            let action = ["knockdown", "choke", "swing"][n as usize % 3];
            let action = Value::Str(format!("{action}_{n}"));
            let command = Value::Object(fields(vec![
                (epp::COMMAND_KIND, Value::Enum(epp::PLAY_ACTION)),
                (
                    epp::COMMAND_STRINGS,
                    Value::Map(vec![(Value::Enum(epp::KEY_ACTION), action)]),
                ),
            ]));
            let step = fields(vec![(epp::COMMANDS, Value::List(vec![command]))]);
            records.push(record(
                2 * n + 2,
                format!("epp.test.script{n}"),
                vec![(epp::STEPS, Value::List(vec![Value::Object(step)]))],
            ));
        }
        let root = std::env::temp_dir().join(format!("openhero-kit-{}", std::process::id()));
        std::fs::create_dir_all(root.join("Assets")).unwrap();
        let bucket = tor_vfs::hash::file_hash("/resources/systemgenerated/buckets/test_0.bkt");
        let archive = tor_vfs::myp::build(&[(bucket, &bucket_of(&records), false)]);
        std::fs::write(root.join("Assets/swtor_main_global_1.tor"), archive).unwrap();
        let install = tor_vfs::Install::open(&root).unwrap();
        (root, install)
    }

    /// The abilities of a kit get the same scripts, stuns and knockdowns from
    /// one thread and from many.
    #[test]
    fn many_threads_register_what_one_thread_does() {
        const COUNT: u64 = 60;
        let (root, install) = install_with_abilities(COUNT);
        let catalog = swtor_world::catalog::PrototypeCatalog::with_abilities(&install);
        let source = swtor_world::catalog::InstallSource {
            catalog: &catalog,
            install: &install,
        };
        let register = |first: u64| {
            let abilities: Vec<(AbilityId, String)> = (0..COUNT)
                .map(|n| (AbilityId(first + n), format!("abl.test.ability{n}")))
                .collect();
            let with_clip = register_kit_clips(
                &install,
                &catalog,
                &source,
                &Default::default(),
                abilities.iter().map(|(id, name)| (*id, name.as_str())),
                "Saber",
                KitOwner::Other,
            );
            let made: Vec<_> = abilities
                .iter()
                .map(|(id, _)| {
                    let scripts: Vec<_> = viewer_bodies::fx::ability_scripts(*id)
                        .iter()
                        .map(|plan| (plan.name.clone(), plan.action_clips.clone()))
                        .collect();
                    let stun = viewer_bodies::driven::ability_stun(*id);
                    (scripts, stun, viewer_bodies::driven::ability_knockdown(*id))
                })
                .collect();
            (with_clip, made)
        };
        // Behind a loading screen, every core takes a part of them.
        let from_many = register(7_000_000);
        tor_vfs::priority::set_playing(true);
        let from_one = register(8_000_000);
        tor_vfs::priority::set_playing(false);
        let _ = std::fs::remove_dir_all(&root);
        assert_eq!(from_many, from_one);

        let (with_clip, made) = from_many;
        assert_eq!(with_clip, COUNT as usize);
        for (n, (scripts, stun, knockdown)) in made.iter().enumerate() {
            assert_eq!(scripts.len(), 1);
            assert_eq!(scripts[0].0, format!("epp.test.script{n}"));
            assert_eq!(*knockdown, n % 3 == 0);
            let choke = swtor_world::clipset::IncapKind::Choke;
            assert_eq!(*stun == choke, n % 3 == 1);
        }
    }
}

#[cfg(test)]
mod script_selection_tests {
    use super::*;
    use swtor_combat_data::appearance_script::Start;
    use swtor_combat_data::effect_program::State;

    /// The plans of an ability, or `None` without a game install.
    fn plans(name: &str) -> Option<Vec<swtor_combat_data::appearance_script::ScriptPlan>> {
        let root = tor_vfs::Install::find()?;
        let install = tor_vfs::Install::open(&root).ok()?;
        let catalog = swtor_world::catalog::PrototypeCatalog::with_abilities(&install);
        let source = swtor_world::catalog::InstallSource {
            install: &install,
            catalog: &catalog,
        };
        Some(ability_script_plans(
            &install, &catalog, &source, None, name, "Saber",
        ))
    }

    fn find<'a>(
        plans: &'a [swtor_combat_data::appearance_script::ScriptPlan],
        script: &str,
    ) -> Option<&'a swtor_combat_data::appearance_script::ScriptPlan> {
        plans.iter().find(|p| p.name.eq_ignore_ascii_case(script))
    }

    /// Whether a plan plays for this state and hit result.
    fn plays(
        p: &swtor_combat_data::appearance_script::ScriptPlan,
        state: &State,
        result: i64,
    ) -> bool {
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
        use swtor_combat_data::appearance_script::{Context, EffResult, Output, Run};
        let Some(root) = tor_vfs::Install::find() else {
            return;
        };
        let install = tor_vfs::Install::open(&root).unwrap();
        let catalog = swtor_world::catalog::PrototypeCatalog::with_abilities(&install);
        let source = swtor_world::catalog::InstallSource {
            install: &install,
            catalog: &catalog,
        };
        let table = swtor_combat_data::actions::table(
            &install,
            swtor_combat_data::actions::HUMANOID_ACTIONS,
        )
        .unwrap();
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
            let found = catalog
                .names_starting_with(prefix)
                .into_iter()
                .find(|name| {
                    ability_script_plans(&install, &catalog, &source, Some(&table), name, weapon)
                        .iter()
                        .any(|p| {
                            p.script.actions.iter().any(|a| {
                                a.who == fmt_swtor::gom::epp::Who::Target && defence(&a.action)
                            })
                        })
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
            let plans =
                ability_script_plans(&install, &catalog, &source, Some(&table), ability, weapon);
            assert!(!plans.is_empty(), "{ability}: no script plans");
            for &result in results {
                for plan in &plans {
                    if let Some(g) = &plan.gate
                        && !g.open(
                            &g.program
                                .plays(&swtor_combat_data::effect_program::State::default()),
                            Some(result),
                        )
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
                        let routed = viewer_bodies::driven::target_action(
                            a,
                            caster,
                            Some(target),
                            id,
                            result,
                        );
                        let line = match routed {
                            Err(why) => format!("{} plays nothing ({why})", a.action),
                            Ok(t) => {
                                let mut clips = Vec::new();
                                for (defender, bearing) in [
                                    (swtor_world::clipset::Weapon::Saber, 0.0),
                                    (swtor_world::clipset::Weapon::Saber, -90.0),
                                    (swtor_world::clipset::Weapon::Rifle, 180.0),
                                ] {
                                    let inputs = viewer_bodies::driven::reaction_inputs(
                                        defender, false, bearing,
                                    );
                                    let c = swtor_combat_data::actions::resolve_action(
                                        &install,
                                        folder,
                                        &table,
                                        &t.action,
                                        &inputs,
                                        &mut pick_first,
                                    )
                                    .map(|r| r.clip)
                                    .unwrap_or_else(|e| format!("none ({e})"));
                                    clips.push(format!("{defender:?}@{bearing}: {c}"));
                                }
                                format!("{} -> {}", t.action, clips.join(", "))
                            }
                        };
                        println!(
                            "{ability} result {result} {} step {}: {line}",
                            plan.name, a.step
                        );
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
            slash(31, "OverlayDamage")
                .iter()
                .all(|l| l.contains("plays nothing")),
            "{:?}",
            slash(31, "OverlayDamage")
        );
    }

    /// The enemies' common blaster attack against a blocking lightsaber, from the
    /// install: a deflected shot goes to the blade, asks for `Deflect` just before
    /// it arrives and then comes back off the blade, and a parried one does not.
    /// `Deflect` has clips for each kind of lightsaber on every body type. Without
    /// an install it does nothing.
    #[test]
    fn a_blocked_bolt_is_deflected_by_each_kind_of_lightsaber() {
        use swtor_combat_data::appearance_script::{Context, EffResult, Output, Run};
        use swtor_world::clipset::Weapon;
        let Some(plans) = plans("abl.flurry.npc.ranged") else {
            return;
        };
        let plan = find(&plans, "epp.flurry.npc.ranged").expect("the blaster attack");
        let script = &plan.script;
        let ctx = Context {
            target_exists: true,
            caster_weapons: swtor_combat_data::appearance_script::weapon_slots("Rifle"),
            ..Default::default()
        };
        let shown = |result: EffResult| {
            let mut run = Run::new(script);
            run.add_result(result);
            let mut out = run.start(script, &ctx);
            out.extend(run.caster_note(script, &ctx, 7));
            let early = out.len();
            out.extend(run.projectile_near(script, &ctx, "parryBolt"));
            let near = out.len();
            out.extend(run.projectile_collide(script, &ctx, "parryBolt"));
            let names = |out: &[Output]| -> Vec<String> {
                out.iter()
                    .filter_map(|o| match *o {
                        Output::Effect(i) => script.effects[i].projectile_name.clone(),
                        Output::Action(i) => Some(script.actions[i].action.clone()),
                        _ => None,
                    })
                    .collect()
            };
            [
                names(&out[..early]),
                names(&out[early..near]),
                names(&out[near..]),
            ]
        };
        let [fired, near, landed] = shown(EffResult::DEFLECT);
        assert!(fired.contains(&"parryBolt".to_string()), "{fired:?}");
        assert!(!fired.contains(&"attackBolt".to_string()), "{fired:?}");
        assert_eq!(near, ["Deflect"]);
        assert!(landed.contains(&"reflectBolt".to_string()), "{landed:?}");
        let [fired, ..] = shown(EffResult::PARRY);
        assert!(fired.contains(&"attackBolt".to_string()), "{fired:?}");

        let root = tor_vfs::Install::find().unwrap();
        let install = tor_vfs::Install::open(&root).unwrap();
        let table = swtor_combat_data::actions::table(
            &install,
            swtor_combat_data::actions::HUMANOID_ACTIONS,
        )
        .unwrap();
        for body in [
            "bfanew", "bfbnew", "bfnnew", "bfsnew", "bmanew", "bmfnew", "bmnnew", "bmsnew",
        ] {
            let folder = format!("/resources/anim/humanoid/{body}");
            for weapon in [Weapon::Saber, Weapon::DualSaber, Weapon::Staff] {
                let tok = weapon.token();
                for (bearing, side) in [
                    (0.0, "high_right_1"),
                    (90.0, "west_right"),
                    (-90.0, "east_right"),
                ] {
                    let inputs = viewer_bodies::driven::reaction_inputs(weapon, false, bearing);
                    let clip = swtor_combat_data::actions::resolve_action(
                        &install,
                        &folder,
                        &table,
                        "Deflect",
                        &inputs,
                        &mut |_| 0,
                    )
                    .map(|r| r.clip)
                    .unwrap_or_else(|e| panic!("{body} {weapon:?} {bearing}: {e}"));
                    assert_eq!(clip, format!("cb_{tok}_deflect_{side}"), "{body}");
                    let path = format!("{folder}/{clip}.jba");
                    assert!(install.read(&path).is_some_and(|f| f.is_ok()), "{path}");
                }
            }
        }
    }

    /// What a raised guard shows for a blocked melee hit, from the install. The
    /// action table has `Block` and `Parry` for each kind of lightsaber, and the
    /// two differ in front. Bare hands have neither, and their folder still holds
    /// parries. The parry clips mark the moment at which the weapons meet. Without
    /// an install it does nothing.
    #[test]
    fn a_blocked_melee_hit_has_clips_for_every_weapon_that_can_block() {
        use swtor_world::clipset::Weapon;
        use viewer_bodies::action_anim::{BLOCK_CONTACT_SECS, find_block_clip};
        let Some(root) = tor_vfs::Install::find() else {
            return;
        };
        let install = tor_vfs::Install::open(&root).unwrap();
        let table = swtor_combat_data::actions::table(
            &install,
            swtor_combat_data::actions::HUMANOID_ACTIONS,
        )
        .unwrap();
        for body in [
            "bfanew", "bfbnew", "bfnnew", "bfsnew", "bmanew", "bmfnew", "bmnnew", "bmsnew",
        ] {
            let folder = format!("/resources/anim/humanoid/{body}");
            let present: std::collections::BTreeSet<String> =
                swtor_world::clips::library_clip_names(&install, &folder)
                    .into_iter()
                    .collect();
            let library = swtor_world::clips::library(&install, &folder).unwrap();
            let found = |action: &str, weapon: Weapon, bearing: f32| {
                let inputs = viewer_bodies::driven::reaction_inputs(weapon, false, bearing);
                swtor_combat_data::actions::resolve_action(
                    &install,
                    &folder,
                    &table,
                    action,
                    &inputs,
                    &mut |_| 0,
                )
                .map(|r| r.clip)
                .ok()
            };
            for weapon in [Weapon::Saber, Weapon::DualSaber, Weapon::Staff] {
                let tok = weapon.token();
                let block = found("Block", weapon, 0.0).unwrap();
                let parry = found("Parry", weapon, 0.0).unwrap();
                assert_eq!(block, format!("cb_{tok}_block_high_right_1"), "{body}");
                assert!(parry.starts_with(&format!("cb_{tok}_parry_high_right_")));
                for (bearing, side) in [(90.0, "west"), (-90.0, "east")] {
                    let clip = Some(format!("cb_{tok}_parry_{side}_right"));
                    assert_eq!(found("Block", weapon, bearing), clip, "{body}");
                    assert_eq!(found("Parry", weapon, bearing), clip, "{body}");
                }
                assert!(present.contains(&block) && present.contains(&parry));
                // Every parry clip is 1.07 s long.
                let hit = fmt_swtor::aam::RIGHT_WEAPON_HIT;
                let at = library.event_start(&parry, hit).unwrap() * 1.07;
                assert!((at - BLOCK_CONTACT_SECS).abs() < 0.05, "{parry}: {at}");
            }
            for action in ["Block", "Parry"] {
                assert_eq!(found(action, Weapon::Unarmed, 0.0), None, "{body}");
                for side in ["N", "E", "W"] {
                    let clip = find_block_clip(&present, Weapon::Unarmed, action, side);
                    assert!(clip.is_some(), "{body} {action} {side}");
                }
            }
        }
    }

    /// Resolves every target action named in the file `REACTION_LIST` (one
    /// per line) for eight weapons and four sides, and prints the actions
    /// whose walk stops at a node it cannot read or at a broken graph. Run by
    /// hand with `--ignored --nocapture`.
    #[test]
    #[ignore]
    fn census_reaction_walks() {
        use swtor_world::clipset::Weapon;
        let Some(root) = tor_vfs::Install::find() else {
            return;
        };
        let install = tor_vfs::Install::open(&root).unwrap();
        let table = swtor_combat_data::actions::table(
            &install,
            swtor_combat_data::actions::HUMANOID_ACTIONS,
        )
        .unwrap();
        let list = std::fs::read_to_string(std::env::var("REACTION_LIST").unwrap()).unwrap();
        let mut counts = std::collections::BTreeMap::<String, usize>::new();
        for action in list.lines().map(str::trim).filter(|l| !l.is_empty()) {
            for weapon in [
                Weapon::Unarmed,
                Weapon::Saber,
                Weapon::DualSaber,
                Weapon::Staff,
                Weapon::Pistol,
                Weapon::DualPistol,
                Weapon::Rifle,
                Weapon::Cannon,
            ] {
                for bearing in [0.0, -90.0, 180.0, 90.0] {
                    let inputs = viewer_bodies::driven::reaction_inputs(weapon, false, bearing);
                    let r = swtor_combat_data::actions::resolve_action(
                        &install,
                        "/resources/anim/humanoid/bmanew",
                        &table,
                        action,
                        &inputs,
                        &mut |_| 0,
                    );
                    let key = match &r {
                        Ok(_) => "ok".to_string(),
                        Err(e)
                            if e.contains("Unread")
                                || e.contains("Broken")
                                || e.contains("NoState") =>
                        {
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
        let Some(root) = tor_vfs::Install::find() else {
            return;
        };
        let install = tor_vfs::Install::open(&root).unwrap();
        let bodies = include_str!("../../../data/anim/bodies.txt");
        let actions = [
            "Attack",
            "Attack2",
            "Attack4",
            "Attack5",
            "Attack6",
            "KillBlow",
            "RangeShoot",
            "RangeFire",
            "Damage",
            "OverlayDamage",
            "Parry",
            "Dodge",
        ];
        let mut counts = std::collections::BTreeMap::<String, usize>::new();
        for line in bodies
            .lines()
            .filter(|l| !l.starts_with('#') && !l.trim().is_empty())
        {
            let mut parts = line.split_whitespace();
            let (Some(body), Some(folder)) = (parts.next(), parts.next()) else {
                continue;
            };
            if folder.starts_with("humanoid") {
                continue;
            }
            let Some(table) = swtor_combat_data::actions::cached_table_for_body(&install, body)
            else {
                println!("{body}: no action table");
                continue;
            };
            let anim_path = format!("/resources/anim/{folder}");
            let mut row = Vec::new();
            for action in actions {
                let inputs = viewer_bodies::driven::reaction_inputs(
                    swtor_world::clipset::Weapon::Unarmed,
                    false,
                    0.0,
                );
                let r = swtor_combat_data::actions::resolve_action(
                    &install,
                    &anim_path,
                    &table,
                    action,
                    &inputs,
                    &mut |_| 0,
                );
                match r {
                    Ok(r) => {
                        *counts.entry(format!("{action} ok")).or_default() += 1;
                        row.push(format!("{action}={}", r.clip));
                    }
                    Err(e) => {
                        *counts.entry(format!("{action} fails")).or_default() += 1;
                        row.push(format!(
                            "{action}: {}",
                            e.chars().take(90).collect::<String>()
                        ));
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
        let Some(root) = tor_vfs::Install::find() else {
            return;
        };
        let install = tor_vfs::Install::open(&root).unwrap();
        let table = swtor_combat_data::actions::table(
            &install,
            swtor_combat_data::actions::HUMANOID_ACTIONS,
        )
        .unwrap();
        let folder = "/resources/anim/humanoid/bmanew";
        let resolve = |action: &str, weapon: Weapon, swing: u32| {
            let inputs = viewer_bodies::driven::caster_inputs(weapon, 0.0, swing);
            swtor_combat_data::actions::resolve_action(
                &install,
                folder,
                &table,
                action,
                &inputs,
                &mut |_| 0,
            )
            .map(|r| r.clip)
            .unwrap()
        };
        // The NPC flurry's `Attack` with two lightsabers swings forward with
        // each hand in turn.
        let swings: Vec<String> = (0..4)
            .map(|n| resolve("Attack", Weapon::DualSaber, n))
            .collect();
        println!("dual saber swings: {swings:?}");
        assert!(
            swings
                .iter()
                .all(|c| c.starts_with("cb_2saber_attack_right_")),
            "{swings:?}"
        );
        assert!(
            swings
                .iter()
                .any(|c| c.ends_with("_1") || c.ends_with("_2") || c.ends_with("_3"))
        );
        assert!(
            swings
                .iter()
                .any(|c| c.ends_with("_6") || c.ends_with("_7") || c.ends_with("_8"))
        );
        let single = resolve("Attack", Weapon::Saber, 0);
        assert!(single.starts_with("cb_saber_attack_right_"), "{single}");
        // A gun's shots play the standing shot, not the one made on the move.
        for (action, weapon, clip) in [
            ("RangeShoot", Weapon::Pistol, "cb_pistol_fire_1"),
            ("RangeFireRapid", Weapon::Pistol, "cb_pistol_fire_3"),
            ("RangeShoot", Weapon::Rifle, "cb_rifle_fire_1"),
        ] {
            assert_eq!(
                resolve(action, weapon, 0),
                clip,
                "{action} with a {weapon:?}"
            );
        }
    }

    /// Finds the abilities of the eight classes whose hit lands as a
    /// flurry, counting each open hit site's blows as the script runner
    /// does, and resolves each blow's swing with its `ChainCounter` value.
    /// Strike must land three blows that play the three slash clips in
    /// order. Without an install it does nothing.
    #[test]
    fn live_flurries_play_their_swings_in_order() {
        use swtor_combat_data::appearance_script::Start;
        use swtor_combat_data::effect_program::{State, flurry_blows, flurry_spacing_ms};
        let Some(root) = tor_vfs::Install::find() else {
            return;
        };
        let install = tor_vfs::Install::open(&root).unwrap();
        let catalog = swtor_world::catalog::PrototypeCatalog::with_abilities(&install);
        let source = swtor_world::catalog::InstallSource {
            install: &install,
            catalog: &catalog,
        };
        let table = swtor_combat_data::actions::table(
            &install,
            swtor_combat_data::actions::HUMANOID_ACTIONS,
        )
        .unwrap();
        let mut names: Vec<(String, &str)> =
            vec![("abl.flurry.jedi_knight.strike_optimize".into(), "Saber")];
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
            names.extend(
                catalog
                    .names_starting_with(prefix)
                    .into_iter()
                    .map(|n| (n, weapon)),
            );
        }
        let mut strike = None;
        let mut found = 0;
        for (name, weapon) in &names {
            let plans =
                ability_script_plans(&install, &catalog, &source, Some(&table), name, weapon);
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
                changes = swtor_combat_data::actions::changes_with_blows(
                    &install,
                    "/resources/anim/humanoid/bmanew",
                    &table,
                    action,
                    &viewer_bodies::driven::reaction_inputs(w, false, 0.0),
                );
                for chain in 1..=blows {
                    let mut inputs = viewer_bodies::driven::reaction_inputs(w, false, 0.0);
                    inputs.set("ChainCounter", &chain.to_string());
                    let c = swtor_combat_data::actions::resolve_action(
                        &install,
                        "/resources/anim/humanoid/bmanew",
                        &table,
                        action,
                        &inputs,
                        &mut |_| 0,
                    )
                    .map(|r| r.clip)
                    .unwrap_or_else(|e| {
                        format!("none ({})", e.chars().take(60).collect::<String>())
                    });
                    clips.push(c);
                }
            }
            println!(
                "{name}: {blows} blows {site_blows:?}, {} ms apart, action {action:?}, {}: {clips:?}",
                flurry_spacing_ms(blows),
                if changes {
                    "a swing per blow"
                } else {
                    "one clip"
                }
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
        let (tables, _) = swtor_combat_data::combat::Tables::read(&source);
        let keys = swtor_combat_data::combat::Keys::default();
        let caster = swtor_combat_data::combat::Caster {
            off_hand: None,
            attacker: swtor_combat_data::combat::Attacker::Player,
            level: 75,
            bonus_damage: 0.0,
            weapon: tables.weapon.damage(0xe000_34eb_16dd_a0f6, 3, 75),
        };
        for (n, follow_ups) in [
            ("abl.flurry.jedi_knight.strike_optimize", 2),
            ("abl.flurry.sith_warrior.assault_optimize", 2),
            ("abl.trooper.hammer_shot", 6),
        ] {
            let (book, _) = swtor_combat_data::abilities::Catalog::read(&source, &[n.to_string()]);
            let a = book.by_name(n).expect(n);
            let def = swtor_combat_data::combat::definition_from_record(a, &tables, &keys, caster)
                .unwrap();
            println!(
                "{n}: flurry {:?}; first hit {} with formula percent {:?}; follow-ups {:?} at percent {:?}",
                a.flurry,
                def.damage,
                def.formula.map(|f| f.percent),
                def.follow_ups,
                def.follow_up_formulas
                    .iter()
                    .map(|f| f.percent)
                    .collect::<Vec<_>>()
            );
            assert_eq!(def.follow_ups.len(), follow_ups, "{n}");
        }
        let (blows, clips) = strike.expect("Strike lands as a flurry");
        assert_eq!(blows, 3);
        assert_eq!(
            clips,
            [
                "cb_knight_saber_slash_1",
                "cb_knight_saber_slash_2",
                "cb_knight_saber_slash_3"
            ]
        );
    }

    /// Lists, for every ability of three classes, the caster animations each
    /// script plays and the phase the script starts in. Run by hand with
    /// `--ignored --nocapture`.
    #[test]
    #[ignore]
    fn census_caster_actions_by_phase() {
        let Some(root) = tor_vfs::Install::find() else {
            return;
        };
        let install = tor_vfs::Install::open(&root).unwrap();
        let catalog = swtor_world::catalog::PrototypeCatalog::with_abilities(&install);
        let source = swtor_world::catalog::InstallSource {
            install: &install,
            catalog: &catalog,
        };
        let table = swtor_combat_data::actions::table(
            &install,
            swtor_combat_data::actions::HUMANOID_ACTIONS,
        )
        .unwrap();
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
            for p in ability_script_plans(&install, &catalog, &source, Some(&table), &name, "Saber")
            {
                for (i, a) in p.script.actions.iter().enumerate() {
                    if a.who != fmt_swtor::gom::epp::Who::Caster || a.overlay {
                        continue;
                    }
                    let choices = &p.action_clips[i];
                    let looped = choices.first().is_some_and(|c| c.looped);
                    let loop_name = a.action.to_ascii_lowercase().contains("loop")
                        || choices
                            .iter()
                            .any(|c| c.clip.to_ascii_lowercase().contains("loop"));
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
        let Some(p) = plans("abl.sith_inquisitor.force_lightning") else {
            return;
        };
        let looped = find(&p, "epp.sith_inquisitor.force_lightning.channel_loop").expect("loop");
        assert_eq!(looped.start, Start::Use);
        let end = find(&p, "epp.sith_inquisitor.force_lightning.channel_end").expect("end");
        assert_eq!(end.start, Start::End);
        assert!(plays(end, &State::default(), 1));
    }

    #[test]
    fn mortar_volley_picks_its_band_by_distance() {
        let Some(p) = plans("abl.trooper.mortar_volley") else {
            return;
        };
        let band = |d: f32| -> Vec<String> {
            let s = State {
                distance: Some(d),
                ..Default::default()
            };
            p.iter()
                .filter(|x| x.name.contains("tick_") && plays(x, &s, 1))
                .map(|x| x.name.clone())
                .collect()
        };
        assert_eq!(
            band(50.0),
            vec!["epp.trooper.mortar_volley.tick_long_range_new"]
        );
        assert_eq!(
            band(15.0),
            vec!["epp.trooper.mortar_volley.tick_mid_range_new"]
        );
        assert_eq!(
            band(5.0),
            vec!["epp.trooper.mortar_volley.tick_short_range_new"]
        );
    }

    #[test]
    fn force_leap_leaps_and_roots_only_on_a_landed_hit() {
        let Some(p) = plans("abl.jedi_knight.force_leap") else {
            return;
        };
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
        let Some(p) = plans("abl.sith_warrior.ravage") else {
            return;
        };
        let s = State::default();
        assert!(
            p.iter()
                .any(|x| x.name.contains("ravage.cast") && plays(x, &s, 1))
        );
        assert!(
            !p.iter().any(
                |x| x.name.eq_ignore_ascii_case("epp.agent.leg_shot.debuff") && plays(x, &s, 1)
            )
        );
    }

    #[test]
    fn full_auto_exits_on_removal() {
        let Some(p) = plans("abl.trooper.full_auto") else {
            return;
        };
        let exit = find(&p, "epp.trooper.full_auto.exit").expect("exit");
        assert_eq!(exit.start, Start::End);
        let damage = find(&p, "epp.trooper.full_auto.damage").expect("damage");
        assert_eq!(damage.start, Start::Hit);
        assert!(plays(damage, &State::default(), 1));
        assert!(!plays(damage, &State::default(), 30));
    }

    #[test]
    fn armory_caches_by_advanced_class() {
        let guardian = swtor_combat_data::arsenal::advanced_kit("jedi_knight", "guardian");
        let sentinel = swtor_combat_data::arsenal::advanced_kit("jedi_knight", "sentinel");
        let mut cache: std::collections::HashMap<
            (&'static str, String, u8, [u8; 8]),
            &'static str,
        > = std::collections::HashMap::new();
        cache.insert(
            (guardian.advanced, "defense".into(), 80, [255; 8]),
            "guardian",
        );
        cache.insert(
            (sentinel.advanced, "combat".into(), 80, [255; 8]),
            "sentinel",
        );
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
        assert_eq!(
            player_armor_weight(0, "Defense (Guardian)"),
            ARMOR_HEAVY_STANDARD
        );
        assert_eq!(player_armor_weight(0, "combat"), ARMOR_MEDIUM);
        assert_eq!(player_armor_weight(0, "Combat (Sentinel)"), ARMOR_MEDIUM);
        assert_eq!(
            player_armor_weight(1, "shield_specialist"),
            ARMOR_HEAVY_STANDARD
        );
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
        use swtor_combat_data::arsenal::{player_ratings, player_sheet};
        let tables = swtor_combat_data::combat::Tables::default();
        let keys = swtor_combat_data::combat::Keys::default();
        let practice = swtor_combat_data::arsenal::Practice::default();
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
        assert_eq!(
            me.hp, me.max_hp,
            "a new sheet on a full unit leaves it full"
        );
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
        assert!(
            me.stats.surge > bare_surge,
            "{} {bare_surge}",
            me.stats.surge
        );
        assert!(me.pace > 100, "{}", me.pace);
        assert_eq!(me.stats.armour, sim::resolve::armour_reduction(6_000, 75));
        assert!(me.stats.armour > 0);
    }

    /// How far each class's basic attack reaches, which is how near the
    /// tactical style's autoattack walks: blasters from afar, and
    /// lightsabers up close.
    #[test]
    #[ignore = "reads the game install"]
    fn live_basic_attacks_reach_as_far_as_their_weapons() {
        let Some(root) = tor_vfs::Install::find() else {
            return;
        };
        let install = std::sync::Arc::new(tor_vfs::Install::open(&root).expect("install"));
        let catalog = std::sync::Arc::new(swtor_world::catalog::PrototypeCatalog::with_abilities(
            &install,
        ));
        let prep = prepare_arm(
            install.clone(),
            catalog,
            0,
            String::new(),
            Some(10),
            None,
            [255; 8],
        );
        let mut wrong = vec![];
        for (class, advanced, blaster) in [
            ("jedi_knight", "guardian", false),
            ("jedi_knight", "sentinel", false),
            ("jedi_consular", "sage", false),
            ("jedi_consular", "shadow", false),
            ("sith_warrior", "juggernaut", false),
            ("sith_warrior", "marauder", false),
            ("sith_inquisitor", "sorcerer", false),
            ("sith_inquisitor", "assassin", false),
            ("trooper", "commando", true),
            ("trooper", "specialist", true),
            ("smuggler", "gunslinger", true),
            ("smuggler", "scoundrel", true),
            ("bounty_hunter", "mercenary", true),
            ("bounty_hunter", "powertech", true),
            ("agent", "sniper", true),
            ("agent", "operative", true),
        ] {
            let kit = swtor_combat_data::arsenal::advanced_kit(class, advanced);
            assert_eq!(kit.advanced, advanced);
            for level in [5, 80] {
                let kit = prep
                    .armory
                    .player_kit(&install, kit, "", level, level, None)
                    .expect("a kit");
                let basic = kit.basic.or(kit.bar.first().copied());
                let found = kit.abilities.iter().find(|(d, _)| Some(d.id) == basic);
                let Some((def, name)) = found else {
                    wrong.push(format!("{advanced} {level}: no basic attack"));
                    continue;
                };
                let line = format!("{advanced} {level}: {name} reaches {} cm", def.range);
                eprintln!("{line}");
                if (def.range >= 1_000) != blaster {
                    wrong.push(line);
                }
            }
        }
        assert!(wrong.is_empty(), "{wrong:#?}");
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
        let prep = prepare_arm(
            install.clone(),
            catalog.clone(),
            0,
            String::new(),
            Some(10),
            None,
            [255; 8],
        );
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
            assert!(
                me.stats.bonus_damage > 0,
                "the weapon's power and base Mastery"
            );
        }
        // The shipped level 80 gear, which carries stats of its own.
        let shipped = include_str!("../../../data/combat/loadout.txt");
        let records: Vec<String> = shipped
            .lines()
            .map(|l| l.split('#').next().unwrap_or_default().trim())
            .filter_map(|l| l.split_whitespace().nth(1).map(str::to_string))
            .collect();
        let gear = gear_of(
            armory,
            &install,
            &catalog,
            &records,
            player_armor_weight(0, ""),
            0,
        );
        assert!(
            gear.stats().next().is_some(),
            "the shipped gear carries stats"
        );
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

    /// An area's limit holds down a stronger character only, and leaving
    /// gives them their own level back.
    #[test]
    fn an_area_limit_holds_down_only_a_stronger_character() {
        let mut g = crate::new_game(false);
        g.player_level = 80;
        assert_eq!(g.combat_level(), 80);
        g.area_level_cap = Some(12);
        assert_eq!((g.combat_level(), g.player_level), (12, 80));
        g.area_level_cap = None;
        assert_eq!(g.combat_level(), 80);

        g.area_level_cap = Some(12);
        for (own, fights_at) in [(5, 5), (12, 12), (13, 12)] {
            g.player_level = own;
            assert_eq!(g.combat_level(), fights_at, "level {own}");
        }
    }

    #[test]
    fn sync_player_armor_updates_player_unit_armour_stat() {
        let _turn = GEAR_TESTS.lock().unwrap_or_else(|e| e.into_inner());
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
    fn a_stop_reaches_a_sound_that_is_not_playing_yet() {
        use viewer_bodies::fx::AttenuatedSoundEvent;
        let mut world = bevy::prelude::World::new();
        let (effect, other) = (world.spawn_empty().id(), world.spawn_empty().id());
        let sound = AttenuatedSoundEvent {
            start_event: "Play_crackle_loop".into(),
            source_entity: Some(EntityId(1)),
            owner: Some(effect),
            ..AttenuatedSoundEvent::stop_only("Stop_crackle_loop".into(), 0.0)
        };
        let none = || std::iter::empty::<&[u32]>();
        let stop = |name: &str, id| {
            AttenuatedSoundEvent::stop_only_for(name.into(), 0.0, Some(EntityId(id)))
        };
        let all = Some(StoppedEarly::All);
        assert_eq!(
            stops_early(&stop("stop_crackle_loop", 1), &[], &sound, none()),
            all
        );
        assert_eq!(
            stops_early(&stop("stop_crackle_loop", 2), &[], &sound, none()),
            None
        );
        assert_eq!(
            stops_early(&stop("stop_other", 1), &[], &sound, none()),
            None
        );
        // By the object the bank's stop event names.
        let target = [swtor_world::sfx::StopTarget {
            target: 7,
            fade_ms: 0,
        }];
        let path: &[u32] = &[3, 7];
        assert_eq!(
            stops_early(
                &stop("stop_other", 1),
                &target,
                &sound,
                std::iter::once(path)
            ),
            all
        );
        // The end of its own effect ends only what loops.
        let ended = |e| AttenuatedSoundEvent::end_loops_of(e, 0.0);
        assert_eq!(
            stops_early(&ended(effect), &[], &sound, none()),
            Some(StoppedEarly::Loops)
        );
        assert_eq!(stops_early(&ended(other), &[], &sound, none()), None);
    }

    #[test]
    fn hits_that_land_while_their_sound_is_decoded_all_wait_for_it() {
        use viewer_bodies::fx::AttenuatedSoundEvent;
        bevy::tasks::AsyncComputeTaskPool::get_or_init(Default::default);
        let ev = |id| AttenuatedSoundEvent {
            start_event: "Play_hit".into(),
            source_entity: Some(EntityId(id)),
            ..AttenuatedSoundEvent::stop_only(String::new(), 0.0)
        };
        let mut pending = PendingFxSound {
            event_key: "play_hit".into(),
            switches: Vec::new(),
            asked: vec![(ev(1), None)],
            plan: Vec::new(),
            task: bevy::tasks::AsyncComputeTaskPool::get().spawn(async { Vec::new() }),
        };
        pending.also(ev(2));
        let who = |p: &PendingFxSound| -> Vec<_> {
            p.asked
                .iter()
                .filter_map(|(e, _)| e.source_entity)
                .collect()
        };
        assert_eq!(who(&pending), [EntityId(1), EntityId(2)]);
        // One already stopped gives its place away.
        pending.asked[0].1 = Some(StoppedEarly::All);
        pending.also(ev(3));
        assert_eq!(who(&pending), [EntityId(2), EntityId(3)]);
        for id in 4..40 {
            pending.also(ev(id));
        }
        assert_eq!(pending.asked.len(), MOST_WAITING);
    }

    #[test]
    fn a_voice_cuts_off_its_own_last_sound_only() {
        use viewer_bodies::driven::{CombatSoundEvent, CombatSoundQueue};
        let mut app = App::new();
        app.init_resource::<Assets<AudioSource>>()
            .init_resource::<Assets<viewer_music::sfx::ScaledAudio>>()
            .init_resource::<CombatSoundQueue>()
            .init_resource::<Time>()
            .add_systems(Update, play_combat_sounds);
        let handle = app
            .world_mut()
            .resource_mut::<Assets<AudioSource>>()
            .add(AudioSource {
                bytes: Vec::new().into(),
            });
        let event = swtor_combat_data::combat_audio::SABER_SCORCH;
        let mut sounds = viewer_music::sfx::AbilitySounds::default();
        sounds
            .by_event
            .insert(event.to_ascii_lowercase(), vec![handle]);
        app.insert_resource(sounds);
        let blades = [(); 2].map(|()| app.world_mut().spawn_empty().id());
        for (blade, playing) in [(0, 1), (0, 1), (1, 2), (1, 2)] {
            let sound = CombatSoundEvent::one_shot(event, Vec3::X, 0.3).with_voice(blades[blade]);
            app.world_mut()
                .resource_mut::<CombatSoundQueue>()
                .0
                .push(sound);
            app.update();
            let world = app.world_mut();
            let mut heard = world.query::<&CombatVoice>();
            assert_eq!(heard.iter(world).count(), playing);
        }
    }

    #[test]
    fn fx_voice_matches_stop_scopes_by_source_entity_and_target_path() {
        let player_voice = FxVoice {
            path: vec![0x15fb_de0b, 0x0a2e_14bc],
            stop_event: "Stop_ability_sithinquisitor_forcelightning_casterloop".to_string(),
            source_entity: Some(EntityId(1)),
            owner: None,
        };
        let enemy_voice = FxVoice {
            path: vec![0x15fb_de0b, 0x0a2e_14bc],
            stop_event: "Stop_ability_sithinquisitor_forcelightning_casterloop".to_string(),
            source_entity: Some(EntityId(2)),
            owner: None,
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
            owner: None,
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
            owner: None,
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
            owner: None,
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
        assert!(
            (vol_at_start - 1.0).abs() < 1e-5,
            "vol_at_start={vol_at_start}"
        );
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

/// Held by the tests that set the player's gear, which is in a static.
#[cfg(test)]
static GEAR_TESTS: std::sync::Mutex<()> = std::sync::Mutex::new(());

#[cfg(test)]
mod level_sync_tests;

#[cfg(test)]
mod mission_foe_tests {
    use super::*;
    use fmt_swtor::gom::known::{FactionAttitude, FactionPackage, FactionTable};

    fn package(id: i64, name: &str, empire: FactionAttitude) -> (i64, FactionPackage) {
        let package = FactionPackage {
            id,
            name: name.into(),
            republic_attitude: Some(empire),
            empire_attitude: Some(empire),
            opposing_factions: Default::default(),
            defended_factions: Default::default(),
            deal_real_damage_to_npcs: false,
        };
        (id, package)
    }

    #[test]
    fn a_friendly_mission_target_and_the_player_can_fight() {
        let table = FactionTable {
            packages: [
                package(1, "friendly", FactionAttitude::Friendly),
                package(2, "hostile1", FactionAttitude::Hostile),
                package(3, "hostile2", FactionAttitude::Hostile),
            ]
            .into(),
        };
        assert_eq!(mission_foe_faction(&table, Some(1), true), Some(2));
        assert_eq!(mission_foe_faction(&table, Some(3), true), Some(3));
        assert_eq!(mission_foe_faction(&table, None, true), None);

        let mut world = sim::World::default();
        populate_world_factions(&mut world, &table, true);
        let player = sim::Unit::new(crate::PLAYER, 100, [0; 3], false);
        let mut foe = sim::Unit::new(play::EntityId(9), 100, [100, 0, 0], false);
        foe.faction_id = Some(1);
        foe.alignment = sim::Alignment::FriendlyPop;
        assert!(!world.opposes(&foe, &player));
        let faction = mission_foe_faction(&table, foe.faction_id, true);
        turn_on_player(&mut foe, faction);
        assert!(world.opposes(&foe, &player) && world.opposes(&player, &foe));
    }

    #[test]
    fn an_npc_whose_body_is_gone_is_not_armed() {
        let mut world = bevy::prelude::World::new();
        let stays = world.spawn_empty().id();
        let gone = world.spawn_empty().id();
        world.despawn(gone);
        let mut pending = PendingAreaEnemies::default();
        for entity in [stays, gone] {
            pending.forced.insert(entity);
            pending.faction_overrides.insert(entity, 1);
        }
        let mut commands = world.commands();
        // One that is made in this very frame counts as there.
        let new = commands.spawn_empty().id();
        for entity in [stays, new] {
            assert!(!forget_despawned(&mut commands, &mut pending, entity, "a"));
        }
        assert!(forget_despawned(&mut commands, &mut pending, gone, "a"));
        assert!(pending.forced.contains(&stays) && !pending.forced.contains(&gone));
        assert!(!pending.faction_overrides.contains_key(&gone));
    }

    #[test]
    fn only_an_appearance_with_the_mark_is_never_seen() {
        use fmt_swtor::gom::fields::{Field, Fields, Value};
        let appearance = |value: Option<Value>| Fields {
            header_ids: vec![],
            class: 0,
            fields: value
                .into_iter()
                .map(|value| Field {
                    id: swtor_world::catalog::NPP_IS_INVISIBLE_APPEARANCE,
                    kind: 3,
                    value,
                })
                .collect(),
        };
        assert!(marks_never_seen(&appearance(Some(Value::Bool(true)))));
        assert!(!marks_never_seen(&appearance(Some(Value::Bool(false)))));
        assert!(!marks_never_seen(&appearance(None)));
    }

    #[test]
    fn someone_who_has_a_unit_gets_no_second_one() {
        let table = FactionTable {
            packages: [
                package(1, "friendly", FactionAttitude::Friendly),
                package(2, "hostile1", FactionAttitude::Hostile),
            ]
            .into(),
        };
        let mut g = openhero_state::new_game(false);
        let id = play::EntityId(900);
        let entity = bevy::prelude::World::new().spawn_empty().id();
        let mut pending = PendingAreaEnemies::default();
        pending.forced.insert(entity);
        // The unit is gone, so the NPC can be armed anew.
        assert!(!keep_armed(&mut g, &mut pending, &table, true, entity, id));
        assert!(pending.forced.contains(&entity));

        let mut unit = sim::Unit::new(id, 100, [0; 3], false);
        unit.faction_id = Some(1);
        g.world.units.push(unit);
        assert!(keep_armed(&mut g, &mut pending, &table, true, entity, id));
        let unit = g.world.unit(id).expect("the unit");
        assert!(unit.hostile && unit.faction_id == Some(2));
        assert!(pending.forced.is_empty());

        pending.faction_overrides.insert(entity, 1);
        assert!(keep_armed(&mut g, &mut pending, &table, true, entity, id));
        let unit = g.world.unit(id).expect("the unit");
        assert!(!unit.hostile && unit.faction_id == Some(1));
        assert!(pending.faction_overrides.is_empty());
    }
}

#[cfg(test)]
mod cut_sound_tests {
    use super::*;
    use swtor_combat_data::combat_audio::{SABER_CUTS, cut_sounds};
    use viewer_bodies::driven::{CombatSoundEvent, CombatSoundQueue};
    use viewer_music::sfx::{AbilitySound, AbilitySounds, ScaledAudio};

    /// Every sound of a lightsaber cut is in the install, and all its layers
    /// play at once.
    #[test]
    #[ignore = "needs the SWTOR install"]
    fn every_cut_sound_plays_with_all_its_layers() {
        let root = tor_vfs::Install::find().expect("the SWTOR install");
        let install = tor_vfs::Install::open(&root).expect("open the install");
        let banks = swtor_world::sfx::SoundBanks::load(&root).expect("the sound banks");
        for cut in SABER_CUTS {
            let layers = banks.event(cut.event);
            assert_eq!(layers.len(), cut.layers.len(), "{}", cut.event);
        }
        let mut app = App::new();
        app.init_resource::<Assets<AudioSource>>()
            .init_resource::<Assets<ScaledAudio>>()
            .init_resource::<CombatSoundQueue>()
            .init_resource::<Time>()
            .add_systems(Update, play_combat_sounds);
        let mut sounds = AbilitySounds::default();
        let mut size = 0;
        let mut takes = 0;
        for (layer, refs) in cut_sounds(&banks) {
            let mut audio = app.world_mut().resource_mut::<Assets<AudioSource>>();
            let handles: Vec<_> = refs
                .into_iter()
                .map(|s| {
                    let ogg = banks.ogg(&install, s).expect("a take");
                    (size, takes) = (size + ogg.len(), takes + 1);
                    audio.add(AudioSource { bytes: ogg.into() })
                })
                .collect();
            assert!(handles.len() > 1, "{layer}");
            sounds.by_event.insert(layer.to_string(), handles);
        }
        eprintln!("{takes} takes, {} KiB", size / 1024);
        app.insert_resource(sounds);
        let mut playing = 0;
        for cut in SABER_CUTS {
            let mut queue = app.world_mut().resource_mut::<CombatSoundQueue>();
            for layer in cut.layers {
                let sound = CombatSoundEvent::one_shot(layer, Vec3::X, cut.gain);
                queue.0.push(sound);
            }
            app.update();
            playing += cut.layers.len();
            let world = app.world_mut();
            let mut heard = world.query_filtered::<&AudioPlayer<ScaledAudio>, With<AbilitySound>>();
            assert_eq!(heard.iter(world).count(), playing, "{}", cut.event);
        }
    }

    #[test]
    fn grunt_event_names_match_live_wwise_events() {
        assert_eq!(grunt_event_name(Some(1)), Some("Play_voc_AttackNormal"));
        assert_eq!(grunt_event_name(Some(2)), Some("Play_voc_AttackSuccess"));
        assert_eq!(grunt_event_name(Some(5)), Some("Play_voc_DeathShort"));
        assert_eq!(grunt_event_name(Some(9)), Some("Play_voc_PainCritical"));
        assert_eq!(grunt_event_name(Some(10)), Some("Play_voc_PainLight"));
        assert_eq!(grunt_event_name(Some(11)), Some("Play_voc_PainNormal"));
        assert_eq!(grunt_event_name(Some(13)), Some("Play_voc_TauntReaction"));
        assert_eq!(grunt_event_name(Some(14)), Some("Play_voc_AttackAggro"));
        assert_eq!(grunt_event_name(Some(15)), Some("Play_voc_DeathMedium"));
        assert_eq!(grunt_event_name(Some(999)), None);
    }
}
