//! Level sync and a flashpoint's raised level from area to area, through the
//! systems the game runs: [`arm`] as each area loads and
//! [`follow_player_level`] while it is played. The install is an empty folder
//! and the tables are made up.

use super::*;
use bevy::ecs::system::RunSystemOnce;
use fmt_swtor::gom::fields::{Field, Fields, Value};
use fmt_swtor::gom::known::{self, ItemGrade};
use fmt_swtor::gom::phase_modes;
use std::sync::Arc;
use swtor_world::catalog::PrototypeSource;

/// Areas without a limit and with one of level 10.
const HOME: &str = "1";
const STARTER_PLANET: &str = "2";
const LIMIT: u8 = 10;
/// Kaon Under Siege, whose story mode is for level 50.
const FLASHPOINT: &str = "4611686059528731402";
const RAISED: u8 = 50;

/// The two records that give Kaon Under Siege its levels: the table that names
/// each area's phase, and the phase itself.
struct PhaseRecords;

const PHASE: u64 = 0xe000_0000_0000_0001;

fn record(fields: Vec<(u64, Value)>) -> Fields {
    Fields {
        header_ids: vec![],
        class: 0,
        fields: fields
            .into_iter()
            .map(|(id, value)| Field { id, kind: 0, value })
            .collect(),
    }
}

impl PrototypeSource for PhaseRecords {
    fn fields_by_name(&self, name: &str) -> Result<Fields, String> {
        assert_eq!(name, phase_modes::PHASE_INSTANCES);
        let area = FLASHPOINT.parse().unwrap();
        let rows = vec![(Value::Ref(area), Value::Ref(PHASE))];
        Ok(record(vec![(phase_modes::PHASE_BY_AREA, Value::Map(rows))]))
    }

    fn fields_and_name_by_id(&self, id: u64) -> Result<(String, Fields), String> {
        assert_eq!(id, PHASE);
        let fields = record(vec![
            (phase_modes::STORY_BOLSTER, Value::Int(i64::from(RAISED))),
            // The sync entry for level 50.
            (
                phase_modes::SOLO_LEVEL_SYNC,
                Value::Int(4215506814188615784),
            ),
            (phase_modes::NORMAL_BOLSTER, Value::Int(65)),
        ]);
        Ok(("phs.test".into(), fields))
    }
}

/// Premium items rate four times their level, and a rating buys as many
/// points of a stat as its own number.
fn tables() -> swtor_combat_data::combat::Tables {
    let area = |id, level_sync| known::AreaInfo {
        name: String::new(),
        id: Some(id),
        level_sync,
    };
    swtor_combat_data::combat::Tables {
        rating: known::RatingTable {
            steps: (1..=400)
                .map(|rating| known::RatingStep {
                    stat: rating as f32,
                    ..Default::default()
                })
                .collect(),
        },
        item_ratings: known::ItemRatings {
            by_level: (1..=80).map(|level| ((level, 3), level * 4)).collect(),
            to_level: (1..=80).map(|level| ((3, level * 4), level)).collect(),
        },
        armor: known::ArmorTable {
            by_weight: vec![(
                known::ARMOR_LIGHT,
                vec![(
                    3,
                    (1..=80)
                        .map(|level| (level, vec![(7, level * 10)]))
                        .collect(),
                )],
            )],
        },
        areas: known::AreaInfos {
            areas: vec![area(1, None), area(2, Some(LIMIT))],
        },
        ..Default::default()
    }
}

/// A premium chest piece of an item level.
fn chest(level: i64) -> PlayerGear {
    PlayerGear {
        parts: vec![WornPart {
            grade: ItemGrade {
                quality: 3,
                item_level: level,
                rating: Some(level * 4),
            },
            // Endurance, Critical.
            stats: vec![(5, level as f32 * 4.0), (156, level as f32 * 4.0)],
            armour: Some((known::ARMOR_LIGHT, 7)),
        }],
        armor_rating: level as u32 * 10,
    }
}

/// The player's numbers that level sync changes.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Numbers {
    max_hp: i64,
    crit: i64,
    armour_rating: i64,
}

struct Run {
    app: App,
    /// The gear is kept in a static, so one test has it at a time.
    _turn: std::sync::MutexGuard<'static, ()>,
}

