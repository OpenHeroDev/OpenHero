//! SWTOR's mission markers over NPCs: the NPC a held mission sends the
//! player to talk to ("Speak to Derrin Weller") carries the marker over its
//! head, purple for a class mission and gold for any other, as long as that
//! task is open, drawn with SWTOR's own picture for it.

use std::collections::{HashMap, HashSet};

use bevy::prelude::*;
use swtor_world::quests::{Mission, Objective};

use crate::{Game, QuestIndex};

/// What an NPC's marker says.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Marker {
    /// A held mission's open task is to talk to this NPC.
    Talk { class: bool },
}

/// The marker an NPC carries, from the tasks an interaction with it would
/// tick (`objectives`): one on the step its mission is at and not done yet.
/// A task its death also ticks (`kills`, "Defeat Flesh Raiders") is a foe to
/// fight, not someone to talk to, and SWTOR marks no foe overhead. A class
/// mission's marker wins over another's.
pub(crate) fn marker_for<'a>(
    objectives: &[Objective],
    kills: &[Objective],
    mission: impl Fn(usize) -> Option<&'a Mission>,
    log: &sim::quests::Log,
) -> Option<Marker> {
    let mut found = None;
    for o in objectives {
        if kills.contains(o) {
            continue;
        }
        let Some(m) = mission(o.mission) else {
            continue;
        };
        if m.hidden || log.step(m.id) != Some(o.step) {
            continue;
        }
        // A task with something to defeat names its foe's spawner to use
        // too ("Defeat Devotek" lists `devotek_armed`): no marker either.
        if m.tasks_at(o.step)
            .iter()
            .any(|t| t.key == o.key && !t.kills.is_empty())
        {
            continue;
        }
        if o.count > 0 && log.task_count(m.id, o.key) >= o.count {
            continue;
        }
        if m.class_quest {
            return Some(Marker::Talk { class: true });
        }
        found = Some(Marker::Talk { class: false });
    }
    found
}

impl Marker {
    /// SWTOR's picture for it: the purple story triangle with the green one
    /// inside for a class mission, the gold for any other. The game's
    /// overhead effects (`art/fx/fxspec/worlddesign/quests/icon_overhead_*`)
    /// draw these over the NPC's `nameplate` bone.
    fn picture(self) -> &'static str {
        match self {
            Marker::Talk { class: true } => {
                "/resources/art/fx/texture/symbol/quest_icon_story_complete.dds"
            }
            Marker::Talk { class: false } => {
                "/resources/art/fx/texture/symbol/quest_icon_complete.dds"
            }
        }
    }
}

/// How wide the marker is, in metres.
const MARKER_SIZE: f32 = 0.48;

/// One marker on show: the quad and the body it stands over.
#[derive(Component)]
pub(crate) struct MarkerQuad {
    over: Entity,
}

/// The markers on show, by the NPC's spawner name, and each marker's
/// material once its picture is read.
#[derive(Resource, Default)]
pub(crate) struct MissionMarkers {
    shown: HashMap<String, (Marker, Entity)>,
    materials: HashMap<Marker, Option<Handle<StandardMaterial>>>,
    quad: Option<Handle<Mesh>>,
}

