//! Creature patrol and ambient wander routes resolved from `area.dat` paths
//! and GOM `spn.*`, `pth.*`, `hyd.*`, and `npc.*` records.

use std::collections::HashMap;

use fmt_swtor::area::Path;
use fmt_swtor::gom::fields::{Fields, Value};
use fmt_swtor::gom::known::{
    NPC_WANDER_PACKAGE, PathSpeed, PathTraversalStyle, PatrolPathRecord, SPN_HAS_PATH,
    SPN_HYDRA_SCRIPT, SPN_NPC_PATH_SPEED, SPN_PATH_LIST, SPN_WANDER_PACKAGE,
};

use swtor_world::catalog::{
    PrototypeSource, SPAWNER_ROWS, as_text, field, object_field, rows, spawned_records_from,
    spawner_fields_from,
};
use swtor_world::spawners::{GR2_TO_METRES, Spawner, SpawnerKind};

/// Maximum distance (metres) between a spawner and the nearest point of its
/// matched `area.dat` path.
const MAX_SPAWNER_TO_PATH_METRES: f32 = 250.0;

/// One waypoint along a resolved NPC patrol route.
#[derive(Debug, Clone, PartialEq)]
pub struct PatrolWaypoint {
    /// World position in metres (area space).
    pub position: [f32; 3],
    /// Waypoint orientation `(pitch, yaw, roll)` in degrees.
    pub rotation: [f32; 3],
    /// Seconds to pause upon arriving at this waypoint.
    pub pause_secs: f32,
}

/// A resolved patrol or ambient wander route for one placed creature spawner.
#[derive(Debug, Clone, PartialEq)]
pub struct NpcPatrolRoute {
    pub spawner_fqn: String,
    pub spawner_position: [f32; 3],
    pub path_fqn: String,
    pub style: PathTraversalStyle,
    pub speed: PathSpeed,
    pub waypoints: Vec<PatrolWaypoint>,
    pub start_index: usize,
    pub is_wander: bool,
}

/// Resolves patrol and ambient wander routes for every creature spawner in an area.
pub fn area_npc_patrols(
    source: &dyn PrototypeSource,
    spawners: &[Spawner],
    paths: &[Path],
) -> Vec<NpcPatrolRoute> {
    let mut paths_by_fqn: HashMap<String, Vec<&Path>> = HashMap::new();
    for path in paths {
        if path.points.len() >= 2 && !path.fqn.is_empty() {
            paths_by_fqn
                .entry(path.fqn.to_ascii_lowercase())
                .or_default()
                .push(path);
        }
    }

    let mut path_records: HashMap<String, (PatrolPathRecord, HashMap<i64, f32>)> = HashMap::new();
    let mut hydra_wait_cache: HashMap<u64, f32> = HashMap::new();
    let mut spawner_first_npc: HashMap<(String, Option<String>), Option<String>> = HashMap::new();
    let mut npc_wander_cache: HashMap<String, Option<String>> = HashMap::new();

    // Pre-index creature spawners with their first spawned NPC FQN for peer wander matching.
    let mut creature_npcs: Vec<(&Spawner, Option<String>)> = Vec::new();
    for spawner in spawners.iter().filter(|s| s.kind == SpawnerKind::Creature) {
        let key = (
            spawner.fqn.clone(),
            spawner.encounter.as_ref().map(|e| e.slot.clone()),
        );
        let npc_fqn = spawner_first_npc
            .entry(key)
            .or_insert_with(|| {
                spawned_records_from(source, spawner).ok().and_then(|recs| {
                    recs.into_iter()
                        .find(|(fqn, _)| fqn.starts_with("npc."))
                        .map(|(fqn, _)| fqn)
                })
            })
            .clone();
        creature_npcs.push((spawner, npc_fqn));
    }

    let mut out = Vec::new();
    for &(spawner, ref npc_fqn) in &creature_npcs {
        let Ok(fields) = spawner_fields_from(source, spawner) else {
            continue;
        };
        let speed = field(&fields, SPN_NPC_PATH_SPEED)
            .and_then(int_val)
            .map_or(PathSpeed::Slow, PathSpeed::from_enum);

        if !paths_by_fqn.is_empty()
            && let Some(path_fqn) = find_spawner_path_fqn(source, &fields, &paths_by_fqn)
            && let Some(candidates) = paths_by_fqn.get(&path_fqn)
            && let Some(area_path) = nearest_area_path(spawner.position, candidates)
        {
            let (rec, point_pauses) = path_records
                .entry(path_fqn.clone())
                .or_insert_with(|| load_patrol_record(source, &path_fqn, &mut hydra_wait_cache));
            let style = if rec.traversal_style.is_some() {
                rec.traversal()
            } else if area_path.circular {
                PathTraversalStyle::Circuit
            } else {
                PathTraversalStyle::Forward
            };
            let waypoints: Vec<PatrolWaypoint> = area_path
                .points
                .iter()
                .map(|pt| {
                    let pause_secs = pt
                        .hold_time_secs()
                        .or_else(|| {
                            pt.waypoint_template_id()
                                .and_then(|tid| point_pauses.get(&tid).copied())
                        })
                        .unwrap_or(0.0)
                        .clamp(0.0, 30.0);
                    PatrolWaypoint {
                        position: pt.position.map(|x| x * GR2_TO_METRES),
                        rotation: pt.rotation.map(f32::to_degrees),
                        pause_secs,
                    }
                })
                .collect();
            let start_index = nearest_waypoint_index(spawner.position, &waypoints);
            out.push(NpcPatrolRoute {
                spawner_fqn: spawner.fqn.clone(),
                spawner_position: spawner.position,
                path_fqn,
                style,
                speed,
                waypoints,
                start_index,
                is_wander: false,
            });
            continue;
        }

        // Ambient wander fallback when no pth.* path is assigned.
        let spn_wander = field(&fields, SPN_WANDER_PACKAGE)
            .and_then(as_text)
            .map(str::to_string);
        let wander = spn_wander.or_else(|| {
            let npc = npc_fqn.as_ref()?;
            npc_wander_cache
                .entry(npc.clone())
                .or_insert_with(|| {
                    source.fields_by_name(npc).ok().and_then(|nf| {
                        field(&nf, NPC_WANDER_PACKAGE)
                            .and_then(as_text)
                            .map(str::to_string)
                    })
                })
                .clone()
        });
        if let Some(pkg) = wander
            && pkg.starts_with("pkg.wander.")
            && !pkg.ends_with(".none")
        {
            let route = build_wander_route(spawner, npc_fqn.as_deref(), &creature_npcs, &pkg);
            out.push(route);
        }
    }

    out
}

