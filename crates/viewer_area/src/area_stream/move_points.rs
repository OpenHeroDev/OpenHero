//! The move points an area's rooms place for their spawners, and the characters
//! a script sends to them ("Use Move Point").
//!
//! A move point is a child instance of a spawner. It carries a number of its
//! own, and a script names that number. Every placed copy of a spawner has its
//! own points, so each of the caged Padawans on Tython runs off another way.

use std::collections::HashMap;

use bevy::prelude::*;
use fmt_swtor::area::{Instance, Prop};
use fmt_swtor::math::Quat as Turn;
use swtor_world::spawners::{GR2_TO_METRES, Spawner, SpawnerKind, world_transform};
use viewer_bodies::{Body, NpcLocomotion, NpcSpawner, SkinnedBody};

use super::NpcPatrol;
use crate::Game;

/// The asset every move point is an instance of.
const MOVE_POINT: &str = "\\engine\\move_point.spn_mov";
/// The property that holds a move point's number, counted from 1.
const POINT_NUMBER: u32 = 0xa812_0517;

/// Where the area data puts the spawner a body was made for, in centimetres.
/// It tells the placed copies of one record apart, also after they have moved.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
pub struct NpcPlace(pub [i32; 3]);

impl NpcPlace {
    /// The place of `spawner`, as its [`viewer::Npc`] has it.
    pub fn of(spawner: &Spawner) -> Self {
        Self(place_of(spawner.position))
    }
}

fn place_of(at: [f32; 3]) -> [i32; 3] {
    viewer::from_bevy(Vec3::from(at)).map(|x| x.round() as i32)
}

/// One of a spawner's move points.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MovePoint {
    pub number: i32,
    /// Where it is, in metres.
    pub position: [f32; 3],
    /// The way it faces, as a spawner's own turn does.
    pub turn: Turn,
}

/// A placed spawner and its move points.
#[derive(Debug, Clone, PartialEq)]
pub struct SpawnerPoints {
    /// The spawner's record, or its encounter's.
    pub spawner: String,
    /// The characters the spawner makes, by record.
    pub npcs: Vec<String>,
    /// Where the spawner stands, in metres.
    pub position: [f32; 3],
    pub points: Vec<MovePoint>,
}

impl SpawnerPoints {
    /// The point with this number.
    pub fn point(&self, number: i32) -> Option<&MovePoint> {
        self.points.iter().find(|point| point.number == number)
    }

    fn is_meant_by(&self, target: &str) -> bool {
        self.spawner.eq_ignore_ascii_case(target)
            || self.npcs.iter().any(|npc| npc.eq_ignore_ascii_case(target))
    }

    fn away_from(&self, at: [f32; 3]) -> f32 {
        Vec3::from(self.position).distance_squared(Vec3::from(at))
    }
}

/// The spawners of the current area that have move points.
#[derive(Resource, Default)]
pub struct AreaMovePoints(pub Vec<SpawnerPoints>);

impl AreaMovePoints {
    /// The placed spawners an action on `target` means: all of them, or the
    /// one nearest to `near`.
    pub fn of(&self, target: &str, near: Option<[f32; 3]>) -> Vec<&SpawnerPoints> {
        let mut meant: Vec<&SpawnerPoints> = self
            .0
            .iter()
            .filter(|spawner| spawner.is_meant_by(target))
            .collect();
        if let Some(at) = near {
            meant.sort_by(|a, b| a.away_from(at).total_cmp(&b.away_from(at)));
            meant.truncate(1);
        }
        meant
    }
}

