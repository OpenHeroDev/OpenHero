//! Simulated population (`sim_pop`) pool and zone configuration.
//!
//! Reads `data/pop/pools.txt` and `data/pop/areas.txt` into structured
//! definitions for crowd NPCs, combat squads, questing NPCs, and PvP
//! stand-ins.

use std::path::PathBuf;

/// Localized outfit, species, body type, and class-kit pool for an area tag.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PoolDef {
    pub tag: String,
    pub species: Vec<String>,
    pub body_types: Vec<String>,
    pub outfits: Vec<String>,
    pub class_kits: Vec<String>,
}

/// High-level zone category.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ZoneKind {
    Hub,
    Combat,
    Pvp,
}

/// Simulated population archetype spawned in a zone.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ZoneArchetype {
    Crowd,
    CombatSquad,
    Quester,
    PvpStandin,
}

/// Waypoint traversal pattern for a zone.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ZoneTraversal {
    Random,
    Circuit,
    Patrol,
}

/// Verified humanoid `.jba` clip names for ambient crowd behaviors.
pub const AMBIENT_EMOTE_CLIPS: &[&str] =
    &["em_applaud_01", "em_applaud_02", "dl_talk_1", "dl_talk_2"];
pub const AMBIENT_TALK_CLIPS: &[&str] = &[
    "dl_talk_1",
    "dl_talk_2",
    "dl_talk_3",
    "dl_talk_4",
    "dl_talk_5",
    "dl_talk_6",
];
pub const AMBIENT_SIT_ENTER: &str = "em_chair_sit_enter_01";
pub const AMBIENT_SIT_LOOP: &str = "em_chair_sit_loop_01";
pub const AMBIENT_SIT_EXIT: &str = "em_chair_sit_exit_01";

/// One seat/chair/stool anchor inside a hub zone.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SeatAnchor {
    pub position: [f32; 3],
    pub yaw_deg: f32,
}

/// One population sub-zone within an area (e.g., cantina, outer-ring market).
#[derive(Debug, Clone, PartialEq)]
pub struct ZoneDef {
    pub name: String,
    pub kind: ZoneKind,
    pub archetype: ZoneArchetype,
    pub pool: String,
    pub weight: u32,
    pub traversal: ZoneTraversal,
    pub speed_mps: f32,
    pub pause_min_secs: f32,
    pub pause_max_secs: f32,
    pub anchors: Vec<[f32; 3]>,
    pub seats: Vec<SeatAnchor>,
    pub room_keywords: Vec<String>,
    pub radius_range: Option<(f32, f32)>,
    pub center_xz: [f32; 2],
}

/// All simulated population zones configured for a single area ID.
#[derive(Debug, Clone, PartialEq)]
pub struct AreaPopDef {
    pub area_id: String,
    pub label: String,
    pub zones: Vec<ZoneDef>,
}

/// Target simulated NPC count for a density level (`0=Off, 1=Low, 2=Medium, 3=High`).
pub fn budget_for_density(density_level: usize) -> usize {
    match density_level {
        0 => 0,
        1 => 8,
        2 => 16,
        _ => 24,
    }
}

/// Splits `total` NPC slots across `zones` proportionally to `zone.weight`.
pub fn distribute_zone_budgets(zones: &[ZoneDef], total: usize) -> Vec<usize> {
    if zones.is_empty() || total == 0 {
        return vec![0; zones.len()];
    }
    let total_weight: u64 = zones.iter().map(|z| u64::from(z.weight)).sum();
    if total_weight == 0 {
        return vec![0; zones.len()];
    }
    let mut counts: Vec<usize> = zones
        .iter()
        .map(|z| ((u64::from(z.weight) * total as u64) / total_weight) as usize)
        .collect();
    let assigned: usize = counts.iter().sum();
    let mut rem = total.saturating_sub(assigned);
    let mut order: Vec<usize> = (0..zones.len()).collect();
    order.sort_by(|&a, &b| {
        zones[b]
            .weight
            .cmp(&zones[a].weight)
            .then_with(|| a.cmp(&b))
    });
    let mut cursor = 0;
    while rem > 0 && !order.is_empty() {
        let idx = order[cursor % order.len()];
        if zones[idx].weight > 0 {
            counts[idx] += 1;
            rem -= 1;
        }
        cursor += 1;
        if cursor > order.len() * 2 && assigned == 0 {
            break;
        }
    }
    counts
}

/// Looks up an area population config by its numeric area ID.
pub fn find_area<'a>(areas: &'a [AreaPopDef], area_id: &str) -> Option<&'a AreaPopDef> {
    areas.iter().find(|a| a.area_id == area_id)
}

