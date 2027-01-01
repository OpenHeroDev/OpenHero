//! Makes the other characters of the list ready before one of them is chosen.
//!
//! It takes up to a second to make a character's body, and a room of the front
//! end first shows its models without their textures. So while character select
//! is up, background threads make the bodies of the nearest characters in the
//! list, and the rooms of their classes are loaded. The character on show stays
//! in their own room until the chosen one and the other room can be drawn.
//! Then both change in the same picture.

use std::cell::Cell;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::{Duration, Instant};

use bevy::prelude::*;
use bevy::tasks::{AsyncComputeTaskPool, Task, block_on, poll_once};
use swtor_world::fx::ResolvedFx;
use swtor_world::lighting::PlacedEffect;
use viewer::look_swap::HeldLook;
use viewer_area::area_stream::view_ahead::{ViewAhead, ViewsAhead};
use viewer_bodies::{Body, PlayerPrefetch, TestBodyBuilder, TestPlayers, TestSlot};

use super::{
    CharSelect, Listed, TALL, active, camera_at, given_list, move_to_spot, room_of, shown,
    shown_room, shown_spot, spot,
};
use crate::{Game, PlayerModelRequest};

/// How many characters besides the one on show are kept ready.
const KEPT: usize = 3;

/// A body is only made ahead while this much memory is free, in KiB.
const FREE_MEMORY_KB: u64 = 2_000_000;

/// How long a change waits at most for the new character and their room.
const CHANGE_LIMIT: Duration = Duration::from_secs(3);

/// When the camera goes to the new room in any case. By then the new body is
/// shown, or something else took the old one's place.
const GIVE_UP: Duration = Duration::from_secs(8);

thread_local! {
    /// The character whose body this thread makes now.
    static DRESSED: Cell<Option<u32>> = const { Cell::new(None) };
}

/// Runs `make`, in which [`being_dressed`] is the character `id`.
fn dressing<T>(id: u32, make: impl FnOnce() -> T) -> T {
    /// Puts the character of before back, also when `make` panics.
    struct Before(Option<u32>);
    impl Drop for Before {
        fn drop(&mut self) {
            DRESSED.set(self.0);
        }
    }
    let _before = Before(DRESSED.replace(Some(id)));
    make()
}

/// The character of the list whose gear and weapons the body gets that is being
/// made on this thread. It is the one on show unless a body is made ahead.
pub(crate) fn being_dressed() -> Option<u32> {
    DRESSED.get().or_else(shown)
}

/// Whether the body that is being made on this thread is for character select.
/// A background thread can still be at work when character select is left.
pub(crate) fn dresses_for_select() -> bool {
    DRESSED.get().is_some() || active()
}

/// The effects that a room places.
type Effects = Vec<(PlacedEffect, Arc<ResolvedFx>)>;

/// Reads the effects of `room`.
fn effects_of(
    install: &tor_vfs::Install,
    area: &swtor_world::areas::ParsedArea,
    room: &str,
) -> Effects {
    swtor_world::lighting::placed_effects_from(area, room)
        .into_iter()
        .filter_map(|placed| {
            let Some(effect) = swtor_world::fx::resolve(install, &placed.spec, false) else {
                eprintln!("character select: effect {} did not resolve", placed.spec);
                return None;
            };
            Some((placed, Arc::new(effect)))
        })
        .collect()
}

/// The change to another character, until they are on show.
struct Change {
    class: String,
    /// Their place in [`TestPlayers`], and the look there.
    slot: usize,
    record: String,
    since: Instant,
    /// Whether their body was told to take the old one's place.
    asked: bool,
}

