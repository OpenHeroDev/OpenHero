//! Runs the scripts that spawners give to characters, from the game's own data,
//! through the script runner and the simulation.
//!
//! These need the SWTOR install, so they are ignored by default:
//! `cargo test --release -p viewer_combat character_scripts -- --ignored --nocapture`

use std::sync::Arc;
use std::time::Duration;

use swtor_world::catalog::{InstallSource, PrototypeCatalog, spawner_script_from};
use swtor_world::spawners::Spawner;
use viewer::state::{SharedCatalog, SharedInstall};
use viewer_area::hydra_runner::{self, owners, queues};

use super::*;
use crate::combat_input::{
    CombatHydraState, ResolvedAbilityCache, greet_arrivals, greet_units, use_ability_of_character,
};

const ESSELES: &str = "4611686033507370314";
const TYTHON: &str = "4611686019869492753";
const SHIP: &str = "enc.location.flashpoint.republic.act_one.capital.event";
const IRONFIST: &str = "hyd.location.flashpoint.republic.act_one.capital.multi.inst_ironfist";
const ISRIC: &str =
    "hyd.location.flashpoint.republic.act_one.capital.event.rep_airlock.inst_lieutenant_isric";
const VOKK: &str = "hyd.location.flashpoint.republic.act_one.capital.enemy.inst_vokk";
const DROID: &str = "hyd.location.flashpoint.republic.act_one.capital.flavor.rep_lounge.\
                     inst_esseles_repair_droid_scan_01";
const BOSS: EntityId = EntityId(900);

/// An area's characters with the script runner.
struct Scene {
    world: bevy::prelude::World,
    install: Arc<tor_vfs::Install>,
    catalog: Arc<PrototypeCatalog>,
    spawners: Vec<Spawner>,
    state: CombatHydraState,
}

impl Scene {
    /// `None` without the SWTOR install.
    fn new(area: Option<&str>) -> Option<Self> {
        let root = tor_vfs::Install::find()?;
        let install = Arc::new(tor_vfs::Install::open(&root).expect("open the install"));
        let catalog = Arc::new(PrototypeCatalog::with_abilities(&install));
        let spawners = area.map_or_else(Vec::new, |area| {
            let area = swtor_world::areas::ParsedArea::read(&install, area).expect("the area");
            swtor_world::spawners::area_spawners_from(&area).1
        });
        hydra_runner::clear_area_state();
        let mut world = bevy::prelude::World::new();
        world.insert_resource(Time::<()>::default());
        world.insert_resource(SharedInstall(install.clone()));
        world.insert_resource(SharedCatalog(catalog.clone()));
        world.insert_resource(crate::new_game(false));
        Some(Self {
            world,
            install,
            catalog,
            spawners,
            state: CombatHydraState::default(),
        })
    }

    /// The first character of the area with the script `script`.
    fn character(&self, script: &str) -> (Spawner, u64) {
        let source = InstallSource {
            catalog: &self.catalog,
            install: &self.install,
        };
        let name = |id| {
            let read = self.catalog.fields_and_name_by_id(&self.install, id);
            read.map_or_else(|_| String::new(), |(name, _)| name)
        };
        self.spawners
            .iter()
            .filter_map(|s| Some((s.clone(), spawner_script_from(&source, s)?)))
            .find(|(_, id)| name(*id) == script)
            .unwrap_or_else(|| panic!("nobody has the script {script}"))
    }

    fn place(spawner: &Spawner) -> [i32; 3] {
        area_stream::move_points::NpcPlace::of(spawner).0
    }

    /// Puts the character there as one who fights, and gives its name.
    fn enters_as_unit(&mut self, script: &str) -> String {
        let (spawner, id) = self.character(script);
        let at = Self::place(&spawner);
        let (install, catalog) = (&self.install, &self.catalog);
        armory::keep_script(install, catalog, &spawner, Some(id), Some(BOSS), false);
        let mut unit = sim::Unit::new(BOSS, 1_000_000, at, true);
        unit.level = 10;
        let mut g = self.world.resource_mut::<Game>();
        g.world.units.push(unit);
        g.foe_toughness.insert(BOSS, 5);
        let encounter = spawner.encounter.as_ref().map(|e| e.fqn.clone());
        g.foe_spawners
            .insert(BOSS, (spawner.fqn.clone(), encounter));
        swtor_story::phases::copy_key(&spawner.fqn, at)
    }