/// Puts each marker over its NPC once the NPC is dressed, and takes it off
/// when the task is done. None show while a conversation plays.
#[allow(clippy::too_many_arguments)]
pub(crate) fn sync_mission_markers(
    mut commands: Commands,
    game: Res<Game>,
    mut index: ResMut<QuestIndex>,
    install: Option<Res<viewer::SharedInstall>>,
    mut markers: ResMut<MissionMarkers>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    mut images: ResMut<Assets<Image>>,
    bodies: Query<(
        Entity,
        &viewer_bodies::SkinnedBody,
        &GlobalTransform,
        &Visibility,
    )>,
    aliases: Option<Res<viewer_bodies::SpeakerAliases>>,
    mut since_talk: Local<u8>,
) {
    // For a few frames after a conversation closes its "speak to" task has
    // not ticked yet (`story::follow_conversations` does that after it).
    if game.talk.is_some() {
        *since_talk = 4;
    }
    let talking = *since_talk > 0;
    *since_talk = since_talk.saturating_sub(1);
    let mut wanted: HashMap<&str, (Marker, Vec3)> = HashMap::new();
    if !talking && let Some(missions) = index.loaded() {
        for npc in game.npcs.iter().filter(|n| !n.phased_out) {
            if let Some(marker) = marker_for(
                missions.talks(&npc.record),
                missions.kills(&npc.record),
                |i| missions.by_index(i),
                &game.world.quests,
            ) {
                wanted.insert(npc.name.as_str(), (marker, crate::to_bevy(npc.position)));
            }
        }
    }
    markers.shown.retain(|name, (marker, quad)| {
        let keep = wanted.get(name.as_str()).map(|w| w.0) == Some(*marker);
        if !keep {
            commands.entity(*quad).try_despawn();
        }
        keep
    });
    let Some(install) = install else {
        return;
    };
    for (name, (marker, at)) in wanted {
        if markers.shown.contains_key(name) {
            continue;
        }
        // Not dressed yet: the next frame looks again. A look placed twice
        // at one spot is drawn under the first spawner's name. Of the bodies
        // drawn under that name, the one shown standing nearest the NPC's
        // spawner: another spawner's body drawn under the same name (the
        // Sith Warrior's other Overseer Tremels, hidden by phasing) put the
        // marker beside him.
        let drawn_as = aliases
            .as_ref()
            .and_then(|a| a.0.get(name))
            .map_or(name, String::as_str);
        let Some((body, _, _, _)) = bodies
            .iter()
            .filter(|(_, skinned, _, _)| skinned.spawner.as_deref() == Some(drawn_as))
            .min_by(|a, b| {
                let rank = |(_, _, place, shown): &(
                    Entity,
                    &viewer_bodies::SkinnedBody,
                    &GlobalTransform,
                    &Visibility,
                )| {
                    let hidden = matches!(**shown, Visibility::Hidden);
                    (hidden, place.translation().distance(at))
                };
                let (ha, da) = rank(a);
                let (hb, db) = rank(b);
                ha.cmp(&hb).then(da.total_cmp(&db))
            })
        else {
            continue;
        };
        // Upright over the body, above its name, where the game hangs its
        // `nameplate` effects: the `NamePlate` bone itself hangs from the
        // hips and swings aside with a pose (Overseer Tremel's arms-crossed
        // stance put the marker about 2 m off him).
        let over = body;
        let Some(material) = markers
            .materials
            .entry(marker)
            .or_insert_with(|| {
                let picture = install
                    .0
                    .read(marker.picture())
                    .and_then(Result::ok)
                    .ok_or_else(|| "not in the install".to_string())
                    .and_then(|bytes| viewer::dds::image(&bytes));
                match picture {
                    Ok(image) => Some(materials.add(StandardMaterial {
                        base_color_texture: Some(images.add(image)),
                        alpha_mode: AlphaMode::Blend,
                        unlit: true,
                        double_sided: true,
                        cull_mode: None,
                        ..default()
                    })),
                    Err(why) => {
                        warn!("mission marker: {}: {why}", marker.picture());
                        None
                    }
                }
            })
            .clone()
        else {
            continue;
        };
        let quad = markers
            .quad
            .get_or_insert_with(|| meshes.add(Rectangle::new(MARKER_SIZE, MARKER_SIZE)))
            .clone();
        let entity = commands
            .spawn((
                Mesh3d(quad),
                MeshMaterial3d(material),
                Transform::default(),
                Visibility::Hidden,
                bevy::light::NotShadowCaster,
                MarkerQuad { over },
            ))
            .id();
        info!("mission marker: {marker:?} over {name}");
        markers.shown.insert(name.to_string(), (marker, entity));
    }
}

/// How near the player a band a step brings in must stand to come in
/// fighting (an estimate: the cavern's band stands about 20 m from Callef).
const ENGAGE_ON_SHOW_CM: i64 = 4000;