/// Finds the resolved patrol route matching a placed [`Spawner`] by FQN and nearest position.
pub fn match_spawner_patrol<'a>(
    patrols: &'a [NpcPatrolRoute],
    spawner: &Spawner,
) -> Option<&'a NpcPatrolRoute> {
    const MAX_MATCH_DIST_SQ: f32 = 0.5 * 0.5;
    patrols
        .iter()
        .filter(|r| r.spawner_fqn == spawner.fqn)
        .map(|r| (r, dist_sq(r.spawner_position, spawner.position)))
        .filter(|&(_, d2)| d2 <= MAX_MATCH_DIST_SQ)
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(r, _)| r)
}

fn find_spawner_path_fqn(
    source: &dyn PrototypeSource,
    fields: &Fields,
    paths_by_fqn: &HashMap<String, Vec<&Path>>,
) -> Option<String> {
    if let Some(list) = field(fields, SPAWNER_ROWS) {
        for row in rows(list) {
            if let Some(Value::Bool(false)) = object_field(row, SPN_HAS_PATH) {
                continue;
            }
            if let Some(names) = object_field(row, SPN_PATH_LIST) {
                for name in rows(names).into_iter().filter_map(as_text) {
                    let lower = name.to_ascii_lowercase();
                    if paths_by_fqn.contains_key(&lower) {
                        return Some(lower);
                    }
                }
            }
        }
    }

    // Fall back to checking spnHydraScript for On Spawn -> Use Walk Path.
    let hyd_id = field(fields, SPN_HYDRA_SCRIPT).and_then(ref_val)?;
    let hyd_fields = source.fields_by_id(hyd_id).ok()?;
    let script = crate::hydra::read("", &hyd_fields.fields);
    for event in script
        .events
        .iter()
        .filter(|e| e.name.eq_ignore_ascii_case("On Spawn"))
    {
        for group in &event.groups {
            for action in &group.actions {
                if action.name.eq_ignore_ascii_case("Use Walk Path") {
                    let lower = action.arg.trim().to_ascii_lowercase();
                    if paths_by_fqn.contains_key(&lower) {
                        return Some(lower);
                    }
                }
            }
        }
    }
    None
}

fn nearest_area_path<'a>(spawner_pos: [f32; 3], candidates: &[&'a Path]) -> Option<&'a Path> {
    let max_d2 = MAX_SPAWNER_TO_PATH_METRES * MAX_SPAWNER_TO_PATH_METRES;
    candidates
        .iter()
        .copied()
        .filter_map(|path| {
            let min_d2 = path
                .points
                .iter()
                .map(|pt| dist_sq(spawner_pos, pt.position.map(|x| x * GR2_TO_METRES)))
                .min_by(f32::total_cmp)?;
            (min_d2 <= max_d2).then_some((path, min_d2))
        })
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(path, _)| path)
}