impl Run {
    /// A saved character of `level` in `gear`, loaded into `area`.
    fn load(level: u8, gear: PlayerGear, area: &str) -> Run {
        let dir = std::env::temp_dir().join("openhero_level_sync_test");
        std::fs::create_dir_all(dir.join("Assets")).unwrap();
        let install = Arc::new(tor_vfs::Install::open(&dir).expect("empty test install"));
        // The empty install has no phase records, so the levels are read from
        // the made-up ones.
        let levels = FightLevels::of(&PhaseRecords, &tables().areas, FLASHPOINT);
        let known = [(FLASHPOINT.to_string(), levels)].into();
        Run::load_with(install, known, level, gear, area)
    }

    /// [`Run::load`] with another install, and the areas whose levels are
    /// known before it is asked.
    fn load_with(
        install: Arc<tor_vfs::Install>,
        known: std::collections::HashMap<String, FightLevels>,
        level: u8,
        gear: PlayerGear,
        area: &str,
    ) -> Run {
        let mut run = Run::before_the_area(install, known, level, gear);
        run.travel(area);
        run
    }

    /// The same, as it is while the area is still loading: the abilities have
    /// been read, and the player has not been armed yet.
    fn before_the_area(
        install: Arc<tor_vfs::Install>,
        known: std::collections::HashMap<String, FightLevels>,
        level: u8,
        gear: PlayerGear,
    ) -> Run {
        let turn = GEAR_TESTS.lock().unwrap_or_else(|e| e.into_inner());
        *PLAYER_GEAR.lock().unwrap() = Some(gear);
        *PLAYER_WEAPON.lock().unwrap() = None;
        set_equipped_mainhand_record(None);

        let mut game = crate::new_game(false);
        game.player_level = level;

        let loadout = game.menu.gameplay.loadout;
        let discipline = game.menu.gameplay.discipline_key().to_string();
        let class = kit_of(input::options::loadouts()[loadout].0, &discipline);
        // One kit does for every level: these tests are about the sheet.
        let kit = Arc::new(swtor_combat_data::arsenal::Kit {
            bar: vec![play::rotation::ability("Strike")],
            ..Default::default()
        });
        let utilities = game.menu.gameplay.utilities;
        let by_level = game.menu.gameplay.abilities_by_level;
        let kits = (1..=80)
            .flat_map(|own| [(own, own), (own, own.min(LIMIT)), (own, RAISED)])
            .flat_map(|levels| [HOME, FLASHPOINT].map(|area| (levels, area)))
            .map(|(levels, area)| {
                let place = place_key(area.parse().ok());
                let key = (
                    class.advanced,
                    discipline.clone(),
                    levels,
                    utilities,
                    None,
                    place,
                    by_level,
                );
                (key, kit.clone())
            })
            .collect();
        let armory = Armory {
            player: Arc::new(std::sync::Mutex::new(kits)),
            foes: Default::default(),
            practice: Default::default(),
            tables: Arc::new(tables()),
            keys: Default::default(),
            actions: None,
            catalog: Arc::new(swtor_world::catalog::PrototypeCatalog::new(&install)),
            factions: Default::default(),
            area_enemies: Default::default(),
            encounter_delays: Default::default(),
            encounter_music: Default::default(),
            attitudes: Default::default(),
            fight_levels: std::sync::Mutex::new(known),
            area: Default::default(),
        };
        let sounds = PendingSounds {
            install: install.clone(),
            catalog: armory.catalog.clone(),
            wanted: vec![],
        };
        let mut app = App::new();
        app.insert_resource(game)
            .insert_resource(viewer::SharedInstall(install.clone()))
            .insert_resource(ArmReady(std::sync::Mutex::new(Some(ArmPrep {
                armory,
                armed_count: 1,
                enemies: Default::default(),
                sounds,
                log: vec![],
                marks: String::new(),
                started: std::time::Instant::now(),
                install,
                loadout,
                discipline,
            }))));
        Run { app, _turn: turn }
    }

    fn travel(&mut self, id: &str) {
        self.app.insert_resource(viewer::AreaPlay {
            id: id.into(),
            area: fmt_swtor::area::Area {
                rooms: vec![],
                assets: vec![],
                paths: vec![],
                name: String::new(),
                id: id.parse().unwrap(),
            },
        });
        self.app.world_mut().run_system_once(arm).unwrap();
        self.play();
    }

    /// One frame in the area.
    fn play(&mut self) {
        let world = self.app.world_mut();
        world.run_system_once(follow_player_level).unwrap();
    }