/// The move points in one room's instances: the path and place of the spawner
/// each belongs to, with its points.
fn points_in_room(
    assets: &HashMap<u64, &str>,
    instances: &[Instance],
) -> Vec<(String, [f32; 3], Vec<MovePoint>)> {
    let is_point = |inst: &&Instance| {
        assets
            .get(&inst.asset)
            .is_some_and(|path| path.eq_ignore_ascii_case(MOVE_POINT))
    };
    let mut points: Vec<&Instance> = instances.iter().filter(is_point).collect();
    if points.is_empty() {
        return Vec::new();
    }
    points.sort_by_key(|inst| inst.id);
    let objects: HashMap<u64, &Instance> = instances.iter().map(|i| (i.id, i)).collect();
    let place = |id| {
        world_transform(&objects, id).map(|(at, turn)| ((at * GR2_TO_METRES).to_array(), turn))
    };
    let mut of_spawner: Vec<(u64, Vec<MovePoint>)> = Vec::new();
    for inst in points {
        let Some(parent) = inst.parent().filter(|p| *p != 0) else {
            continue;
        };
        let Some((position, turn)) = place(inst.id) else {
            continue;
        };
        let known = match of_spawner.iter().position(|(id, _)| *id == parent) {
            Some(known) => known,
            None => {
                of_spawner.push((parent, Vec::new()));
                of_spawner.len() - 1
            }
        };
        let own = &mut of_spawner[known].1;
        // Every point of the game has a number. Without one, the order counts.
        let number = inst.props.iter().find_map(|(id, value)| match value {
            Prop::Int(number) if *id == POINT_NUMBER => Some(*number),
            _ => None,
        });
        own.push(MovePoint {
            number: number.unwrap_or(own.len() as i32 + 1),
            position,
            turn,
        });
    }
    of_spawner
        .into_iter()
        .filter_map(|(id, points)| {
            let path = assets.get(&objects.get(&id)?.asset)?;
            Some((path.to_string(), place(id)?.0, points))
        })
        .collect()
}

/// Reads the move points of every room. `spawners` is the area's own list, and
/// `npcs_of` names the characters a spawner makes.
pub fn area_move_points(
    parsed: &swtor_world::areas::ParsedArea,
    spawners: &[Spawner],
    mut npcs_of: impl FnMut(&Spawner) -> Vec<String>,
) -> Vec<SpawnerPoints> {
    let assets = parsed.area.asset_map();
    let mut out = Vec::new();
    for (_, instances) in &parsed.rooms {
        let Some(Ok(instances)) = instances else {
            continue;
        };
        for (path, position, points) in points_in_room(&assets, instances) {
            let place = place_of(position);
            // An event's spawner is not in the list while the event is off.
            let Some(spawner) = spawners.iter().find(|spawner| {
                spawner.kind == SpawnerKind::Creature
                    && spawner.path == path
                    && place_of(spawner.position) == place
            }) else {
                continue;
            };
            out.push(SpawnerPoints {
                spawner: spawner.fqn.clone(),
                npcs: npcs_of(spawner),
                position,
                points,
            });
        }
    }
    out
}

/// Remembers how a character stood before a script sent it to a move point.
/// It stands there again once a script has taken it out of the area.
#[derive(Component)]
pub struct LeftPlace {
    home: Transform,
    /// The route it walked until then.
    route: Option<NpcPatrol>,
}

/// The bodies a script can send to a move point.
pub type Movable<'a> = (
    Entity,
    &'a NpcPlace,
    &'a NpcSpawner,
    Has<Body>,
    Has<LeftPlace>,
);

/// One request of a script: the characters `target` names go to their own
/// move point with this number.
pub struct ToPoint<'a> {
    pub target: &'a str,
    pub point: &'a str,
    /// Only the copy nearest to this place goes.
    pub near: Option<[f32; 3]>,
}