/// Looks up a pool definition by its tag name.
pub fn find_pool<'a>(pools: &'a [PoolDef], tag: &str) -> Option<&'a PoolDef> {
    pools.iter().find(|p| p.tag == tag)
}

/// Reads `data/pop/pools.txt` from the working directory or beside the binary.
pub fn load_pools() -> Result<Vec<PoolDef>, String> {
    let path = swtor_world::preset::beside_program(PathBuf::from("data/pop/pools.txt"));
    let text = std::fs::read_to_string(&path)
        .map_err(|e| format!("failed to read {}: {e}", path.display()))?;
    parse_pools(&text)
}

/// Reads `data/pop/areas.txt` from the working directory or beside the binary.
pub fn load_areas() -> Result<Vec<AreaPopDef>, String> {
    let path = swtor_world::preset::beside_program(PathBuf::from("data/pop/areas.txt"));
    let text = std::fs::read_to_string(&path)
        .map_err(|e| format!("failed to read {}: {e}", path.display()))?;
    parse_areas(&text)
}

/// Parses `data/pop/pools.txt` content into [`PoolDef`] entries.
pub fn parse_pools(text: &str) -> Result<Vec<PoolDef>, String> {
    let mut pools = Vec::new();
    let mut current: Option<PoolDef> = None;

    for (line_idx, raw) in text.lines().enumerate() {
        let line = raw.split('#').next().unwrap_or("").trim();
        if line.is_empty() {
            continue;
        }
        let mut parts = line.split_whitespace();
        let key = parts.next().unwrap_or("");
        let rest = line[key.len()..].trim();
        if key == "pool" {
            if let Some(prev) = current.take() {
                pools.push(prev);
            }
            if rest.is_empty() {
                return Err(format!("pools line {}: missing pool tag", line_idx + 1));
            }
            current = Some(PoolDef {
                tag: rest.to_string(),
                species: Vec::new(),
                body_types: Vec::new(),
                outfits: Vec::new(),
                class_kits: Vec::new(),
            });
            continue;
        }
        let Some(pool) = current.as_mut() else {
            return Err(format!(
                "pools line {}: `{key}` appeared before any `pool <tag>`",
                line_idx + 1
            ));
        };
        match key {
            "species" => {
                for item in rest.split(',').map(str::trim).filter(|s| !s.is_empty()) {
                    pool.species.push(item.to_string());
                }
            }
            "body_types" => {
                for item in rest.split(',').map(str::trim).filter(|s| !s.is_empty()) {
                    pool.body_types.push(item.to_string());
                }
            }
            "outfit" => {
                if rest.is_empty() {
                    return Err(format!("pools line {}: empty outfit", line_idx + 1));
                }
                pool.outfits.push(rest.to_string());
            }
            "class_kit" => {
                if rest.is_empty() {
                    return Err(format!("pools line {}: empty class_kit", line_idx + 1));
                }
                pool.class_kits.push(rest.to_string());
            }
            other => {
                return Err(format!(
                    "pools line {}: unknown key `{other}`",
                    line_idx + 1
                ));
            }
        }
    }

    if let Some(last) = current.take() {
        pools.push(last);
    }
    Ok(pools)
}