/// What is ready and what is being made.
#[derive(Resource, Default)]
pub(crate) struct Ahead {
    /// The first one is the one to work on. A second one waits while the body
    /// of the first is taking its place.
    changes: Vec<Change>,
    /// Who was on show before the chosen one.
    before: Option<u32>,
    /// The body that a background thread makes.
    making: Option<(Listed, Task<Result<PlayerPrefetch, String>>)>,
    /// The looks that no body could be made of.
    failed: HashSet<String>,
    /// The rooms that were named to [`ViewsAhead`].
    views: Vec<ViewAhead>,
    /// The effects of the rooms, and those that a background thread reads.
    effects: HashMap<String, Effects>,
    reading: Option<Task<HashMap<String, Effects>>>,
}

impl Ahead {
    /// Shows the character in `slot` of [`TestPlayers`] instead of `before`, as
    /// soon as they and their room can be drawn.
    pub(super) fn choose(&mut self, class: &str, slot: usize, record: &str, before: Option<u32>) {
        if self.changes.is_empty() {
            self.before = before;
        }
        // Of several clicks in a row only the last one counts. A body that is
        // about to be shown still gets its own room.
        self.changes.retain(|change| change.asked);
        self.changes.push(Change {
            class: class.to_string(),
            slot,
            record: record.to_string(),
            since: Instant::now(),
            asked: false,
        });
    }

    fn in_use(&self) -> bool {
        !self.changes.is_empty() || !self.views.is_empty() || self.making.is_some()
    }

    /// The effects of `room`, read now if they were not read ahead.
    pub(super) fn effects(
        &self,
        install: &tor_vfs::Install,
        area: &swtor_world::areas::ParsedArea,
        room: &str,
    ) -> Effects {
        let ready = self.effects.get(&room.to_ascii_lowercase());
        ready
            .cloned()
            .unwrap_or_else(|| effects_of(install, area, room))
    }
}

/// The place of the look `record` in [`TestPlayers`]. A new one is added.
pub(super) fn slot_of(
    players: &mut TestPlayers,
    game: &mut Game,
    name: &str,
    record: &str,
) -> usize {
    let known = players.slots.iter().position(|s| s.record == record);
    known.unwrap_or_else(|| {
        players.slots.push(TestSlot {
            label: name.to_string(),
            record: record.to_string(),
            body: None,
        });
        game.menu.players.push(name.to_string());
        players.slots.len() - 1
    })
}

/// The characters to keep ready, the most likely one first. The chosen one is
/// needed next. After them comes the one who was on show before, because a
/// change back is likely, and then the nearest in the list.
fn by_need(listed: &[Listed], chosen: Option<u32>, before: Option<u32>) -> Vec<&Listed> {
    let place = |id: Option<u32>| listed.iter().position(|toon| Some(toon.id) == id);
    let (chosen, before) = (place(chosen).unwrap_or(0), place(before));
    let mut order: Vec<usize> = (0..listed.len()).collect();
    order.sort_by_key(|&at| match at.abs_diff(chosen) {
        0 => 0,
        _ if Some(at) == before => 1,
        // Of two that are equally near, the one further down comes first.
        steps => 2 * steps + usize::from(at < chosen),
    });
    order.truncate(1 + KEPT);
    order.into_iter().map(|at| &listed[at]).collect()
}

/// What the camera will see of the room of `class`.
fn room_view(class: &str) -> Option<ViewAhead> {
    Some(ViewAhead {
        camera: camera_at(&spot(class)?, TALL),
        fov: None,
        room: Some(room_of(class)),
    })
}