/// Sends the characters a script names to their move points. A character needs
/// no route of its own for it. Writes a log line for each one that cannot go.
pub fn send_to_points<'a>(
    commands: &mut Commands,
    game: &Game,
    areas: Option<&AreaMovePoints>,
    request: &ToPoint,
    bodies: impl Iterator<Item = (Entity, &'a NpcPlace, &'a NpcSpawner, bool, bool)>,
) {
    let ToPoint {
        target,
        point,
        near,
    } = *request;
    let number = point.trim().parse::<i32>().unwrap_or(1).max(1);
    let meant = areas.map(|a| a.of(target, near)).unwrap_or_default();
    if meant.is_empty() {
        info!("hydra_move: no spawner of {target} has a move point");
        return;
    }
    let bodies: Vec<_> = bodies.collect();
    for spawner in meant {
        // The copy that is meant may have no points at all.
        let nearer = near.and_then(|at| {
            let own = spawner.away_from(at);
            game.npcs
                .iter()
                .filter(|npc| npc.record.eq_ignore_ascii_case(&spawner.spawner))
                .map(|npc| viewer::to_bevy(npc.position))
                .find(|other| other.distance_squared(Vec3::from(at)) + 1.0 < own)
        });
        if let Some(other) = nearer {
            info!("hydra_move: the {target} at {other:.1} has no move point");
            continue;
        }
        let Some(&MovePoint { position, turn, .. }) = spawner.point(number) else {
            info!(
                "hydra_move: {} at {:.1?} has no move point {number}",
                spawner.spawner, spawner.position
            );
            continue;
        };
        let place = place_of(spawner.position);
        let body = bodies.iter().find(|(_, own, record, ..)| {
            own.0 == place && record.0.eq_ignore_ascii_case(&spawner.spawner)
        });
        let Some(&(entity, _, record, fights, moved)) = body else {
            info!(
                "hydra_move: {} at {:.1?} has no body to walk to move point {number}",
                spawner.spawner, spawner.position
            );
            continue;
        };
        if fights {
            info!(
                "hydra_move: {} at {:.1?} can fight, and those do not walk to move points yet",
                spawner.spawner, spawner.position
            );
            continue;
        }
        info!(
            "hydra_move: {} at {:.1?} goes to move point {number} at {position:.1?}",
            spawner.spawner, spawner.position
        );
        let record = record.0.clone();
        commands.queue(move |world: &mut World| {
            let Ok(mut npc) = world.get_entity_mut(entity) else {
                return;
            };
            let Some(home) = npc.get::<Transform>().copied() else {
                return;
            };
            // It runs (inferred). The Padawans have five seconds for 40 to 67 m.
            let from = home.translation.to_array();
            let mut leg = NpcPatrol::single_destination(record, from, position, false);
            leg.face = Some(viewer::model::npc_spawn_rotation(turn));
            let route = npc.take::<NpcPatrol>();
            if !moved {
                npc.insert(LeftPlace { home, route });
            }
            npc.insert((leg, NpcLocomotion::default()));
        });
    }
}

/// Puts a character that went to a move point back where the area places it,
/// once it is out of the area. Whoever shows it again finds it at home.
pub fn return_hidden_to_places(
    mut commands: Commands,
    game: Res<Game>,
    mut moved: Query<
        (
            Entity,
            &NpcPlace,
            &NpcSpawner,
            &mut LeftPlace,
            &mut Transform,
            &mut NpcLocomotion,
        ),
        With<SkinnedBody>,
    >,
) {
    for (entity, place, record, mut left, mut stands, mut walk) in &mut moved {
        let away = game
            .npcs
            .iter()
            .any(|npc| npc.phased_out && npc.position == place.0 && npc.record == record.0);
        if !away {
            continue;
        }
        *stands = left.home;
        walk.moving = false;
        let mut npc = commands.entity(entity);
        npc.remove::<LeftPlace>();
        match left.route.take() {
            Some(mut route) => {
                route.motion = viewer::collision::Motion {
                    feet: viewer::bevy_to_area(left.home.translation),
                    ..Default::default()
                };
                npc.insert(route);
            }
            None => {
                npc.remove::<NpcPatrol>();
            }
        }
    }
}

/// How far a body is from the place of its spawner before it counts as being
/// somewhere else, in centimetres.
const AWAY_CM: i64 = 50;
/// How far a body goes before its place is noted again, in centimetres.
const NOTED_EVERY_CM: i64 = 20;

fn apart_squared(a: [i32; 3], b: [i32; 3]) -> i64 {
    (0..3)
        .map(|i| (i64::from(a[i]) - i64::from(b[i])).pow(2))
        .sum()
}