    fn level_up(&mut self) {
        self.app.world_mut().resource_mut::<Game>().player_level += 1;
        self.play();
    }

    /// Puts on `gear`, as the panel sync does when the inventory changed.
    fn wear(&mut self, gear: PlayerGear) {
        self.app
            .world_mut()
            .resource_scope(|world, mut game: Mut<Game>| {
                let level = game.stats_level;
                sync_player_gear(&mut game, world.resource::<Armory>(), gear, level);
            });
        self.play();
    }

    /// The level fought at, and the numbers there.
    fn now(&self) -> (u8, Numbers) {
        let game = self.app.world().resource::<Game>();
        let me = game.world.unit(PLAYER).unwrap();
        let numbers = Numbers {
            max_hp: me.max_hp,
            crit: i64::from(me.stats.crit),
            armour_rating: me.armour_rating,
        };
        (game.stats_level, numbers)
    }
}

/// The numbers of a character of `level` in `gear` where nothing holds them.
fn unsynced(level: u8, gear: PlayerGear) -> Numbers {
    let (at, numbers) = Run::load(level, gear, HOME).now();
    assert_eq!(at, level);
    numbers
}

#[test]
fn a_limited_area_holds_a_character_down_until_they_leave() {
    let own = unsynced(80, chest(80));
    let held = unsynced(LIMIT, chest(10));
    assert!(own.max_hp > held.max_hp && own.crit != held.crit);

    let mut run = Run::load(80, chest(80), HOME);
    run.travel(STARTER_PLANET);
    assert_eq!(run.now(), (LIMIT, held), "as a level 10 in level 10 gear");
    run.travel(HOME);
    assert_eq!(run.now(), (80, own), "their own numbers again");
}

#[test]
fn a_save_in_a_limited_area_loads_held_down() {
    let own = unsynced(80, chest(80));
    let held = unsynced(LIMIT, chest(10));
    let mut run = Run::load(80, chest(80), STARTER_PLANET);
    assert_eq!(run.now(), (LIMIT, held));
    run.travel(HOME);
    assert_eq!(run.now(), (80, own));
}

#[test]
fn gear_changed_while_held_down_is_held_down_too() {
    let mut run = Run::load(80, chest(5), STARTER_PLANET);
    let weak = run.now();
    run.wear(chest(80));
    let strong = run.now();
    assert!(strong.1.max_hp > weak.1.max_hp, "better up to the limit");
    drop(run);
    assert_eq!(strong, (LIMIT, unsynced(LIMIT, chest(10))));

    let mut run = Run::load(80, chest(5), STARTER_PLANET);
    run.wear(chest(80));
    run.travel(HOME);
    let left = run.now();
    drop(run);
    assert_eq!(left, (80, unsynced(80, chest(80))), "the new gear in full");
}

#[test]
fn a_level_gained_while_held_down_counts_on_leaving() {
    let own = unsynced(71, chest(60));
    let mut run = Run::load(70, chest(60), STARTER_PLANET);
    let before = run.now();
    run.level_up();
    assert_eq!(run.now(), before, "still held to the limit");
    assert_eq!(run.app.world().resource::<Game>().kit_level, 71);
    run.travel(HOME);
    assert_eq!(run.now(), (71, own));

    // The level that passes the limit is not fought at.
    drop(run);
    let mut run = Run::load(9, chest(5), STARTER_PLANET);
    run.level_up();
    let at_limit = run.now();
    assert_eq!(at_limit.0, 10);
    run.level_up();
    assert_eq!(run.now(), at_limit);
}

#[test]
fn a_character_at_or_under_the_limit_is_unchanged() {
    for level in [5, LIMIT] {
        let own = unsynced(level, chest(5));
        let run = Run::load(level, chest(5), STARTER_PLANET);
        assert_eq!(run.now(), (level, own));
    }
}

/// The character's own level and experience, which are what a save holds.
fn saved(run: &Run) -> (u8, u32) {
    let game = run.app.world().resource::<Game>();
    (game.player_level, game.player_xp)
}