fn nearest_waypoint_index(pos: [f32; 3], waypoints: &[PatrolWaypoint]) -> usize {
    waypoints
        .iter()
        .enumerate()
        .min_by(|a, b| dist_sq(pos, a.1.position).total_cmp(&dist_sq(pos, b.1.position)))
        .map_or(0, |(idx, _)| idx)
}

fn load_patrol_record(
    source: &dyn PrototypeSource,
    path_fqn: &str,
    hydra_wait_cache: &mut HashMap<u64, f32>,
) -> (PatrolPathRecord, HashMap<i64, f32>) {
    let Ok(fields) = source.fields_by_name(path_fqn) else {
        return (PatrolPathRecord::default(), HashMap::new());
    };
    let rec = PatrolPathRecord::from_fields(&fields);
    let mut pauses = HashMap::new();
    for pt in &rec.points {
        if let Some(hyd_id) = pt.hydra_id {
            let wait = *hydra_wait_cache
                .entry(hyd_id)
                .or_insert_with(|| extract_hydra_wait_secs(source, hyd_id));
            if wait > 0.0 {
                pauses.insert(pt.point_id, wait);
            }
        }
    }
    (rec, pauses)
}

fn extract_hydra_wait_secs(source: &dyn PrototypeSource, hyd_id: u64) -> f32 {
    let Ok(fields) = source.fields_by_id(hyd_id) else {
        return 0.0;
    };
    let script = crate::hydra::read("", &fields.fields);
    for event_name in ["On Arrive", "On Arrive Instant"] {
        for event in script
            .events
            .iter()
            .filter(|e| e.name.eq_ignore_ascii_case(event_name))
        {
            for group in &event.groups {
                let mut has_pause = false;
                let mut wait_secs = None;
                for action in &group.actions {
                    if action.name.eq_ignore_ascii_case("Pause Walk Path") {
                        has_pause = true;
                    } else if action.name.eq_ignore_ascii_case("Wait")
                        && let Ok(secs) = action.arg.trim().parse::<f32>()
                        && secs.is_finite()
                        && secs > 0.0
                    {
                        wait_secs = Some(secs);
                    }
                }
                if has_pause && let Some(secs) = wait_secs {
                    return secs.clamp(0.0, 30.0);
                }
            }
        }
    }
    0.0
}

fn build_wander_route(
    spawner: &Spawner,
    npc_fqn: Option<&str>,
    peers: &[(&Spawner, Option<String>)],
    pkg: &str,
) -> NpcPatrolRoute {
    let dest = if let Some(npc) = npc_fqn {
        peers
            .iter()
            .filter(|(peer, peer_npc)| {
                peer_npc.as_deref() == Some(npc) && dist_sq(peer.position, spawner.position) > 0.01
            })
            .filter_map(|(peer, _)| {
                let dx = peer.position[0] - spawner.position[0];
                let dy = (peer.position[1] - spawner.position[1]).abs();
                let dz = peer.position[2] - spawner.position[2];
                let horiz = (dx * dx + dz * dz).sqrt();
                ((3.0..=18.0).contains(&horiz) && dy <= 2.5).then_some((peer.position, horiz))
            })
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(peer_pos, _)| {
                [
                    spawner.position[0] + (peer_pos[0] - spawner.position[0]) * 0.45,
                    spawner.position[1] + (peer_pos[1] - spawner.position[1]) * 0.45,
                    spawner.position[2] + (peer_pos[2] - spawner.position[2]) * 0.45,
                ]
            })
    } else {
        None
    };

    let (away, pause_secs) = match dest {
        Some(pos) => (pos, 4.0),
        None => {
            let ahead = spawner
                .rotation
                .rotate(fmt_swtor::math::V3::new(0.0, 0.0, -1.0));
            let flat = (ahead.x * ahead.x + ahead.z * ahead.z).sqrt();
            let dir = if flat > 1e-4 {
                [ahead.x / flat, 0.0, ahead.z / flat]
            } else {
                [0.0, 0.0, -1.0]
            };
            (
                [
                    spawner.position[0] + dir[0] * 3.0,
                    spawner.position[1],
                    spawner.position[2] + dir[2] * 3.0,
                ],
                5.0,
            )
        }
    };

    NpcPatrolRoute {
        spawner_fqn: spawner.fqn.clone(),
        spawner_position: spawner.position,
        path_fqn: pkg.to_string(),
        style: PathTraversalStyle::Patrol,
        speed: PathSpeed::Slow,
        waypoints: vec![
            PatrolWaypoint {
                position: spawner.position,
                rotation: [0.0; 3],
                pause_secs,
            },
            PatrolWaypoint {
                position: away,
                rotation: [0.0; 3],
                pause_secs,
            },
        ],
        start_index: 0,
        is_wander: true,
    }
}