/// Parses `data/pop/areas.txt` content into [`AreaPopDef`] entries.
pub fn parse_areas(text: &str) -> Result<Vec<AreaPopDef>, String> {
    let mut areas = Vec::new();
    let mut current_area: Option<AreaPopDef> = None;
    let mut current_zone: Option<ZoneDef> = None;

    for (line_idx, raw) in text.lines().enumerate() {
        let line = raw.split('#').next().unwrap_or("").trim();
        if line.is_empty() {
            continue;
        }
        let mut parts = line.split_whitespace();
        let key = parts.next().unwrap_or("");
        let rest = line[key.len()..].trim();

        if key == "area" {
            if let Some(zone) = current_zone.take() {
                if let Some(area) = current_area.as_mut() {
                    area.zones.push(zone);
                }
            }
            if let Some(area) = current_area.take() {
                areas.push(area);
            }
            let mut area_parts = rest.splitn(2, char::is_whitespace);
            let area_id = area_parts.next().unwrap_or("").trim();
            let label = area_parts.next().unwrap_or("").trim();
            if area_id.is_empty() {
                return Err(format!("areas line {}: missing area id", line_idx + 1));
            }
            current_area = Some(AreaPopDef {
                area_id: area_id.to_string(),
                label: if label.is_empty() {
                    area_id.to_string()
                } else {
                    label.to_string()
                },
                zones: Vec::new(),
            });
            continue;
        }

        if key == "zone" {
            let Some(area) = current_area.as_mut() else {
                return Err(format!(
                    "areas line {}: `zone` appeared before any `area`",
                    line_idx + 1
                ));
            };
            if let Some(zone) = current_zone.take() {
                area.zones.push(zone);
            }
            if rest.is_empty() {
                return Err(format!("areas line {}: missing zone name", line_idx + 1));
            }
            current_zone = Some(ZoneDef {
                name: rest.to_string(),
                kind: ZoneKind::Hub,
                archetype: ZoneArchetype::Crowd,
                pool: String::new(),
                weight: 10,
                traversal: ZoneTraversal::Random,
                speed_mps: 1.8,
                pause_min_secs: 3.0,
                pause_max_secs: 12.0,
                anchors: Vec::new(),
                seats: Vec::new(),
                room_keywords: Vec::new(),
                radius_range: None,
                center_xz: [0.0, 0.0],
            });
            continue;
        }

        let Some(zone) = current_zone.as_mut() else {
            return Err(format!(
                "areas line {}: `{key}` appeared before any `zone`",
                line_idx + 1
            ));
        };

        match key {
            "kind" => {
                zone.kind = match rest.to_ascii_lowercase().as_str() {
                    "hub" => ZoneKind::Hub,
                    "combat" => ZoneKind::Combat,
                    "pvp" => ZoneKind::Pvp,
                    other => {
                        return Err(format!(
                            "areas line {}: invalid kind `{other}`",
                            line_idx + 1
                        ));
                    }
                };
            }
            "archetype" => {
                zone.archetype = match rest.to_ascii_lowercase().as_str() {
                    "crowd" => ZoneArchetype::Crowd,
                    "combat_squad" => ZoneArchetype::CombatSquad,
                    "quester" => ZoneArchetype::Quester,
                    "pvp_standin" => ZoneArchetype::PvpStandin,
                    other => {
                        return Err(format!(
                            "areas line {}: invalid archetype `{other}`",
                            line_idx + 1
                        ));
                    }
                };
            }
            "pool" => {
                zone.pool = rest.to_string();
            }
            "weight" => {
                zone.weight = rest
                    .parse::<u32>()
                    .map_err(|_| format!("areas line {}: invalid weight `{rest}`", line_idx + 1))?;
            }
            "traversal" => {
                zone.traversal = match rest.to_ascii_lowercase().as_str() {
                    "random" => ZoneTraversal::Random,
                    "circuit" => ZoneTraversal::Circuit,
                    "patrol" => ZoneTraversal::Patrol,
                    other => {
                        return Err(format!(
                            "areas line {}: invalid traversal `{other}`",
                            line_idx + 1
                        ));
                    }
                };
            }
            "speed" => {
                zone.speed_mps = rest
                    .parse::<f32>()
                    .map_err(|_| format!("areas line {}: invalid speed `{rest}`", line_idx + 1))?;
            }
            "pause" => {
                let nums: Vec<f32> = rest
                    .split_whitespace()
                    .filter_map(|s| s.parse::<f32>().ok())
                    .collect();
                if nums.len() != 2 {
                    return Err(format!(
                        "areas line {}: expected `pause <min> <max>`",
                        line_idx + 1
                    ));
                }
                zone.pause_min_secs = nums[0];
                zone.pause_max_secs = nums[1].max(nums[0]);
            }
            "center" => {
                let nums: Vec<f32> = rest
                    .split_whitespace()
                    .filter_map(|s| s.parse::<f32>().ok())
                    .collect();
                if nums.len() != 2 {
                    return Err(format!(
                        "areas line {}: expected `center <x> <z>`",
                        line_idx + 1
                    ));
                }
                zone.center_xz = [nums[0], nums[1]];
            }
            "radius" => {
                let nums: Vec<f32> = rest
                    .split_whitespace()
                    .filter_map(|s| s.parse::<f32>().ok())
                    .collect();
                if nums.len() != 2 {
                    return Err(format!(
                        "areas line {}: expected `radius <min> <max>`",
                        line_idx + 1
                    ));
                }
                zone.radius_range = Some((nums[0], nums[1]));
            }
            "room" => {
                if !rest.is_empty() {
                    zone.room_keywords.push(rest.to_string());
                }
            }
            "anchor" => {
                let nums: Vec<f32> = rest
                    .split_whitespace()
                    .filter_map(|s| s.parse::<f32>().ok())
                    .collect();
                if nums.len() != 3 {
                    return Err(format!(
                        "areas line {}: expected `anchor <x> <y> <z>`",
                        line_idx + 1
                    ));
                }
                zone.anchors.push([nums[0], nums[1], nums[2]]);
            }
            "seat" => {
                let nums: Vec<f32> = rest
                    .split_whitespace()
                    .filter_map(|s| s.parse::<f32>().ok())
                    .collect();
                if nums.len() != 4 {
                    return Err(format!(
                        "areas line {}: expected `seat <x> <y> <z> <yaw_deg>`",
                        line_idx + 1
                    ));
                }
                zone.seats.push(SeatAnchor {
                    position: [nums[0], nums[1], nums[2]],
                    yaw_deg: nums[3],
                });
            }
            other => {
                return Err(format!(
                    "areas line {}: unknown key `{other}`",
                    line_idx + 1
                ));
            }
        }
    }

    if let Some(zone) = current_zone.take() {
        if let Some(area) = current_area.as_mut() {
            area.zones.push(zone);
        }
    }
    if let Some(area) = current_area.take() {
        areas.push(area);
    }
    Ok(areas)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn zone_budget_distribution_sums_to_total() {
        let zones = vec![
            ZoneDef {
                name: "cantina".into(),
                kind: ZoneKind::Hub,
                archetype: ZoneArchetype::Crowd,
                pool: "fleet".into(),
                weight: 40,
                traversal: ZoneTraversal::Random,
                speed_mps: 1.8,
                pause_min_secs: 3.0,
                pause_max_secs: 12.0,
                anchors: vec![],
                seats: vec![],
                room_keywords: vec![],
                radius_range: None,
                center_xz: [0.0, 0.0],
            },
            ZoneDef {
                name: "market".into(),
                kind: ZoneKind::Hub,
                archetype: ZoneArchetype::Crowd,
                pool: "fleet".into(),
                weight: 15,
                traversal: ZoneTraversal::Random,
                speed_mps: 1.8,
                pause_min_secs: 3.0,
                pause_max_secs: 12.0,
                anchors: vec![],
                seats: vec![],
                room_keywords: vec![],
                radius_range: None,
                center_xz: [0.0, 0.0],
            },
            ZoneDef {
                name: "supplies".into(),
                kind: ZoneKind::Hub,
                archetype: ZoneArchetype::Crowd,
                pool: "fleet".into(),
                weight: 15,
                traversal: ZoneTraversal::Random,
                speed_mps: 1.8,
                pause_min_secs: 3.0,
                pause_max_secs: 12.0,
                anchors: vec![],
                seats: vec![],
                room_keywords: vec![],
                radius_range: None,
                center_xz: [0.0, 0.0],
            },
        ];

        for total in [0usize, 12, 24, 40] {
            let dist = distribute_zone_budgets(&zones, total);
            assert_eq!(dist.iter().sum::<usize>(), total);
            if total == 24 {
                assert!(dist[0] >= dist[1]);
            }
        }
    }

    #[test]
    fn repo_pop_configs_parse_and_cover_both_fleets() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let pools_text = std::fs::read_to_string(root.join("data/pop/pools.txt")).unwrap();
        let areas_text = std::fs::read_to_string(root.join("data/pop/areas.txt")).unwrap();
        let pools = parse_pools(&pools_text).expect("parse pools.txt");
        let areas = parse_areas(&areas_text).expect("parse areas.txt");

        assert!(find_pool(&pools, "republic_fleet_civilian").is_some());
        assert!(find_pool(&pools, "imperial_fleet_civilian").is_some());

        for area_id in ["4611686198204660000", "4611686142106770000"] {
            let area = find_area(&areas, area_id).expect("fleet area configured");
            assert!(area.zones.iter().any(|z| z.name == "cantina"));
            let cantina = area.zones.iter().find(|z| z.name == "cantina").unwrap();
            assert!(
                !cantina.seats.is_empty(),
                "cantina in {area_id} has no seats"
            );
            assert!(area.zones.len() >= 5);
            for z in &area.zones {
                assert!(
                    find_pool(&pools, &z.pool).is_some(),
                    "missing pool {} for {area_id}/{}",
                    z.pool,
                    z.name
                );
                assert!(!z.anchors.is_empty(), "zone {} has no anchors", z.name);
            }
            let dist = distribute_zone_budgets(&area.zones, budget_for_density(2));
            assert_eq!(dist.iter().sum::<usize>(), 16);
        }
    }

    fn probe_walk_edge(
        collision: &swtor_world::collision::Collision,
        body: &swtor_world::collision::Body,
        from: [f32; 3],
        to: [f32; 3],
    ) -> bool {
        let dx = to[0] - from[0];
        let dz = to[2] - from[2];
        let dist = (dx * dx + dz * dz).sqrt();
        if dist < 0.5 {
            return true;
        }
        let dir = fmt_swtor::math::V3::new(dx / dist, 0.0, dz / dist);
        let dt = 1.0 / 60.0;
        let mut motion = swtor_world::collision::Motion {
            feet: fmt_swtor::math::V3::new(from[0], from[1] + 0.3, from[2]),
            grounded: false,
            ..Default::default()
        };
        for _ in 0..20 {
            collision.step(body, &mut motion, fmt_swtor::math::V3::ZERO, dt);
        }
        if !motion.grounded {
            return false;
        }
        let start = motion.feet;
        let stride = 0.2f32;
        let steps = (dist / stride).ceil() as usize;
        let mut lowest_y = start.y;
        for _ in 0..steps {
            collision.step(
                body,
                &mut motion,
                fmt_swtor::math::V3::new(dir.x * stride, 0.0, dir.z * stride),
                dt,
            );
            lowest_y = lowest_y.min(motion.feet.y);
        }
        for _ in 0..15 {
            collision.step(body, &mut motion, fmt_swtor::math::V3::ZERO, dt);
        }
        let end = motion.feet;
        let walked = ((end.x - start.x).powi(2) + (end.z - start.z).powi(2)).sqrt();
        let dropped = start.y.min(end.y) - lowest_y;
        motion.grounded && walked >= dist * 0.90 && dropped <= body.step
    }

    #[test]
    #[ignore]
    fn discover_walkable_fleet_routes() {
        let install_root = std::path::Path::new(
            "/run/media/system/SSD2/Games/Steamlibrary/steamapps/common/Star Wars - The Old Republic",
        );
        let install = tor_vfs::Install::open(install_root).expect("open SWTOR install");
        let body = swtor_world::collision::Body::default();

        for (label, area_id, cx, cz) in [
            (
                "republic_fleet",
                "4611686198204660000",
                -4700.0f32,
                -4700.0f32,
            ),
            (
                "imperial_fleet",
                "4611686142106770000",
                4700.0f32,
                4700.0f32,
            ),
        ] {
            println!("=== DISCOVER {label} ({area_id}) ===");
            let parsed =
                swtor_world::areas::ParsedArea::read(&install, area_id).expect("read area");
            let (_, placed_all, _) =
                swtor_world::areas::area_models_from(&install, &parsed).expect("area models");
            let collision = swtor_world::collision::Collision::from_placed(&placed_all);

            // 1. Cantina ring around (cx, 701.8, cz)
            println!("Cantina rings:");
            for r in [10.0f32, 12.0, 14.0, 16.0, 18.0, 20.0] {
                let n = 12usize;
                let mut pts = Vec::new();
                for i in 0..n {
                    let a = (i as f32) * std::f32::consts::TAU / (n as f32);
                    let x = cx + a.cos() * r;
                    let z = cz + a.sin() * r;
                    let mut motion = swtor_world::collision::Motion {
                        feet: fmt_swtor::math::V3::new(x, 702.5, z),
                        grounded: false,
                        ..Default::default()
                    };
                    for _ in 0..40 {
                        collision.step(&body, &mut motion, fmt_swtor::math::V3::ZERO, 1.0 / 60.0);
                    }
                    if motion.grounded && (motion.feet.y - 701.8).abs() < 1.5 {
                        pts.push([motion.feet.x, motion.feet.y, motion.feet.z]);
                    }
                }
                if pts.len() == n {
                    let all_edges = (0..n)
                        .all(|i| probe_walk_edge(&collision, &body, pts[i], pts[(i + 1) % n]));
                    println!(
                        "  r={r}: {}/{n} grounded, closed_loop_walkable={all_edges}",
                        pts.len()
                    );
                    if all_edges {
                        for p in &pts {
                            println!("    anchor {:.1} {:.1} {:.1}", p[0], p[1], p[2]);
                        }
                    }
                } else {
                    println!("  r={r}: only {}/{n} grounded", pts.len());
                }
            }

            // 2. Outer ring shopping quadrant arcs around (cx, 698.0, cz)
            // Quadrants are centered around angles 45, 135, 225, 315 deg
            println!("Outer-ring quadrant arcs:");
            for (q_name, base_deg) in [
                ("Q_pp", 45.0f32),
                ("Q_np", 135.0),
                ("Q_nn", 225.0),
                ("Q_pn", 315.0),
            ] {
                for r in [125.0f32, 132.0, 138.0, 144.0, 150.0] {
                    let mut pts = Vec::new();
                    for offset_deg in [-20.0f32, -12.0, -4.0, 4.0, 12.0, 20.0] {
                        let a = (base_deg + offset_deg).to_radians();
                        let x = cx + a.cos() * r;
                        let z = cz + a.sin() * r;
                        let mut motion = swtor_world::collision::Motion {
                            feet: fmt_swtor::math::V3::new(x, 699.0, z),
                            grounded: false,
                            ..Default::default()
                        };
                        for _ in 0..40 {
                            collision.step(
                                &body,
                                &mut motion,
                                fmt_swtor::math::V3::ZERO,
                                1.0 / 60.0,
                            );
                        }
                        if motion.grounded && (motion.feet.y - 698.0).abs() < 2.0 {
                            pts.push([motion.feet.x, motion.feet.y, motion.feet.z]);
                        }
                    }
                    if pts.len() >= 4 {
                        let ok_edges = pts
                            .windows(2)
                            .filter(|w| probe_walk_edge(&collision, &body, w[0], w[1]))
                            .count();
                        if ok_edges + 1 == pts.len() {
                            println!("  {q_name} r={r}: {} pts ALL WALKABLE:", pts.len());
                            for p in &pts {
                                println!("    anchor {:.1} {:.1} {:.1}", p[0], p[1], p[2]);
                            }
                        } else {
                            println!(
                                "  {q_name} r={r}: {} pts, {ok_edges}/{} edges ok",
                                pts.len(),
                                pts.len() - 1
                            );
                        }
                    }
                }
            }
        }
    }

    #[test]
    #[ignore]
    fn verify_live_ambient_clips_and_seats() {
        let root_dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let areas =
            parse_areas(&std::fs::read_to_string(root_dir.join("data/pop/areas.txt")).unwrap())
                .unwrap();
        let install_root = std::path::Path::new(
            "/run/media/system/SSD2/Games/Steamlibrary/steamapps/common/Star Wars - The Old Republic",
        );
        let install = tor_vfs::Install::open(install_root).expect("open SWTOR install");
        let body = swtor_world::collision::Body::default();

        for bt in ["bfn", "bmn", "bfs", "bms", "bfa", "bma"] {
            let folder = swtor_world::clips::body_folder(&install, bt)
                .unwrap_or_else(|| panic!("missing body folder for {bt}"));
            let names = swtor_world::clips::library_clip_names(&install, &folder);
            for clip in AMBIENT_EMOTE_CLIPS
                .iter()
                .chain(AMBIENT_TALK_CLIPS.iter())
                .chain([AMBIENT_SIT_ENTER, AMBIENT_SIT_LOOP, AMBIENT_SIT_EXIT].iter())
            {
                assert!(
                    names.iter().any(|n| n.eq_ignore_ascii_case(clip)),
                    "clip `{clip}` missing in {folder} ({bt})"
                );
            }
        }

        for area in &areas {
            let parsed =
                swtor_world::areas::ParsedArea::read(&install, &area.area_id).expect("read area");
            let (_, placed_all, _) =
                swtor_world::areas::area_models_from(&install, &parsed).expect("area models");
            let collision = swtor_world::collision::Collision::from_placed(&placed_all);
            for zone in &area.zones {
                for seat in &zone.seats {
                    let ok = zone
                        .anchors
                        .iter()
                        .any(|&a| probe_walk_edge(&collision, &body, a, seat.position));
                    assert!(
                        ok,
                        "seat {:?} in {}/{} not reachable from any zone anchor",
                        seat.position, area.label, zone.name
                    );
                }
            }
            println!("Verified ambient seats for {}", area.label);
        }
    }

    #[test]
    #[ignore]
    fn inspect_cantina_seats_and_ambient_clips() {
        let install_root = std::path::Path::new(
            "/run/media/system/SSD2/Games/Steamlibrary/steamapps/common/Star Wars - The Old Republic",
        );
        let install = tor_vfs::Install::open(install_root).expect("open SWTOR install");
        let body = swtor_world::collision::Body::default();

        for (label, area_id, cx, cz) in [
            (
                "republic_fleet",
                "4611686198204660000",
                -4700.0f32,
                -4700.0f32,
            ),
            (
                "imperial_fleet",
                "4611686142106770000",
                4700.0f32,
                4700.0f32,
            ),
        ] {
            println!("=== SEATS {label} ({area_id}) ===");
            let parsed =
                swtor_world::areas::ParsedArea::read(&install, area_id).expect("read area");
            let (_, spawners, _) = swtor_world::spawners::area_spawners_from(&parsed);
            for s in &spawners {
                let low = s.fqn.to_ascii_lowercase();
                if s.kind == swtor_world::spawners::SpawnerKind::Placeable
                    && (low.contains("chair")
                        || low.contains("stool")
                        || low.contains("seat")
                        || low.contains("bench")
                        || low.contains("couch")
                        || low.contains("booth"))
                {
                    let dx = s.position[0] - cx;
                    let dz = s.position[2] - cz;
                    if dx * dx + dz * dz <= 40.0 * 40.0 && (s.position[1] - 702.0).abs() < 4.0 {
                        println!(
                            "  plc seat: pos={:?} rot={:?} fqn={}",
                            s.position, s.rotation, s.fqn
                        );
                    }
                }
            }
            let (_, placed_all, _) =
                swtor_world::areas::area_models_from(&install, &parsed).expect("area models");
            let collision = swtor_world::collision::Collision::from_placed(&placed_all);
            let mut static_seats = Vec::new();
            for p in &placed_all {
                let low = p.path.to_ascii_lowercase();
                if low.contains("chair")
                    || low.contains("stool")
                    || low.contains("seat")
                    || low.contains("bench")
                    || low.contains("couch")
                    || low.contains("booth")
                {
                    let dx = p.position[0] - cx;
                    let dz = p.position[2] - cz;
                    if dx * dx + dz * dz <= 32.0 * 32.0 && (p.position[1] - 702.0).abs() < 3.0 {
                        static_seats.push((p.position, p.rotation[1], p.path.clone()));
                    }
                }
            }
            println!("  static seat props in cantina: {}", static_seats.len());
            for (pos, yaw, path) in static_seats.iter().take(24) {
                // Check if an NPC can walk from the r=20 cantina ring to a spot 0.6 m in front of the seat.
                let ring_angle = (pos[2] - cz).atan2(pos[0] - cx);
                let ring_pt = [
                    cx + ring_angle.cos() * 20.0,
                    702.0,
                    cz + ring_angle.sin() * 20.0,
                ];
                let approach_ok = probe_walk_edge(&collision, &body, ring_pt, *pos);
                println!(
                    "    seat pos=[{:.2}, {:.2}, {:.2}] yaw={:.1} approach_ok={approach_ok} path={path}",
                    pos[0], pos[1], pos[2], yaw
                );
            }
        }

        println!("=== AMBIENT CLIPS ===");
        let mut folders = std::collections::BTreeSet::new();
        for bt in ["bfn", "bmn", "bfs", "bms", "bfa", "bma"] {
            if let Some(f) = swtor_world::clips::body_folder(&install, bt) {
                folders.insert(f);
            }
        }
        println!("body folders: {folders:?}");
        if let Some(first_folder) = folders.iter().next() {
            let names = swtor_world::clips::library_clip_names(&install, first_folder);
            for pat in [
                "em_chair_sit",
                "po_normal_to_sit",
                "po_sit",
                "dl_talk",
                "em_",
            ] {
                let matches: Vec<&str> = names
                    .iter()
                    .map(String::as_str)
                    .filter(|n| n.to_ascii_lowercase().contains(pat))
                    .take(15)
                    .collect();
                println!("  {first_folder} `{pat}`: {matches:?}");
            }
        }
    }

    #[test]
    #[ignore]
    fn verify_live_fleet_pools_and_anchors() {
        let root_dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let pools =
            parse_pools(&std::fs::read_to_string(root_dir.join("data/pop/pools.txt")).unwrap())
                .unwrap();
        let areas =
            parse_areas(&std::fs::read_to_string(root_dir.join("data/pop/areas.txt")).unwrap())
                .unwrap();

        let install_root = std::path::Path::new(
            "/run/media/system/SSD2/Games/Steamlibrary/steamapps/common/Star Wars - The Old Republic",
        );
        let install = tor_vfs::Install::open(install_root).expect("open SWTOR install");
        let catalog = swtor_world::catalog::PrototypeCatalog::new(&install);

        for pool in &pools {
            for rec in &pool.outfits {
                let app = swtor_world::appearance::appearance_for_record(&install, &catalog, rec)
                    .unwrap_or_else(|e| panic!("pool {} outfit {rec}: {e}", pool.tag));
                let outfit = swtor_world::appearance::outfit_for_appearance(&install, &app);
                assert!(
                    outfit.parts.iter().any(|p| p.slot == "chest")
                        && outfit.parts.iter().any(|p| p.slot == "leg"),
                    "pool {} outfit {rec} missing chest or leg",
                    pool.tag
                );
            }
        }

        for area in &areas {
            let parsed =
                swtor_world::areas::ParsedArea::read(&install, &area.area_id).expect("read area");
            let (_, placed_all, _) =
                swtor_world::areas::area_models_from(&install, &parsed).expect("area models");
            let collision = swtor_world::collision::Collision::from_placed(&placed_all);
            assert!(
                !collision.is_empty(),
                "empty collision for {}",
                area.area_id
            );
            let body = swtor_world::collision::Body::default();
            let mut failures = Vec::new();
            for zone in &area.zones {
                for &anchor in &zone.anchors {
                    let area_pt = fmt_swtor::math::V3::new(anchor[0], anchor[1] + 0.5, anchor[2]);
                    let mut motion = swtor_world::collision::Motion {
                        feet: area_pt,
                        grounded: false,
                        ..Default::default()
                    };
                    for _ in 0..60 {
                        collision.step(&body, &mut motion, fmt_swtor::math::V3::ZERO, 1.0 / 60.0);
                    }
                    if !motion.grounded {
                        failures.push(format!(
                            "ungrounded {}/{} {anchor:?} -> y={:.2}",
                            area.label, zone.name, motion.feet.y
                        ));
                    }
                }
                for i in 0..zone.anchors.len().saturating_sub(1) {
                    if !probe_walk_edge(&collision, &body, zone.anchors[i], zone.anchors[i + 1]) {
                        failures.push(format!(
                            "blocked edge {}/{} [{} -> {}]",
                            area.label,
                            zone.name,
                            i,
                            i + 1
                        ));
                    }
                }
                if zone.traversal == ZoneTraversal::Circuit && zone.anchors.len() >= 2 {
                    let last = zone.anchors.len() - 1;
                    if !probe_walk_edge(&collision, &body, zone.anchors[last], zone.anchors[0]) {
                        failures.push(format!(
                            "blocked circuit wrap {}/{} [{} -> 0]",
                            area.label, zone.name, last
                        ));
                    }
                }
            }
            assert!(
                failures.is_empty(),
                "fleet route verification failed:\n{}",
                failures.join("\n")
            );
            println!(
                "Verified {} ({}): all {} zones grounded cleanly",
                area.label,
                area.area_id,
                area.zones.len()
            );
        }
    }

    #[test]
    #[ignore]
    fn inspect_live_fleet_layout_and_pools() {
        let root = std::path::Path::new(
            "/run/media/system/SSD2/Games/Steamlibrary/steamapps/common/Star Wars - The Old Republic",
        );
        let install = tor_vfs::Install::open(root).expect("open SWTOR install");
        let catalog = swtor_world::catalog::PrototypeCatalog::new(&install);

        for (label, area_id) in [
            ("republic_fleet", "4611686198204660000"),
            ("imperial_fleet", "4611686142106770000"),
        ] {
            println!("=== {label} ({area_id}) ===");
            let parsed =
                swtor_world::areas::ParsedArea::read(&install, area_id).expect("read area");
            println!("rooms ({}):", parsed.rooms.len());
            for (name, insts) in &parsed.rooms {
                let count = insts
                    .as_ref()
                    .and_then(|r| r.as_ref().ok())
                    .map_or(0, Vec::len);
                println!("  room: {name} ({count} instances)");
            }
            let notes = swtor_world::map_notes::load(&install, &catalog, area_id);
            println!("map_notes ({}):", notes.len());
            for n in &notes {
                if n.text.is_some()
                    || n.icon.contains("Vendor")
                    || n.icon.contains("Taxi")
                    || n.icon.contains("Cantina")
                    || n.record.contains("cantina")
                    || n.record.contains("gtn")
                    || n.record.contains("market")
                    || n.record.contains("suppl")
                    || n.record.contains("crew")
                    || n.record.contains("combat")
                    || n.record.contains("vendor")
                {
                    println!(
                        "  note: at={:?} icon={} text={:?} rec={}",
                        n.at, n.icon, n.text, n.record
                    );
                }
            }
            let (_, spawners, _) = swtor_world::spawners::area_spawners_from(&parsed);
            let creatures: Vec<_> = spawners
                .iter()
                .filter(|s| s.kind == swtor_world::spawners::SpawnerKind::Creature)
                .collect();
            println!("creature spawners ({}):", creatures.len());
            for s in creatures.iter().take(40) {
                println!("  spn: pos={:?} name={}", s.position, s.name);
            }
        }

        // Check candidate npp / npc records for civilian outfit pools.
        let mut candidates = Vec::new();
        for prefix in ["npp.", "npc."] {
            for name in catalog.names_starting_with(prefix) {
                let low = name.to_ascii_lowercase();
                if (low.contains("civilian")
                    || low.contains("cantina")
                    || low.contains("patron")
                    || low.contains("spacer")
                    || low.contains("merchant")
                    || low.contains("citizen")
                    || low.contains("vendor")
                    || low.contains("smuggler")
                    || low.contains("noble"))
                    && !low.contains("droid")
                    && !low.contains("creature")
                {
                    candidates.push(name);
                }
            }
        }
        println!("candidate records ({}):", candidates.len());
        let mut valid_count = 0;
        for rec in candidates.iter().take(80) {
            if let Ok(app) = swtor_world::appearance::appearance_for_record(&install, &catalog, rec)
            {
                let outfit = swtor_world::appearance::outfit_for_appearance(&install, &app);
                let has_chest = outfit.parts.iter().any(|p| p.slot == "chest");
                let has_leg = outfit.parts.iter().any(|p| p.slot == "leg");
                if has_chest && has_leg {
                    println!(
                        "  VALID body={} parts={} rec={rec}",
                        outfit.body_type,
                        outfit.parts.len()
                    );
                    valid_count += 1;
                    if valid_count >= 30 {
                        break;
                    }
                }
            }
        }
    }
}