/// Makes the bodies and the rooms of the [`by_need`] ones, one after another.
#[allow(clippy::too_many_arguments)]
pub(crate) fn make_ready(
    mut commands: Commands,
    mut ahead: ResMut<Ahead>,
    select: Res<CharSelect>,
    loading: Query<(), With<crate::LoadingScreen>>,
    players: Option<ResMut<TestPlayers>>,
    builder: Option<ResMut<TestBodyBuilder>>,
    area: Option<Res<viewer::AreaMaterials>>,
    parsed: Option<Res<crate::armory::ParsedAreaCache>>,
    mut views: ResMut<ViewsAhead>,
    mut game: ResMut<Game>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    mut images: ResMut<Assets<Image>>,
) {
    let in_front_end = active() && shown_spot().is_some();
    if !in_front_end || !select.fed || !loading.is_empty() {
        if ahead.in_use() {
            *ahead = Ahead::default();
        }
        return;
    }
    let (Some(mut players), Some(mut builder), Some(area)) = (players, builder, area) else {
        return;
    };
    let Some(listed) = given_list() else {
        return;
    };
    let wanted = by_need(&listed, shown(), ahead.before);

    // A body that is finished.
    if let Some((who, task)) = &mut ahead.making
        && let Some(made) = block_on(poll_once(task))
    {
        let who = who.clone();
        ahead.making = None;
        let record = who.record.clone().unwrap_or_default();
        let slot = slot_of(&mut players, &mut game, &who.name, &record);
        // The change may have had to make it itself in the meantime.
        if players.slots[slot].body.is_none() {
            let builder = &mut *builder;
            let body = made.ok().and_then(|made| {
                dressing(who.id, || {
                    viewer_bodies::dress_made_player(
                        &mut commands,
                        &mut game,
                        &area.install,
                        &builder.catalog,
                        &mut builder.sets,
                        &mut builder.clip_names,
                        &mut builder.library,
                        &mut meshes,
                        &mut materials,
                        &mut images,
                        made,
                    )
                })
            });
            match body {
                // It is no one's body until they are chosen.
                Some(body) => {
                    commands
                        .entity(body)
                        .remove::<Body>()
                        .insert(Visibility::Hidden);
                    players.slots[slot].body = Some(body);
                }
                None => {
                    eprintln!("character select: no body could be made of {record}");
                    ahead.failed.insert(record);
                }
            }
        }
    }

    // The next one.
    let has_body = |record: &str| {
        let slots = &players.slots;
        slots.iter().any(|s| s.record == record && s.body.is_some())
    };
    let missing = wanted.iter().find(|toon| {
        let record = toon.record.as_deref();
        record.is_some_and(|record| !has_body(record) && !ahead.failed.contains(record))
    });
    if ahead.making.is_none()
        && let Some(&who) = missing
        && let Some(record) = who.record.clone()
        && (Some(who.id) == shown()
            || viewer_bodies::free_memory_kb().is_none_or(|free| free >= FREE_MEMORY_KB))
    {
        let (id, install, catalog) = (who.id, area.install.clone(), builder.catalog.clone());
        let task = AsyncComputeTaskPool::get().spawn(async move {
            dressing(id, || {
                viewer_bodies::make_player_look(&install, &catalog, &record)
            })
        });
        ahead.making = Some((who.clone(), task));
    }

    // Their rooms. Characters of the same class share one.
    let mut rooms: Vec<ViewAhead> = vec![];
    for view in wanted.iter().filter_map(|toon| room_view(&toon.class)) {
        if !rooms.contains(&view) {
            rooms.push(view);
        }
    }
    if ahead.views != rooms {
        views.set(rooms.clone());
        ahead.views = rooms;
    }
    if let Some(task) = &mut ahead.reading
        && let Some(read) = block_on(poll_once(task))
    {
        ahead.reading = None;
        ahead.effects.extend(read);
    }
    let unread: Vec<String> = ahead
        .views
        .iter()
        .filter_map(|view| Some(view.room.as_ref()?.to_ascii_lowercase()))
        .filter(|room| !ahead.effects.contains_key(room))
        .collect();
    if ahead.reading.is_none()
        && !unread.is_empty()
        && let Some(parsed) = parsed
    {
        let (install, parsed) = (area.install.clone(), parsed.0.clone());
        ahead.reading = Some(AsyncComputeTaskPool::get().spawn(async move {
            let read = unread.into_iter().map(|room| {
                let effects = effects_of(&install, &parsed, &room);
                viewer_bodies::fx::load_ahead(effects.iter().map(|(_, fx)| fx.clone()));
                (room, effects)
            });
            read.collect()
        }));
    }
}