fn int_val(v: &Value) -> Option<i64> {
    match v {
        Value::Int(n) | Value::Enum(n) => Some(*n),
        _ => None,
    }
}

fn ref_val(v: &Value) -> Option<u64> {
    match v {
        Value::Ref(id) if *id != 0 => Some(*id),
        _ => None,
    }
}

fn dist_sq(a: [f32; 3], b: [f32; 3]) -> f32 {
    let dx = a[0] - b[0];
    let dy = a[1] - b[1];
    let dz = a[2] - b[2];
    dx * dx + dy * dy + dz * dz
}

#[cfg(test)]
mod tests {
    use super::*;
    use fmt_swtor::area::PathPoint;
    use fmt_swtor::gom::fields::Field;
    use fmt_swtor::gom::known::PTH_TRAVERSAL_STYLE;
    use fmt_swtor::math::Quat;
    use swtor_world::catalog::{SPAWNED_FQN, SPAWNER_ROWS};

    struct FakeSource {
        by_name: HashMap<String, Fields>,
        by_id: HashMap<u64, Fields>,
    }

    impl PrototypeSource for FakeSource {
        fn fields_by_name(&self, name: &str) -> Result<Fields, String> {
            self.by_name
                .get(&name.to_ascii_lowercase())
                .cloned()
                .ok_or_else(|| format!("missing {name}"))
        }

        fn fields_and_name_by_id(&self, id: u64) -> Result<(String, Fields), String> {
            self.by_id
                .get(&id)
                .cloned()
                .map(|f| (String::new(), f))
                .ok_or_else(|| format!("missing {id:#x}"))
        }

        fn fields_by_id(&self, id: u64) -> Result<Fields, String> {
            self.by_id
                .get(&id)
                .cloned()
                .ok_or_else(|| format!("missing {id:#x}"))
        }
    }

    fn fl(id: u64, value: Value) -> Field {
        Field { id, kind: 0, value }
    }

    fn flds(fields: Vec<Field>) -> Fields {
        Fields {
            class: 0,
            header_ids: vec![],
            fields,
        }
    }

    fn creature_spawner(fqn: &str, pos: [f32; 3]) -> Spawner {
        Spawner {
            name: fqn.rsplit('.').next().unwrap_or(fqn).to_string(),
            path: String::new(),
            fqn: fqn.to_string(),
            kind: SpawnerKind::Creature,
            encounter: None,
            encounter_instance: None,
            idle: None,
            position: pos,
            rotation: Quat::IDENTITY,
        }
    }

    #[test]
    fn disambiguates_shared_pth_fqn_by_nearest_area_path() {
        let mut by_name = HashMap::new();
        by_name.insert(
            "spn.guard".into(),
            flds(vec![
                fl(SPN_NPC_PATH_SPEED, Value::Enum(2)),
                fl(
                    SPAWNER_ROWS,
                    Value::List(vec![Value::Object(vec![
                        fl(SPN_HAS_PATH, Value::Bool(true)),
                        fl(
                            SPN_PATH_LIST,
                            Value::List(vec![Value::Str("pth.patrol".into())]),
                        ),
                        fl(SPAWNED_FQN, Value::Str("npc.guard".into())),
                    ])]),
                ),
            ]),
        );
        by_name.insert(
            "pth.patrol".into(),
            flds(vec![fl(PTH_TRAVERSAL_STYLE, Value::Enum(3))]),
        );
        let source = FakeSource {
            by_name,
            by_id: HashMap::new(),
        };

        let far_path = Path {
            id: 1,
            name: "patrol_far".into(),
            fqn: "pth.patrol".into(),
            color: [1.0; 4],
            circular: false,
            smooth: false,
            points: vec![
                PathPoint {
                    id: 1,
                    position: [100.0, 0.0, 0.0],
                    rotation: [0.0; 3],
                    properties: String::new(),
                },
                PathPoint {
                    id: 2,
                    position: [101.0, 0.0, 0.0],
                    rotation: [0.0; 3],
                    properties: String::new(),
                },
            ],
        };
        let near_path = Path {
            id: 2,
            name: "patrol_near".into(),
            fqn: "pth.patrol".into(),
            color: [1.0; 4],
            circular: false,
            smooth: false,
            points: vec![
                PathPoint {
                    id: 10,
                    position: [1.0, 0.0, 0.0],
                    rotation: [0.0; 3],
                    properties: "holdtime=2.5;".into(),
                },
                PathPoint {
                    id: 11,
                    position: [2.0, 0.0, 0.0],
                    rotation: [0.0, std::f32::consts::FRAC_PI_2, 0.0],
                    properties: String::new(),
                },
            ],
        };

        let spawners = vec![creature_spawner("spn.guard", [10.0, 0.0, 0.0])];
        let routes = area_npc_patrols(&source, &spawners, &[far_path, near_path]);
        assert_eq!(routes.len(), 1);
        let r = &routes[0];
        assert_eq!(r.style, PathTraversalStyle::Patrol);
        assert_eq!(r.speed, PathSpeed::Normal);
        assert_eq!(r.waypoints.len(), 2);
        assert_eq!(r.waypoints[0].position, [10.0, 0.0, 0.0]);
        assert_eq!(r.waypoints[0].pause_secs, 2.5);
        assert_eq!(r.waypoints[1].position, [20.0, 0.0, 0.0]);
        assert!(!r.is_wander);
        assert!(match_spawner_patrol(&routes, &spawners[0]).is_some());
    }