/// SWTOR's phasing: the spawners a mission's steps show or hide come and go
/// with the player's step (Benor Unaw captured, then freed; Derrin Weller
/// gone once the Gnarls call comes; Callef's band only while you hunt it).
/// Worked out again when the log, the area's NPCs or its foes change. A
/// hidden NPC's body is hidden and it can't be talked to; a hidden foe is
/// parked out of the fight (`Game::phased_units`): nothing targets it, it
/// doesn't fight and its death can't count, until a step shows it again.
/// A conversation keeps its cast as it is until it closes.
pub(crate) fn apply_phasing(
    mut game: ResMut<Game>,
    mut index: ResMut<QuestIndex>,
    mut bodies: Query<(
        Entity,
        Option<&viewer_bodies::SkinnedBody>,
        Option<&viewer_bodies::Body>,
        &mut Visibility,
    )>,
    aliases: Option<Res<viewer_bodies::SpeakerAliases>>,
    mut last: Local<Option<(sim::quests::Log, usize, usize, usize)>>,
    mut hidden: Local<HashSet<String>>,
    mut ours: Local<HashSet<Entity>>,
) {
    let Some(missions) = index.loaded() else {
        return;
    };
    let g = &mut *game;
    let aliased = aliases.as_ref().map_or(0, |a| a.0.len());
    let same = last.as_ref().is_some_and(|(log, n, f, a)| {
        *log == g.world.quests && *n == g.npcs.len() && *f == g.foe_spawners.len() && *a == aliased
    });
    if !same {
        let log = g.world.quests.clone();
        for npc in &mut g.npcs {
            npc.phased_out = missions.phase(&npc.record, &log) == Some(false);
        }
        // `OPENHERO_PHASE_LOG=<text>`: each NPC whose spawner holds the text,
        // shown or hidden, each time phasing is worked out.
        if let Ok(wanted) = std::env::var("OPENHERO_PHASE_LOG") {
            for npc in g.npcs.iter().filter(|n| n.record.contains(wanted.as_str())) {
                info!(
                    "phase: {} {}",
                    npc.record,
                    if npc.phased_out { "hidden" } else { "shown" }
                );
            }
        }
        // A body knows only its spawner's short name, which unrelated
        // spawners share ("guardian"), and one look placed twice at one
        // spot is drawn once under the first spawner's name (Overseer
        // Tremel's office spawner beside his talking one): hide a body
        // only when every NPC drawn by it is phased out.
        let body = |name: &str| -> String {
            aliases
                .as_ref()
                .and_then(|a| a.0.get(name))
                .cloned()
                .unwrap_or_else(|| name.to_string())
        };
        let shown: HashSet<String> = g
            .npcs
            .iter()
            .filter(|n| !n.phased_out)
            .map(|n| body(&n.name))
            .collect();
        *hidden = g
            .npcs
            .iter()
            .filter(|n| n.phased_out)
            .map(|n| body(&n.name))
            .filter(|b| !shown.contains(b))
            .collect();
        let out = |id: &play::EntityId| {
            g.foe_spawners.get(id).is_some_and(|(spawner, encounter)| {
                missions.phase(spawner, &log) == Some(false)
                    || encounter
                        .as_deref()
                        .is_some_and(|e| missions.phase(e, &log) == Some(false))
            })
        };
        // Park the foes a step hides, and bring back the ones it shows.
        let (park, keep): (Vec<sim::Unit>, Vec<sim::Unit>) = std::mem::take(&mut g.world.units)
            .into_iter()
            .partition(|u| u.id != crate::PLAYER && out(&u.id));
        let (stay, back): (Vec<sim::Unit>, Vec<sim::Unit>) = std::mem::take(&mut g.phased_units)
            .into_iter()
            .partition(|u| out(&u.id));
        // A band a step brings in to be fought near the player comes in
        // fighting (Callef's raiders as "Defeat Flesh Raider Predators"
        // starts): the game's encounter scripts set it on the player.
        let player_at = g.world.unit(crate::PLAYER).map(|u| u.position);
        let mut back = back;
        for u in &mut back {
            let near = player_at.is_some_and(|p| {
                let d = [0, 1, 2].map(|i| i64::from(u.position[i] - p[i]));
                d.iter().map(|x| x * x).sum::<i64>() <= ENGAGE_ON_SHOW_CM.pow(2)
            });
            let target = g
                .foe_spawners
                .get(&u.id)
                .is_some_and(|(spawner, encounter)| {
                    missions.current_kill_target(&log, spawner)
                        || encounter
                            .as_deref()
                            .is_some_and(|e| missions.current_kill_target(&log, e))
                });
            if near
                && target
                && let Some(brain) = u.brain.as_mut()
            {
                brain.add_threat(crate::PLAYER, 1);
            }
        }
        g.world.units = keep;
        g.world.units.extend(back);
        g.phased_units = stay;
        g.phased_units.extend(park);
        let parked: HashSet<play::EntityId> = g.phased_units.iter().map(|u| u.id).collect();
        for u in &mut g.world.units {
            if u.target.is_some_and(|t| parked.contains(&t)) {
                u.target = None;
            }
        }
        if g.soft.current.is_some_and(|t| parked.contains(&t)) {
            g.soft.current = None;
            g.soft.locked = false;
        }
        if !hidden.is_empty() || !parked.is_empty() {
            let mut some: Vec<&str> = hidden.iter().map(String::as_str).take(6).collect();
            some.sort_unstable();
            info!(
                "phasing: {} hidden, {} foes parked by the player's missions ({}, …)",
                hidden.len(),
                parked.len(),
                some.join(", ")
            );
        }
        *last = Some((log, g.npcs.len(), g.foe_spawners.len(), aliased));
    }
    if g.talk.is_some() {
        return;
    }
    let parked: HashSet<play::EntityId> = g.phased_units.iter().map(|u| u.id).collect();
    for (entity, skinned, unit, mut shown) in &mut bodies {
        let named = skinned
            .and_then(|s| s.spawner.as_deref())
            .is_some_and(|name| hidden.contains(name));
        let foe = unit.is_some_and(|b| parked.contains(&b.0));
        if named || foe {
            if *shown != Visibility::Hidden {
                *shown = Visibility::Hidden;
            }
            ours.insert(entity);
        } else if ours.remove(&entity) {
            *shown = Visibility::Inherited;
        }
    }
}