    /// Puts the character there as one who does not fight.
    fn enters_in_peace(&mut self, script: &str) -> String {
        let (spawner, id) = self.character(script);
        let at = Self::place(&spawner);
        let (install, catalog) = (&self.install, &self.catalog);
        armory::keep_script(install, catalog, &spawner, Some(id), None, false);
        self.world.resource_mut::<Game>().npcs.push(Npc {
            name: spawner.name.clone(),
            record: spawner.fqn.clone(),
            position: at,
            conversation: None,
            screen_name: None,
            phased_out: false,
            vendor_packages: vec![],
            vendor_repair: false,
            encounter: None,
            stands: None,
        });
        swtor_story::phases::copy_key(&spawner.fqn, at)
    }

    /// Tells the scripts of those who came, as the fight does on each step.
    fn greet(&mut self) {
        let g = self.world.resource::<Game>();
        greet_units(g, &mut self.state, &self.install, &self.catalog, "");
        greet_arrivals(g, "");
    }

    fn event(&mut self, script: &str, event: &str, name: &str) {
        let ctx = owners::context(name, Some(name), None);
        hydra_runner::enqueue_event(script, event, "", false, ctx);
    }

    /// Lets the scripts run for `seconds`.
    fn run(&mut self, seconds: f32) {
        for _ in 0..(seconds * 10.0).ceil() as u32 {
            self.world
                .resource_mut::<Time>()
                .advance_by(Duration::from_millis(100));
            hydra_runner::run(&mut self.world);
        }
    }

    /// Whether a script switched `record` on or off.
    fn switched(&self, record: &str) -> Option<bool> {
        let phases = self
            .world
            .get_resource::<openhero_state::phases::PhaseState>()?;
        phases.0.hydra_active.get(record).map(|set| set.visible)
    }

    /// Has the characters use the abilities that their scripts ask for.
    fn use_abilities(&mut self) -> Vec<hydra_runner::AbilityRequest> {
        let source = InstallSource {
            catalog: &self.catalog,
            install: &self.install,
        };
        let mut armory = Armory::for_scenes(self.catalog.clone());
        armory.tables = Arc::new(swtor_combat_data::combat::Tables::read(&source).0);
        let requests = hydra_runner::take_ability_requests();
        let mut cache = ResolvedAbilityCache::default();
        let mut g = self.world.resource_mut::<Game>();
        for request in &requests {
            let caster = request.caster.as_deref().expect("a caster");
            use_ability_of_character(
                &mut g,
                &mut cache,
                (&self.install, &self.catalog, &armory),
                caster,
                &request.ability,
                request.target.as_deref(),
            );
        }
        requests
    }
}

fn heard() -> Vec<String> {
    queues::take_audio_commands()
        .into_iter()
        .filter_map(|command| match command {
            queues::AudioCommand::PlayTransmission { line, .. } => Some(line),
            _ => None,
        })
        .collect()
}

#[test]
#[ignore = "needs the SWTOR install"]
fn live_ironfist_sends_his_helpers_away_and_calls_them() {
    let _guard = hydra_runner::test_guard();
    let Some(mut scene) = Scene::new(Some(ESSELES)) else {
        return;
    };
    let helpers = format!("{SHIP}.rep_bridge.enc_ironfist_wave1");
    let name = scene.enters_as_unit(IRONFIST);
    scene.greet();
    scene.run(0.3);
    assert_eq!(scene.switched(&helpers), Some(false));
    assert_eq!(scene.use_abilities().len(), 1);

    scene.event(IRONFIST, "On Custom:spawn_adds", &name);
    scene.run(0.3);
    assert_eq!(scene.switched(&helpers), Some(true));
    let said = heard();
    assert!(
        said.iter().any(|c| c.ends_with("bark_going_down")),
        "{said:?}"
    );

    // His body is made again, which is no new arrival.
    scene.state = CombatHydraState::default();
    scene.greet();
    scene.run(0.3);
    assert_eq!(scene.switched(&helpers), Some(true));
    // He falls and comes back, and everything starts over.
    owners::falls(&name);
    scene.state = CombatHydraState::default();
    scene.greet();
    scene.run(0.3);
    assert_eq!(scene.switched(&helpers), Some(false));
    hydra_runner::clear_area_state();
}