    #[test]
    fn builds_wander_route_when_no_path_is_assigned() {
        let mut by_name = HashMap::new();
        by_name.insert(
            "spn.ambient".into(),
            flds(vec![
                fl(
                    SPN_WANDER_PACKAGE,
                    Value::Str("pkg.wander.npc.exterior".into()),
                ),
                fl(
                    SPAWNER_ROWS,
                    Value::List(vec![Value::Object(vec![fl(
                        SPAWNED_FQN,
                        Value::Str("npc.civilian".into()),
                    )])]),
                ),
            ]),
        );
        by_name.insert("npc.civilian".into(), flds(vec![]));
        let source = FakeSource {
            by_name,
            by_id: HashMap::new(),
        };
        let spawners = vec![
            creature_spawner("spn.ambient", [0.0, 0.0, 0.0]),
            creature_spawner("spn.ambient", [10.0, 0.0, 0.0]),
        ];
        let routes = area_npc_patrols(&source, &spawners, &[]);
        assert_eq!(routes.len(), 2);
        assert!(routes[0].is_wander);
        assert_eq!(routes[0].style, PathTraversalStyle::Patrol);
        assert_eq!(routes[0].waypoints[1].position, [4.5, 0.0, 0.0]);
    }

    #[test]
    #[ignore]
    fn live_area_patrol_trace() {
        let root = std::path::Path::new(
            "/run/media/system/SSD2/Games/Steamlibrary/steamapps/common/Star Wars - The Old Republic",
        );
        let install = tor_vfs::Install::open(root).expect("open SWTOR install");
        let catalog = swtor_world::catalog::PrototypeCatalog::new(&install);
        let source = swtor_world::catalog::InstallSource {
            catalog: &catalog,
            install: &install,
        };
        for (label, area_id) in [
            ("republic_fleet", "4611686198204660000"),
            ("tython", "4611686019869492753"),
        ] {
            let parsed =
                swtor_world::areas::ParsedArea::read(&install, area_id).expect("read area");
            let (_, spawners, _) = swtor_world::spawners::area_spawners_from(&parsed);
            let creatures = spawners
                .iter()
                .filter(|s| s.kind == SpawnerKind::Creature)
                .count();
            let routes = area_npc_patrols(&source, &spawners, &parsed.area.paths);
            let pth_count = routes.iter().filter(|r| !r.is_wander).count();
            let wander_count = routes.iter().filter(|r| r.is_wander).count();
            println!(
                "[{label}] creatures={creatures} area_paths={} pth_routes={pth_count} wander_routes={wander_count}",
                parsed.area.paths.len()
            );
            for r in routes.iter().filter(|r| !r.is_wander).take(4) {
                let first = r.waypoints.first().map(|w| w.position);
                let last = r.waypoints.last().map(|w| w.position);
                let max_pause = r
                    .waypoints
                    .iter()
                    .map(|w| w.pause_secs)
                    .fold(0.0f32, f32::max);
                println!(
                    "  spn={} path={} style={:?} speed={:?} wps={} start_idx={} first={first:?} last={last:?} max_pause={max_pause:.2}s",
                    r.spawner_fqn,
                    r.path_fqn,
                    r.style,
                    r.speed,
                    r.waypoints.len(),
                    r.start_index
                );
            }
            assert!(
                pth_count > 0,
                "{label} should resolve at least one pth.* patrol"
            );
        }
    }
}