/// Arrival tasks, which the game's server finishes from its own triggers:
/// a taxi ride landing where a task's event says ("Take a Speeder to the
/// Gnarls": `hook_take_a_transport_to_the_gnarls`, done at the Gnarls
/// Outpost terminal), and entering the interior a task points to ("Secure
/// the Gnarls Cavern": the cave's map page). The overworld page is not a
/// place to arrive at: a task pointing there waits for its event. Looked at
/// again whenever the page or the log changes, so a step that starts with
/// the player already inside is done too.
#[cfg(feature = "flash_hud")]
pub(crate) fn arrive_on_pages(
    mut game: ResMut<Game>,
    mut index: ResMut<QuestIndex>,
    overlay: Option<Res<crate::flash::Overlay>>,
    mut last: Local<Option<(u64, sim::quests::Log)>>,
) {
    if let Some(missions) = index.loaded()
        && let Some(terminal) = crate::taxi::take_arrival()
    {
        let g = &mut *game;
        let changes = missions.record_transport(&mut g.world.quests, &terminal);
        if !changes.is_empty() {
            info!("missions: a taxi landed at {terminal}");
            crate::combat_input::report_mission_changes(g, missions, changes);
            crate::story::save_quests(g);
        }
    }
    let Some((page, interior)) = overlay.and_then(|o| o.map_page_id()) else {
        return;
    };
    if game.talk.is_some()
        || last
            .as_ref()
            .is_some_and(|(p, log)| *p == page && *log == game.world.quests)
    {
        return;
    }
    let Some(missions) = index.loaded() else {
        return;
    };
    let g = &mut *game;
    if interior {
        let changes = missions.record_arrival(&mut g.world.quests, page);
        if !changes.is_empty() {
            info!("missions: arrived on map page {page:016x}");
            crate::combat_input::report_mission_changes(g, missions, changes);
            crate::story::save_quests(g);
        }
    }
    *last = Some((page, g.world.quests.clone()));
}