#[test]
fn a_flashpoint_raises_a_low_character_until_they_leave() {
    let own = unsynced(10, chest(10));
    let raised = unsynced(RAISED, chest(i64::from(RAISED)));
    assert!(raised.max_hp > own.max_hp && raised.armour_rating > own.armour_rating);

    let mut run = Run::load(10, chest(10), HOME);
    let before = saved(&run);
    run.travel(FLASHPOINT);
    assert_eq!(
        run.now(),
        (RAISED, raised),
        "as a level 50 in level 50 gear"
    );
    assert_eq!(saved(&run), before, "nothing raised is saved");
    assert_eq!(*PLAYER_GEAR.lock().unwrap(), Some(chest(10)));
    run.travel(HOME);
    assert_eq!(run.now(), (10, own), "their own numbers again");
    assert_eq!(saved(&run), before);
}

/// The same journey with the levels read from the installed game's own phase
/// record. Skipped when the game is not installed.
#[test]
fn live_a_flashpoints_own_record_raises_a_low_character() {
    let Some(root) = tor_vfs::Install::find() else {
        return;
    };
    let install = Arc::new(tor_vfs::Install::open(&root).expect("open install"));
    let mut run = Run::load_with(install, Default::default(), 10, chest(10), HOME);
    assert_eq!(run.now().0, 10);
    run.travel(FLASHPOINT);
    assert_eq!(run.now().0, RAISED);
    run.travel(HOME);
    assert_eq!(run.now().0, 10);
}

#[test]
fn a_save_in_a_flashpoint_loads_raised_and_leaves_with_its_own_level() {
    let own = unsynced(11, chest(10));
    let raised = unsynced(RAISED, chest(i64::from(RAISED)));
    let mut run = Run::load(10, chest(10), FLASHPOINT);
    assert_eq!(run.now(), (RAISED, raised));
    // A level gained inside counts, and is fought at outside.
    run.level_up();
    assert_eq!(run.now(), (RAISED, raised));
    run.travel(HOME);
    assert_eq!(run.now(), (11, own));
}

#[test]
fn a_flashpoint_holds_a_high_character_down_to_the_same_level() {
    let held = unsynced(RAISED, chest(i64::from(RAISED)));
    let run = Run::load(80, chest(80), FLASHPOINT);
    assert_eq!(run.now(), (RAISED, held));
}

/// An install with nothing in it.
fn empty_install() -> Arc<tor_vfs::Install> {
    let dir = std::env::temp_dir().join("openhero_level_sync_test");
    std::fs::create_dir_all(dir.join("Assets")).unwrap();
    Arc::new(tor_vfs::Install::open(&dir).expect("empty test install"))
}

/// Play asks for the character's loadout and starts a loading in one go.
fn press_play(level: u8) -> Run {
    let mut run = Run::before_the_area(empty_install(), Default::default(), level, chest(10));
    run.app
        .insert_resource(LoadoutRequest)
        .insert_resource(AreaLoad {
            drawn: 0,
            since: std::time::Instant::now(),
        });
    run
}

fn can_change(run: &mut Run) -> bool {
    let world = run.app.world_mut();
    world.run_system_once(loadout_can_change).unwrap()
}

#[test]
fn a_loading_makes_the_loadout_change_that_came_with_it() {
    let mut run = press_play(12);
    assert!(!can_change(&mut run), "it waits for the area");
    run.app.world_mut().remove_resource::<AreaLoad>();
    run.travel(HOME);
    let world = run.app.world();
    assert!(!world.contains_resource::<LoadoutRequest>());
    let game = world.resource::<Game>();
    assert_eq!(
        (game.kit_level, game.bar.len()),
        (12, 1),
        "at their own level"
    );
}

#[test]
fn another_loadout_than_the_one_read_is_put_on_after_the_loading() {
    let mut run = press_play(12);
    let mut game = run.app.world_mut().resource_mut::<Game>();
    game.menu.gameplay.loadout = (game.menu.gameplay.loadout + 1) % input::options::LOADOUTS.len();
    run.app.world_mut().remove_resource::<AreaLoad>();
    run.travel(HOME);
    assert!(can_change(&mut run));
}

#[test]
fn a_loadout_change_in_an_area_is_made_at_once() {
    let mut run = Run::load(12, chest(10), HOME);
    assert!(!can_change(&mut run), "nobody asked for one");
    run.app.insert_resource(LoadoutRequest);
    assert!(can_change(&mut run));
}