/// What a frame does for the chosen character.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Step {
    Wait,
    /// Their body takes the place of the old one, as soon as it can be drawn.
    TakePlace,
    /// It has done so, and the camera goes to their room.
    Move,
}

/// How far the chosen character is.
#[derive(Clone, Copy, Debug, Default)]
struct Progress {
    /// Their body was told to take the old one's place.
    asked: bool,
    /// Their body is the one on show, or there is none.
    shown: bool,
    /// Their body is made, or it cannot be made.
    made: bool,
    /// Their room can be drawn.
    room: bool,
    waited: Duration,
}

fn step(progress: Progress) -> Step {
    let Progress {
        asked,
        shown,
        made,
        room,
        waited,
    } = progress;
    match asked {
        true if shown || waited >= GIVE_UP => Step::Move,
        true => Step::Wait,
        false if made && room || waited >= CHANGE_LIMIT => Step::TakePlace,
        false => Step::Wait,
    }
}

/// Changes to the character who was chosen. It runs before the bodies and the
/// camera are placed, so that one picture shows the old character in the old
/// room and the next one the new character in the new room.
pub(crate) fn change(
    mut commands: Commands,
    mut ahead: ResMut<Ahead>,
    players: Option<Res<TestPlayers>>,
    views: Res<ViewsAhead>,
    bodies: Query<(Has<Body>, Has<HeldLook>)>,
    mut game: ResMut<Game>,
    mut walk: Option<ResMut<viewer::Walk>>,
    mut light: ResMut<viewer_lighting::LightRoom>,
) {
    let Some(change) = ahead.changes.first() else {
        return;
    };
    let slot = players.as_deref().and_then(|p| p.slots.get(change.slot));
    let Some(slot) = slot.filter(|slot| active() && slot.record == change.record) else {
        // Character select was left, or its area was loaded again.
        ahead.changes.clear();
        return;
    };
    let on_show = |body| {
        bodies
            .get(body)
            .is_ok_and(|(is_body, held)| is_body && !held)
    };
    let here = shown_spot() == spot(&change.class);
    let next = step(Progress {
        asked: change.asked,
        shown: slot.body.is_none_or(on_show),
        made: slot.body.is_some() || ahead.failed.contains(&change.record),
        room: here || room_view(&change.class).is_none_or(|view| views.ready(&view)),
        waited: change.since.elapsed(),
    });
    match next {
        Step::Wait => {}
        Step::TakePlace => {
            game.menu.player = change.slot;
            commands.insert_resource(PlayerModelRequest);
            ahead.changes[0].asked = true;
        }
        Step::Move => {
            move_to_spot(&mut game, walk.as_deref_mut(), &change.class);
            light.0 = shown_room();
            eprintln!(
                "character select: the change took {:.0} ms",
                change.since.elapsed().as_secs_f32() * 1000.0
            );
            ahead.changes.remove(0);
        }
    }
}

#[cfg(test)]
mod tests {
    use viewer_area::area_stream::view_ahead::look_ahead;
    use viewer_lighting::LightRoom;

    use super::super::{ACTIVE, INBOX, SHOWN, SHOWN_SPOT, SPOTS, Spot, act, origin_tests};
    use super::*;

    fn listed(id: u32) -> Listed {
        Listed {
            id,
            name: format!("T{id}"),
            class: "jedi_knight".into(),
            record: None,
        }
    }