#[test]
#[ignore = "needs the SWTOR install"]
fn live_isric_reveals_the_trap_at_half_health() {
    let _guard = hydra_runner::test_guard();
    let Some(mut scene) = Scene::new(Some(ESSELES)) else {
        return;
    };
    let name = scene.enters_as_unit(ISRIC);
    scene.greet();
    scene.run(0.3);
    let asked = scene.use_abilities();
    assert_eq!(asked.len(), 1, "{asked:?}");
    assert_eq!(asked[0].caster.as_deref(), Some(name.as_str()));

    let hit = play::rotation::ability("test.hit");
    {
        let mut g = scene.world.resource_mut::<Game>();
        let mut def = sim::AbilityDef::instant(hit, 1_000, 3_000);
        def.on_gcd = false;
        g.world.abilities.push(def);
        let at = g.world.unit(BOSS).expect("Isric").position;
        let player = g.world.units.iter_mut().find(|u| u.id == PLAYER).unwrap();
        player.position = [at[0], at[1] - 200, at[2]];
        let mut calls = |hp: i64| {
            let isric = g.world.units.iter_mut().find(|u| u.id == BOSS).unwrap();
            assert!(!isric.passives.is_empty(), "he watches his health");
            isric.hp = hp;
            g.world.step(&[(
                PLAYER,
                Intent::Use {
                    ability: hit,
                    aim: Aim::Target(BOSS),
                },
            )]);
            g.world
                .events
                .iter()
                .filter(|e| matches!(e, Event::Hook { event, on_target: true, .. } if event == "health_50_percent"))
                .count()
        };
        assert_eq!(calls(900_000), 0, "not in good health");
        assert_eq!(calls(400_000), 1, "at less than half");
    }

    queues::take_movement_commands();
    heard();
    scene.event(ISRIC, "On Custom:health_50_percent", &name);
    scene.run(0.5);
    let walks = queues::take_movement_commands();
    assert!(
        walks.iter().any(|c| {
            matches!(c, queues::MovementCommand::UseMovePoint { target: Some(t), .. }
                if t.ends_with("enc_asara_initial"))
        }),
        "{walks:?}"
    );
    let first = heard();
    assert_eq!(first.len(), 1, "{first:?}");
    assert!(first[0].ends_with("asara_its_a_trap"), "{first:?}");
    // He answers five seconds after her.
    scene.run(5.5);
    let answer = heard();
    assert_eq!(answer.len(), 1, "{answer:?}");
    assert!(answer[0].ends_with("isric_its_her"), "{answer:?}");
    hydra_runner::clear_area_state();
}

#[test]
#[ignore = "needs the SWTOR install"]
fn live_vokk_changes_his_attacks_after_fifteen_seconds() {
    let _guard = hydra_runner::test_guard();
    let Some(mut scene) = Scene::new(Some(ESSELES)) else {
        return;
    };
    let name = scene.enters_as_unit(VOKK);
    let waves = || -> Vec<(String, String)> {
        queues::take_world_commands()
            .into_iter()
            .filter_map(|command| match command {
                queues::WorldCommand::SetAttackWave { encounter, wave } => Some((encounter, wave)),
                _ => None,
            })
            .collect()
    };
    waves();
    scene.event(VOKK, "On Enter Combat", &name);
    scene.run(1.0);
    assert_eq!(waves(), [(name.clone(), "1".to_string())]);
    scene.run(13.0);
    assert!(waves().is_empty());
    scene.run(2.0);
    assert_eq!(waves(), [(name, "2".to_string())]);
    hydra_runner::clear_area_state();
}