/// How many kits have been read once a character of `level` with a saber in
/// hand stands in the area whose loading read the kit of a character of
/// `read_for` with `weapon`.
fn kits_read(read_for: u8, weapon: &str, level: u8) -> usize {
    let mut run = Run::before_the_area(
        empty_install(),
        Default::default(),
        level,
        Default::default(),
    );
    let world = run.app.world_mut();
    let install = world.resource::<viewer::SharedInstall>().0.clone();
    let gameplay = &world.resource::<Game>().menu.gameplay;
    let (loadout, utilities) = (gameplay.loadout, gameplay.utilities);
    let discipline = gameplay.discipline_key().to_string();
    follow_ability_setting(world.resource::<Game>());
    set_equipped_mainhand_record(Some(weapon.into()));
    let prep = prepare_arm(
        install.clone(),
        Arc::new(swtor_world::catalog::PrototypeCatalog::new(&install)),
        loadout,
        discipline,
        Some(read_for),
        Some(HOME),
        utilities,
    );
    let kits = prep.armory.player.clone();
    assert_eq!(kits.lock().unwrap().len(), 1, "the loading reads one");
    world.insert_resource(ArmReady(std::sync::Mutex::new(Some(prep))));
    set_equipped_mainhand_record(Some("itm.test.saber".into()));
    run.travel(HOME);
    set_equipped_mainhand_record(None);
    kits.lock().unwrap().len()
}

#[test]
fn an_area_starts_with_the_abilities_that_its_loading_read() {
    assert_eq!(kits_read(12, "itm.test.saber", 12), 1);
    // Why the armory is told who plays before the loading reads anything.
    assert_eq!(kits_read(1, "itm.test.saber", 12), 2, "another level");
    assert_eq!(kits_read(12, "itm.test.staff", 12), 2, "another weapon");
}

#[test]
fn the_practice_foes_are_read_for_the_arena_only() {
    use fmt_swtor::gom::write::{bucket_of, bucket_record};
    // The install has the record of one practice foe.
    let foe = FOE_LOOKS_MELEE[0];
    let root = std::env::temp_dir().join(format!("openhero-foe-{}", std::process::id()));
    std::fs::create_dir_all(root.join("Assets")).unwrap();
    let name = tor_vfs::hash::file_hash("/resources/systemgenerated/buckets/test_0.bkt");
    let bucket = bucket_of(&[bucket_record(1, foe, &record(vec![]))]);
    let archive = tor_vfs::myp::build(&[(name, &bucket, false)]);
    std::fs::write(root.join("Assets/swtor_main_global_1.tor"), archive).unwrap();
    let install = Arc::new(tor_vfs::Install::open(&root).unwrap());
    let catalog = Arc::new(swtor_world::catalog::PrototypeCatalog::new(&install));
    let prepare = |area| {
        let (install, catalog) = (install.clone(), catalog.clone());
        prepare_arm(install, catalog, 0, String::new(), Some(12), area, [255; 8])
    };
    let arena = prepare(None);
    let area = prepare(Some(HOME));
    let _ = std::fs::remove_dir_all(&root);

    let foes: Vec<&String> = arena.armory.foes.keys().collect();
    assert_eq!(foes, [foe]);
    assert!(area.armory.foes.is_empty());
    // What the log says about each of their records.
    for record in FOE_LOOKS_MELEE.iter().chain(&FOE_LOOKS_RANGED) {
        let about = |prep: &ArmPrep| prep.log.iter().any(|line| line.contains(record));
        assert_eq!((about(&arena), about(&area)), (true, false), "{record}");
    }
    for prep in [arena, area] {
        assert_eq!(prep.armory.player.lock().unwrap().len(), 1, "the player");
    }
}

#[test]
fn the_abilities_are_read_once_for_each_loading() {
    let mut app = App::new();
    let due = |app: &mut App| app.world_mut().run_system_once(arm_build_is_due).unwrap();
    let install = empty_install();
    let catalog = Arc::new(swtor_world::catalog::PrototypeCatalog::new(&install));
    app.insert_resource(viewer::SharedInstall(install));
    assert!(!due(&mut app), "nothing is loading");
    app.insert_resource(AreaLoad {
        drawn: 0,
        since: std::time::Instant::now(),
    });
    assert!(!due(&mut app), "the catalog is still being read");
    app.insert_resource(viewer::SharedCatalog(catalog));
    assert!(due(&mut app));
    app.insert_resource(ArmReady(std::sync::Mutex::new(None)));
    assert!(!due(&mut app), "they have been read");
}