    #[test]
    fn the_nearest_characters_of_the_list_are_made_ready_first() {
        let list: Vec<Listed> = (1..=9).map(listed).collect();
        let ids = |chosen, before| -> Vec<u32> {
            let order = by_need(&list, chosen, before);
            order.iter().map(|toon| toon.id).collect()
        };
        assert_eq!(ids(Some(5), None), [5, 6, 4, 7]);
        assert_eq!(ids(Some(1), None), [1, 2, 3, 4]);
        assert_eq!(ids(Some(9), Some(9)), [9, 8, 7, 6]);
        // A change back is likely.
        assert_eq!(ids(Some(5), Some(9)), [5, 9, 6, 4]);
        // Nobody is on show, or someone who was deleted.
        assert_eq!(ids(None, None), [1, 2, 3, 4]);
        assert_eq!(ids(Some(42), Some(43)), [1, 2, 3, 4]);
        assert!(by_need(&[], Some(1), None).is_empty());
    }

    #[test]
    fn a_change_waits_for_the_body_and_the_room_but_not_for_ever() {
        let after = |seconds| Duration::from_secs(seconds);
        let chosen = Progress {
            waited: after(1),
            ..default()
        };
        assert_eq!(step(chosen), Step::Wait);
        let made = Progress {
            made: true,
            ..chosen
        };
        assert_eq!(step(made), Step::Wait);
        let room = Progress {
            room: true,
            ..chosen
        };
        assert_eq!(step(room), Step::Wait);
        assert_eq!(step(Progress { room: true, ..made }), Step::TakePlace);
        let late = Progress {
            waited: CHANGE_LIMIT,
            ..chosen
        };
        assert_eq!(step(late), Step::TakePlace);

        let asked = Progress {
            asked: true,
            ..late
        };
        assert_eq!(step(asked), Step::Wait);
        let shown = Progress {
            shown: true,
            ..asked
        };
        assert_eq!(step(shown), Step::Move);
        let lost = Progress {
            waited: GIVE_UP,
            ..asked
        };
        assert_eq!(step(lost), Step::Move);
    }

    #[test]
    fn of_several_clicks_only_the_last_one_counts() {
        let mut ahead = Ahead::default();
        let waiting = |ahead: &Ahead| -> Vec<usize> {
            ahead.changes.iter().map(|change| change.slot).collect()
        };
        ahead.choose("jedi_knight", 1, "one", Some(10));
        ahead.choose("jedi_knight", 2, "two", Some(11));
        assert_eq!(waiting(&ahead), [2]);
        // The second body is about to be shown, and gets its own room first.
        ahead.changes[0].asked = true;
        ahead.choose("jedi_knight", 3, "three", Some(12));
        ahead.choose("jedi_knight", 4, "four", Some(13));
        assert_eq!(waiting(&ahead), [2, 4]);
        assert_eq!(ahead.before, Some(10), "the one who is still on show");
    }

    #[test]
    fn a_body_made_ahead_gets_the_things_of_its_own_character() {
        let on_this_thread = || DRESSED.get();
        dressing(7, || {
            assert_eq!(being_dressed(), Some(7));
            assert!(dresses_for_select());
            dressing(8, || assert_eq!(being_dressed(), Some(8)));
            assert_eq!(being_dressed(), Some(7));
            let elsewhere = std::thread::spawn(on_this_thread).join().unwrap();
            assert_eq!(elsewhere, None);
            let hilt = crate::flash::built_saber::path().unwrap();
            assert!(hilt.parent().unwrap().ends_with("7"), "{}", hilt.display());
        });
        let broken = std::panic::catch_unwind(|| dressing(7, || panic!("on purpose")));
        assert!(broken.is_err());
        assert_eq!(on_this_thread(), None);
    }