/// An ordinary character of the ship who only looks busy.
#[test]
#[ignore = "needs the SWTOR install"]
fn live_a_repair_droid_scans_again_and_again() {
    let _guard = hydra_runner::test_guard();
    let Some(mut scene) = Scene::new(Some(ESSELES)) else {
        return;
    };
    scene.enters_in_peace(DROID);
    queues::take_vfx_commands();
    let scans = || {
        queues::take_vfx_commands()
            .iter()
            .filter(|c| matches!(c, queues::VfxCommand::PlayTargetedVfx { .. }))
            .count()
    };
    scene.greet();
    scene.run(2.0);
    assert_eq!(scans(), 1);
    // Greeting it again changes nothing, and its own timer goes on.
    scene.greet();
    scene.run(31.0);
    assert_eq!(scans(), 2);
    hydra_runner::clear_area_state();
}

/// Satele Shan's own script would make her meditate, but SWTOR marks both of its
/// commands as ones to leave out.
#[test]
#[ignore = "needs the SWTOR install"]
fn live_commands_that_swtor_switched_off_do_nothing() {
    const SATELE: &str =
        "hyd.location.tython.class.jedi_knight.attack_of_the_flesh_raiders.inst_satele_meditation";
    let _guard = hydra_runner::test_guard();
    let Some(mut scene) = Scene::new(Some(TYTHON)) else {
        return;
    };
    scene.enters_in_peace(SATELE);
    queues::take_anim_commands();
    queues::take_vfx_commands();
    scene.greet();
    assert!(owners::waiting().is_empty(), "she was greeted");
    scene.run(1.0);
    let played = queues::take_anim_commands();
    assert!(played.is_empty(), "{played:?}");
    assert!(queues::take_vfx_commands().is_empty());
    hydra_runner::clear_area_state();
}

/// A prisoner on Hoth counts for the mission as the player talks to them, and
/// walks away.
#[test]
#[ignore = "needs the SWTOR install"]
fn live_a_freed_prisoner_counts_once_for_the_mission() {
    const SCRIPT: &str = "hyd.location.hoth.bronze.republic.prisoner_extraction.inst_prisoners";
    const MISSION: &str = "qst.location.hoth.bronze.republic.prisonerextraction";
    let _guard = hydra_runner::test_guard();
    let Some(mut scene) = Scene::new(None) else {
        return;
    };
    let missions = swtor_story::quests::Missions::load(&scene.install, &scene.catalog, "en-us");
    let mission = missions.find(MISSION).expect("the mission").id;
    scene.world.insert_resource(QuestIndex {
        missions: Some(missions),
        ..Default::default()
    });
    let name = swtor_story::phases::copy_key("spn.test.prisoner", [100, 200, 0]);
    let other = swtor_story::phases::copy_key("spn.test.prisoner", [500, 200, 0]);
    let counted = |scene: &Scene| -> i64 {
        let log = &scene.world.resource::<Game>().world.quests;
        log.tasks_of(mission).map(|(_, count)| count).sum()
    };
    scene.event(SCRIPT, "On Converse", &name);
    scene.run(0.3);
    assert_eq!(counted(&scene), 0, "the player is not on the mission");

    {
        let mut g = scene.world.resource_mut::<Game>();
        g.world.quests.take(mission);
        g.world.quests.set_step(mission, 2);
    }
    scene.event(SCRIPT, "On Converse", &name);
    scene.run(5.0);
    assert_eq!(counted(&scene), 1);
    assert_eq!(scene.switched(&name), None, "still walking away");
    scene.run(9.0);
    assert_eq!(scene.switched(&name), Some(false));
    assert_eq!(scene.switched(&other), None, "the others stay");
    assert_eq!(counted(&scene), 1);
    hydra_runner::clear_area_state();
}