/// Keeps each marker over its NPC's head, facing the camera.
pub(crate) fn face_mission_markers(
    cameras: Query<&GlobalTransform, With<viewer::MainCamera>>,
    places: Query<&GlobalTransform, Without<MarkerQuad>>,
    mut quads: Query<(&MarkerQuad, &mut Transform, &mut Visibility)>,
) {
    let Ok(eye) = cameras.single() else {
        return;
    };
    for (quad, mut at, mut shown) in &mut quads {
        let Ok(over) = places.get(quad.over) else {
            *shown = Visibility::Hidden;
            continue;
        };
        let (scale, _, feet) = over.to_scale_rotation_translation();
        let centre = feet
            + Vec3::Y
                * (viewer_bodies::fx::NAMEPLATE_HEIGHT + viewer_bodies::fx::ABOVE_NAMEPLATE)
                * scale.y;
        // Square on to the camera, tilting with it, as SWTOR's billboard
        // particle (`OrientationAxis=XYZ`) does.
        *at = Transform::from_translation(centre)
            .looking_at(centre - (eye.translation() - centre), Vec3::Y);
        *shown = Visibility::Inherited;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mission(id: u64, class: bool) -> Mission {
        Mission {
            id,
            class_quest: class,
            ..Default::default()
        }
    }

    fn talk(mission: usize, step: i64) -> Objective {
        Objective {
            mission,
            step,
            key: 7,
            count: 1,
        }
    }

    #[test]
    fn the_npc_a_held_step_sends_you_to_carries_the_marker() {
        let missions = [mission(10, true), mission(20, false)];
        let at = |i: usize| missions.get(i);
        let mut log = sim::quests::Log::default();
        log.take(10);
        log.set_step(10, 2);
        // Its mission is at another step, or not held: no marker.
        assert_eq!(marker_for(&[talk(0, 3)], &[], at, &log), None);
        assert_eq!(marker_for(&[talk(1, 2)], &[], at, &log), None);
        assert_eq!(
            marker_for(&[talk(0, 2)], &[], at, &log),
            Some(Marker::Talk { class: true })
        );
        // Spoken to: the task is done and the marker goes.
        log.add_task(10, 7, 1);
        assert_eq!(marker_for(&[talk(0, 2)], &[], at, &log), None);
    }

    #[test]
    fn a_class_mission_marker_wins_and_hidden_missions_show_none() {
        let mut hidden = mission(30, false);
        hidden.hidden = true;
        let missions = [mission(10, true), mission(20, false), hidden];
        let at = |i: usize| missions.get(i);
        let mut log = sim::quests::Log::default();
        for id in [10, 20, 30] {
            log.take(id);
            log.set_step(id, 1);
        }
        assert_eq!(
            marker_for(&[talk(1, 1), talk(0, 1)], &[], at, &log),
            Some(Marker::Talk { class: true })
        );
        assert_eq!(
            marker_for(&[talk(1, 1)], &[], at, &log),
            Some(Marker::Talk { class: false })
        );
        assert_eq!(marker_for(&[talk(2, 1)], &[], at, &log), None);
    }

    #[test]
    fn a_foe_a_task_has_you_defeat_carries_no_marker() {
        let missions = [mission(10, true)];
        let at = |i: usize| missions.get(i);
        let mut log = sim::quests::Log::default();
        log.take(10);
        log.set_step(10, 4);
        // "Defeat Flesh Raiders" lists the raiders both to kill and to use.
        assert_eq!(marker_for(&[talk(0, 4)], &[talk(0, 4)], at, &log), None);
        assert_eq!(
            marker_for(&[talk(0, 4)], &[], at, &log),
            Some(Marker::Talk { class: true })
        );
        // "Defeat Devotek" names his spawner to use, but its task has him
        // to kill (by his npc record, not the spawner the marker asks for).
        let mut duel = mission(10, true);
        duel.steps = vec![swtor_world::quests::MissionStep {
            branch: 1,
            number: 4,
            tasks: vec![swtor_world::quests::MissionTask {
                key: 7,
                count: 1,
                kills: vec![99],
                ..Default::default()
            }],
            ..Default::default()
        }];
        let duels = [duel];
        let at = |i: usize| duels.get(i);
        assert_eq!(marker_for(&[talk(0, 4)], &[], at, &log), None);
    }
}