    /// Who is on show belongs to the whole program, so the test below runs in
    /// a program of its own.
    #[test]
    fn a_character_and_their_room_change_in_the_same_picture() {
        let dir = std::env::temp_dir().join(format!("oh-change-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("game/Assets")).unwrap();
        let run = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--ignored", "--exact", "--nocapture"])
            .arg("charselect::ahead::tests::the_change_in_a_program_of_its_own")
            .env("OPENHERO_SETTINGS", dir.join("settings"))
            .env("OPENHERO_GAME_DIR", dir.join("game"))
            .output()
            .unwrap();
        let said = String::from_utf8_lossy(&run.stdout);
        let errors = String::from_utf8_lossy(&run.stderr);
        assert!(
            run.status.success() && said.contains("1 passed"),
            "{said}\n{errors}"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Character select with three characters, of three classes: the first is
    /// on show, the body of the second was made ahead, and no body can be made
    /// of the third.
    #[test]
    #[ignore = "a_character_and_their_room_change_in_the_same_picture runs it"]
    fn the_change_in_a_program_of_its_own() {
        let dir = input::settings_dir().unwrap();
        let classes = ["jedi_knight", "sith_warrior", "bounty_hunter"];
        let spots = classes.map(|class| {
            let at = Vec3::new(class.len() as f32 * 100.0, 0.0, 0.0);
            let spot = Spot {
                at,
                facing: Vec3::Z,
            };
            let mut spots = SPOTS.lock().unwrap();
            let spots = spots.get_or_insert_with(Default::default);
            spots.insert(class, Some(spot));
            spot
        });
        let toons: Vec<super::super::Toon> = (1..=3)
            .zip(classes)
            .map(|(id, class)| {
                let look = dir.join(format!("{id}.look"));
                std::fs::create_dir_all(&dir).unwrap();
                std::fs::write(&look, "body bfn\nslot chest 2041 1\n").unwrap();
                super::super::Toon {
                    class: class.into(),
                    look: Some(look),
                    played: u64::from(10 - id),
                    ..origin_tests::toon(id)
                }
            })
            .collect();
        for toon in &toons {
            super::super::save_to(&dir, toon);
        }
        // The second character has taken the chest piece off.
        let gear = crate::flash::outfitter::gear_path_of(Some(2)).unwrap();
        std::fs::write(gear, "hide_helmet 0\n").unwrap();
        super::super::set_listed(Some(&toons));
        *SHOWN.lock().unwrap() = Some(1);
        *SHOWN_SPOT.lock().unwrap() = Some(spots[0]);
        viewer::run_env::set("OPENHERO_CLASS", classes[0]);
        ACTIVE.store(true, std::sync::atomic::Ordering::Relaxed);

        let game_dir = std::env::var("OPENHERO_GAME_DIR").unwrap();
        let install = Arc::new(tor_vfs::Install::open(game_dir.as_ref()).unwrap());
        let record = |at: usize| toons[at].record().unwrap();
        crate::flash::worn_look::install_filter();
        let wears_chest = |id: u32| {
            dressing(id, || {
                let catalog = viewer::talk::PrototypeCatalog::default();
                let record = record(id as usize - 1);
                let look = viewer_bodies::player_appearance(&install, &catalog, &record);
                look.unwrap().slot("chest").is_some()
            })
        };
        assert!(wears_chest(1) && !wears_chest(2) && wears_chest(3));

        let mut app = App::new();
        app.add_plugins((
            MinimalPlugins,
            AssetPlugin::default(),
            viewer::look_swap::LookSwapPlugin,
            viewer::piece_ready::PieceReadyPlugin,
        ))
        .init_asset::<Mesh>()
        .init_asset::<Image>()
        .init_asset::<StandardMaterial>()
        .add_message::<AppExit>()
        .init_resource::<Ahead>()
        .init_resource::<ViewsAhead>()
        .init_resource::<LightRoom>()
        .init_resource::<viewer_area::area_stream::PendingPropMaterials>()
        .insert_resource(CharSelect {
            fed: true,
            ..default()
        })
        .insert_resource(crate::new_game(true))
        .insert_resource(viewer::AreaMaterials {
            install,
            library: viewer::materials::Library::with_budget(1_000),
            reported: 0,
            enabled: true,
            draw_distance: 150.0,
            prop_budget: 500,
            decode_budget: 24,
            counts: (0, 0, 0),
            cost: viewer::PassCost::default(),
            last_report: Instant::now(),
            decoding: default(),
            decoded: default(),
        })
        .insert_resource(TestBodyBuilder {
            catalog: default(),
            sets: default(),
            clip_names: None,
            library: viewer::materials::Library::with_budget(1_000),
        })
        .add_systems(
            Update,
            (
                act,
                (make_ready, change).chain(),
                crate::swap_player_model.run_if(resource_exists::<PlayerModelRequest>),
                look_ahead,
            )
                .chain(),
        );
        let world = app.world_mut();
        world.spawn((
            crate::MainCamera,
            Projection::Perspective(PerspectiveProjection::default()),
        ));
        let first = world
            .spawn((
                Body(crate::PLAYER),
                Visibility::Inherited,
                Transform::default(),
            ))
            .id();
        let second = world.spawn((Visibility::Hidden, Transform::default())).id();
        let slot = |at: usize, body| TestSlot {
            label: toons[at].name.clone(),
            record: record(at),
            body,
        };
        world.insert_resource(TestPlayers {
            slots: vec![slot(0, Some(first)), slot(1, Some(second))],
            active: Some(0),
        });

        // What one picture shows: the body, and the class whose room it is.
        let picture = |app: &mut App| -> (Entity, usize) {
            app.update();
            let world = app.world_mut();
            let mut bodies = world.query::<(Entity, &Body, &Visibility)>();
            let bodies: Vec<Entity> = bodies
                .iter(world)
                .filter(|(_, body, seen)| body.0 == crate::PLAYER && **seen != Visibility::Hidden)
                .map(|(body, ..)| body)
                .collect();
            assert_eq!(bodies.len(), 1);
            let spot = shown_spot().unwrap();
            let class = spots.iter().position(|one| *one == spot).unwrap();
            // The first room was named before this test began.
            let light = world.resource::<LightRoom>().0.clone();
            assert_eq!(light, (class > 0).then(|| room_of(classes[class])));
            (bodies[0], class)
        };
        let click = |name: &str| {
            INBOX.lock().unwrap().clear();
            let name = flash_hud::Value::String(name.into());
            assert!(super::super::take_command("cssGuiSelect", &[name]));
        };

        // The rooms of the others, and who cannot be made.
        let ready = |app: &App, class: &str| {
            let views = app.world().resource::<ViewsAhead>();
            views.ready(&room_view(class).unwrap())
        };
        let began = Instant::now();
        while !classes.iter().all(|class| ready(&app, class))
            || app.world().resource::<Ahead>().failed.is_empty()
        {
            assert!(began.elapsed() < Duration::from_secs(20));
            assert_eq!(picture(&mut app), (first, 0));
            std::thread::sleep(Duration::from_millis(1));
        }

        // Nothing here answers whether a body can be drawn, so the old one
        // stays for as long as it may, and in its own room.
        click("T2");
        let clicked = Instant::now();
        let mut pictures = vec![];
        while pictures.last() != Some(&(second, 1)) {
            assert!(clicked.elapsed() < Duration::from_secs(20));
            pictures.push(picture(&mut app));
            std::thread::sleep(Duration::from_millis(1));
        }
        assert_eq!(shown(), Some(2));
        let before = &pictures[..pictures.len() - 1];
        assert!(before.len() > 1 && before.iter().all(|one| *one == (first, 0)));
        assert!(clicked.elapsed() >= viewer::look_swap::SWAP_LIMIT);
        for _ in 0..5 {
            assert_eq!(picture(&mut app), (second, 1));
        }

        // The one without a body still gets their room, and at once.
        click("T3");
        let clicked = Instant::now();
        while picture(&mut app) != (second, 2) {
            assert!(clicked.elapsed() < CHANGE_LIMIT);
        }

        // Character select is left while a change waits.
        click("T1");
        app.update();
        super::super::leave_select();
        app.update();
        let ahead = app.world().resource::<Ahead>();
        assert!(!ahead.in_use() && ahead.failed.is_empty());
    }
}