/// Notes where the characters are who walk or whom a script sent somewhere
/// (`viewer::Npc::stands`). The player talks to them and points at them there,
/// and not at the place their spawner has.
#[allow(clippy::type_complexity)]
pub fn note_where_npcs_stand(
    mut game: ResMut<Game>,
    moved: Query<
        (Entity, &NpcPlace, &NpcSpawner, &Transform),
        (Without<Body>, Changed<Transform>),
    >,
    bodies: Query<(), (With<NpcPlace>, Without<Body>)>,
    mut known: Local<HashMap<Entity, (usize, [i32; 3])>>,
) {
    // A scene moves its cast about, and puts them back when it closes.
    if game.talk.is_some() {
        return;
    }
    // Whoever has no body any more gets the next one at their own place. The
    // body of one who fights is followed by the fight.
    known.retain(|entity, (index, place)| {
        let there = bodies.contains(*entity);
        let stands = |npc: &viewer::Npc| npc.position == *place && npc.stands.is_some();
        if !there && game.npcs.get(*index).is_some_and(stands) {
            game.npcs[*index].stands = None;
        }
        there
    });
    for (entity, place, record, at) in &moved {
        let is_it = |npc: &viewer::Npc| {
            npc.position == place.0 && npc.record.eq_ignore_ascii_case(&record.0)
        };
        let index = match known.get(&entity) {
            Some((index, _)) if game.npcs.get(*index).is_some_and(is_it) => *index,
            _ => {
                let Some(index) = game.npcs.iter().position(is_it) else {
                    continue;
                };
                known.insert(entity, (index, place.0));
                index
            }
        };
        let now = place_of(at.translation.to_array());
        let away = apart_squared(now, place.0) > AWAY_CM.pow(2);
        let before = game.npcs[index].stands;
        let news = match before {
            Some(before) => !away || apart_squared(now, before) > NOTED_EVERY_CM.pow(2),
            None => away,
        };
        if news {
            game.npcs[index].stands = away.then_some(now);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fmt_swtor::area::{PARENT, POSITION, ROTATION};

    const CAPTIVE: &str = "\\spn\\test\\captive.spn_c";

    fn placed(id: u64, asset: u64, at: [f32; 3], more: Vec<(u32, Prop)>) -> Instance {
        let mut props = vec![(POSITION, Prop::Vec3(at))];
        props.extend(more);
        Instance { id, asset, props }
    }

    /// A point stands in its spawner's own frame, and its number is its own:
    /// the second spawner's only point is number 3.
    #[test]
    fn move_points_belong_to_the_placed_spawner() {
        let assets = HashMap::from([(1, CAPTIVE), (2, MOVE_POINT), (3, "\\art\\cage.gr2")]);
        let child = |parent, number| {
            vec![
                (PARENT, Prop::Long(parent)),
                (POINT_NUMBER, Prop::Int(number)),
            ]
        };
        let instances = vec![
            placed(12, 2, [0.0, 0.0, 2.0], child(10, 2)),
            placed(10, 1, [1.0, 0.0, 0.0], vec![]),
            placed(
                11,
                1,
                [5.0, 0.0, 0.0],
                vec![(ROTATION, Prop::Vec3([0.0, 180.0, 0.0]))],
            ),
            placed(13, 2, [0.0, 0.0, 1.0], child(10, 1)),
            placed(14, 2, [0.0, 0.0, 1.0], child(11, 3)),
            placed(15, 3, [0.0; 3], vec![]),
        ];
        let read: Vec<SpawnerPoints> = points_in_room(&assets, &instances)
            .into_iter()
            .map(|(path, position, points)| {
                assert_eq!(path, CAPTIVE);
                SpawnerPoints {
                    spawner: "spn.test.captive".into(),
                    npcs: vec!["npc.test.captive".into()],
                    position,
                    points,
                }
            })
            .collect();
        let near = |at: Option<&MovePoint>, wanted: [f32; 3]| {
            at.is_some_and(|at| Vec3::from(at.position).distance(Vec3::from(wanted)) < 0.01)
        };
        let points = AreaMovePoints(read);
        assert_eq!(points.of("npc.test.captive", None).len(), 2);
        assert!(points.of("npc.test.other", None).is_empty());

        let first = points.of("npc.test.captive", Some([12.0, 0.0, 0.0]));
        assert_eq!(first.len(), 1);
        assert!(near(first[0].point(1), [10.0, 0.0, 10.0]));
        assert!(near(first[0].point(2), [10.0, 0.0, 20.0]));
        assert_eq!(first[0].point(3), None);

        let second = points.of("spn.test.captive", Some([49.0, 0.0, 0.0]));
        assert!(near(second[0].point(3), [50.0, 0.0, -10.0]));
        assert_eq!(second[0].point(1), None);
        // It faces the way its spawner is turned.
        let turned = second[0].point(3).expect("the point").turn;
        let faces = viewer::model::npc_spawn_rotation(turned) * Vec3::Z;
        assert!(faces.distance(Vec3::Z) < 0.01, "{faces}");
    }

    /// Only the captive of the opened cage walks, and it has no route before.
    #[test]
    fn a_character_without_a_route_goes_to_its_own_point() {
        let mut world = World::new();
        let mut game = crate::config::new_game(false);
        let homes = [[10.0, 0.0, 0.0], [50.0, 0.0, 0.0]];
        let bodies = homes.map(|at| {
            game.npcs.push(viewer::Npc {
                name: "captive".into(),
                record: "spn.test.captive".into(),
                position: place_of(at),
                conversation: None,
                screen_name: None,
                phased_out: false,
                vendor_packages: vec![],
                vendor_repair: false,
                encounter: None,
                stands: None,
            });
            world
                .spawn((
                    NpcPlace(place_of(at)),
                    NpcSpawner("spn.test.captive".into()),
                    Transform::from_translation(Vec3::from(at)),
                ))
                .id()
        });
        let points = AreaMovePoints(
            homes
                .iter()
                .map(|at| SpawnerPoints {
                    spawner: "spn.test.captive".into(),
                    npcs: vec!["npc.test.captive".into()],
                    position: *at,
                    points: vec![MovePoint {
                        number: 1,
                        position: [at[0], 0.0, 40.0],
                        turn: Turn::IDENTITY,
                    }],
                })
                .collect(),
        );
        let mut queue = bevy::ecs::world::CommandQueue::default();
        let mut query = world.query::<Movable>();
        send_to_points(
            &mut Commands::new(&mut queue, &world),
            &game,
            Some(&points),
            &ToPoint {
                target: "npc.test.captive",
                point: "1",
                near: Some([50.2, 0.0, 0.0]),
            },
            query.iter(&world),
        );
        queue.apply(&mut world);
        assert!(world.get::<NpcPatrol>(bodies[0]).is_none());
        let leg = world.get::<NpcPatrol>(bodies[1]).expect("it walks");
        assert_eq!(leg.waypoints[0].position, [50.0, 0.0, 40.0]);
        assert!(leg.face.is_some());
        assert!(world.get::<LeftPlace>(bodies[1]).is_some());
        assert!(world.get::<NpcLocomotion>(bodies[1]).is_some());
    }

    /// Commander Narlock runs 12 m from his spawner, and the player talks to
    /// him where he is then.
    #[test]
    fn a_character_is_where_its_body_went() {
        let mut app = App::new();
        let mut game = crate::config::new_game(false);
        let homes = [[10.0, 0.0, 0.0], [50.0, 0.0, 0.0]];
        for at in homes {
            game.npcs.push(viewer::Npc {
                name: "guard".into(),
                record: "enc.test.guards".into(),
                position: place_of(at),
                conversation: None,
                screen_name: None,
                phased_out: false,
                vendor_packages: vec![],
                vendor_repair: false,
                encounter: None,
                stands: None,
            });
        }
        app.insert_resource(game);
        app.add_systems(Update, note_where_npcs_stand);
        let bodies = homes.map(|at| {
            app.world_mut()
                .spawn((
                    NpcPlace(place_of(at)),
                    NpcSpawner("enc.test.guards".into()),
                    Transform::from_translation(Vec3::from(at)),
                ))
                .id()
        });
        let stands = |app: &App| -> Vec<Option<[i32; 3]>> {
            let npcs = &app.world().resource::<Game>().npcs;
            npcs.iter().map(|npc| npc.stands).collect()
        };
        app.update();
        assert_eq!(stands(&app), [None, None]);

        let went = [50.0, 0.0, 12.0];
        app.world_mut()
            .get_mut::<Transform>(bodies[1])
            .expect("a body")
            .translation = Vec3::from(went);
        app.update();
        assert_eq!(stands(&app), [None, Some(place_of(went))]);
        let guard = app.world().resource::<Game>().npcs[1].clone();
        assert_eq!(guard.stands_at(), place_of(went));
        assert_eq!(guard.position, place_of(homes[1]));

        // The next body stands at the spawner again.
        app.world_mut().despawn(bodies[1]);
        app.update();
        assert_eq!(stands(&app), [None, None]);
    }
}
