//! The spawners an area's rooms place: their cells (creature) and props
//! (placeable), where they stand, and the record each names. Moved from the
//! viewer so the `tor` command can follow the same chain without a window.

use fmt_swtor::math::{Quat, V3};

/// `.gr2` units to metres. A rifle measures about 0.09 units long, which
/// makes a unit 10 m. [verify] against a character's height.
pub const GR2_TO_METRES: f32 = 10.0;

/// The two kinds of spawner the area data places.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SpawnerKind {
    Creature,
    Placeable,
}

/// An encounter spawner's slot: the encounter record and the key its map
/// uses to name the actual spawner.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EncounterSlot {
    pub fqn: String,
    pub slot: String,
}

/// A spawner the area data places. `position` is in metres (the models'
/// unit) and `rotation` is its placement turn: its own rotation composed
/// with its parents', in the same convention as [`placement_turn`].
/// `fqn` is the record the room names, or the encounter record when
/// `encounter` is set.
#[derive(Clone, Debug)]
pub struct Spawner {
    pub name: String,
    pub path: String,
    pub fqn: String,
    pub kind: SpawnerKind,
    pub encounter: Option<EncounterSlot>,
    /// Parent encounter instance id in the room file when `encounter` is set,
    /// distinguishing multiple placed instances of the same `enc.*` prototype.
    pub encounter_instance: Option<u64>,
    /// The idle package the room file gives this placement
    /// ([`crate::idles`]).
    pub idle: Option<String>,
    pub position: [f32; 3],
    pub rotation: Quat,
}

impl Spawner {
    /// A number for this placement's random choices. It comes from the record,
    /// the encounter and the place, so it is the same in every session and on
    /// every machine.
    pub fn roll(&self) -> u64 {
        let slot = self.encounter.as_ref().map_or("", |e| e.slot.as_str());
        let mut hash = 0xcbf2_9ce4_8422_2325_u64;
        let mut add = |bytes: &[u8]| {
            for byte in bytes {
                hash = (hash ^ u64::from(*byte)).wrapping_mul(0x0000_0100_0000_01b3);
            }
        };
        add(self.fqn.as_bytes());
        add(slot.as_bytes());
        add(&self.encounter_instance.unwrap_or(0).to_le_bytes());
        for axis in self.position {
            add(&axis.to_bits().to_le_bytes());
        }
        // The hash's low bits hardly mix, and a choice between two looks only
        // at them.
        hash ^= hash >> 33;
        hash = hash.wrapping_mul(0xff51_afd7_ed55_8ccd);
        hash ^ (hash >> 33)
    }

    /// `extra` more of this spawner, for one that keeps several alive. They
    /// stand in a ring around its place. The records give one place for all of
    /// them, so the ring and its size are our choice.
    pub fn ring(&self, extra: u32) -> Vec<Spawner> {
        const RADIUS_M: f32 = 1.5;
        const PER_RING: u32 = 6;
        (0..extra)
            .map(|n| {
                let radius = RADIUS_M * (n / PER_RING + 1) as f32;
                let angle = (n % PER_RING) as f32 * std::f32::consts::TAU / PER_RING as f32;
                let mut one = self.clone();
                one.position[0] += radius * angle.cos();
                one.position[2] += radius * angle.sin();
                one
            })
            .collect()
    }
}

/// A [`Spawner`] paired with its visibility metadata decoded from
/// [`crate::catalog::PrototypeCatalog`].
#[derive(Clone, Debug)]
pub struct EnrichedSpawner {
    pub spawner: Spawner,
    pub visibility: crate::catalog::SpawnerVisibilityMeta,
}

/// Enriches `spawner` with [`crate::catalog::SpawnerVisibilityMeta`] from
/// `catalog`, falling back to defaults if the spawner record cannot be read.
pub fn enrich_spawner(
    install: &tor_vfs::Install,
    catalog: &crate::catalog::PrototypeCatalog,
    spawner: Spawner,
) -> EnrichedSpawner {
    let visibility = catalog
        .spawner_visibility_meta(install, &spawner)
        .unwrap_or_default();
    EnrichedSpawner {
        spawner,
        visibility,
    }
}

/// Enriches every spawner in `spawners` with visibility metadata from `catalog`.
pub fn enrich_spawners(
    install: &tor_vfs::Install,
    catalog: &crate::catalog::PrototypeCatalog,
    spawners: Vec<Spawner>,
) -> Vec<EnrichedSpawner> {
    spawners
        .into_iter()
        .map(|spawner| enrich_spawner(install, catalog, spawner))
        .collect()
}

/// Every creature and placeable spawner in an area's rooms, enriched with
/// visibility metadata from `catalog`.
pub fn area_spawners_with_catalog(
    install: &tor_vfs::Install,
    catalog: &crate::catalog::PrototypeCatalog,
    area_id: &str,
) -> Result<Vec<EnrichedSpawner>, String> {
    let spawners = area_spawners(install, area_id)?;
    Ok(enrich_spawners(install, catalog, spawners))
}

/// Every creature and placeable spawner in an area's rooms, with its
/// authored transform. A spawner path can name a record directly or a slot
/// inside an encounter; both are kept so the caller can follow the data link.
pub fn area_spawners(install: &tor_vfs::Install, area_id: &str) -> Result<Vec<Spawner>, String> {
    Ok(area_spawners_with_problems(install, area_id)?.1)
}

/// The same walk, with the rooms it could not read named rather than
/// silently skipped.
pub fn area_spawners_with_problems(
    install: &tor_vfs::Install,
    area_id: &str,
) -> Result<(fmt_swtor::area::Area, Vec<Spawner>, Vec<String>), String> {
    let parsed = crate::areas::ParsedArea::read(install, area_id)?;
    Ok(area_spawners_from(&parsed))
}

/// Builds spawners from an already-parsed area without re-reading `.dat` files.
pub fn area_spawners_from(
    parsed: &crate::areas::ParsedArea,
) -> (fmt_swtor::area::Area, Vec<Spawner>, Vec<String>) {
    let area = &parsed.area;
    let assets = area.asset_map();
    let events = active_events_from_env();
    let event_refs: Vec<&str> = events.iter().map(String::as_str).collect();
    let (mut out, mut problems) = (vec![], vec![]);
    for (room, instances) in &parsed.rooms {
        match instances {
            Some(Ok(instances)) => out.extend(spawners_in_room_with_assets_and_events(
                &assets,
                instances,
                &event_refs,
            )),
            Some(Err(e)) => problems.push(format!("{room}: {e}")),
            None => problems.push(format!("{room}: no .dat")),
        }
    }
    out.sort_by(|a, b| a.name.cmp(&b.name).then(a.path.cmp(&b.path)));
    (area.clone(), out, problems)
}

/// The spawners one room's instances place. A caller that already has the
/// room read passes it here rather than reading the file again.
pub fn spawners_in_room(
    area: &fmt_swtor::area::Area,
    instances: &[fmt_swtor::area::Instance],
) -> Vec<Spawner> {
    let events = active_events_from_env();
    let event_refs: Vec<&str> = events.iter().map(String::as_str).collect();
    spawners_in_room_with_events(area, instances, &event_refs)
}

/// As [`spawners_in_room`], including limited-time event spawners whose
/// tag matches any entry in `active_events` (or `"all"`).
pub fn spawners_in_room_with_events(
    area: &fmt_swtor::area::Area,
    instances: &[fmt_swtor::area::Instance],
    active_events: &[&str],
) -> Vec<Spawner> {
    let assets = area.asset_map();
    spawners_in_room_with_assets_and_events(&assets, instances, active_events)
}

pub fn spawners_in_room_with_assets(
    assets: &std::collections::HashMap<u64, &str>,
    instances: &[fmt_swtor::area::Instance],
) -> Vec<Spawner> {
    let events = active_events_from_env();
    let event_refs: Vec<&str> = events.iter().map(String::as_str).collect();
    spawners_in_room_with_assets_and_events(assets, instances, &event_refs)
}

pub(crate) fn spawners_in_room_with_assets_and_events(
    assets: &std::collections::HashMap<u64, &str>,
    instances: &[fmt_swtor::area::Instance],
    active_events: &[&str],
) -> Vec<Spawner> {
    let objects: std::collections::HashMap<u64, &fmt_swtor::area::Instance> =
        instances.iter().map(|i| (i.id, i)).collect();
    let mut out = vec![];
    for inst in instances {
        let Some(&path) = assets.get(&inst.asset) else {
            continue;
        };
        let Some(kind) = spawner_kind(path) else {
            continue;
        };
        if kind == SpawnerKind::Placeable && inst.parent().is_some_and(|p| p != 0) {
            continue;
        }
        let Some((at, turn)) = world_transform(&objects, inst.id) else {
            continue;
        };
        let parent_path = inst
            .parent()
            .and_then(|id| objects.get(&id))
            .and_then(|parent| assets.get(&parent.asset).copied());
        let (name, fqn, encounter) = spawner_identity(path, parent_path);
        if !event_content_active(&fqn, active_events) {
            continue;
        }
        let encounter_instance = encounter.as_ref().and_then(|_| inst.parent());
        out.push(Spawner {
            name,
            path: path.to_string(),
            fqn,
            kind,
            encounter,
            encounter_instance,
            idle: inst.idle().map(str::to_string),
            position: (at * GR2_TO_METRES).to_array(),
            rotation: turn,
        });
    }
    out
}

/// Whether a spawner, placeable, or Hydra FQN belongs to a limited-time or
/// dynamic world event (`enc.event.*`, `spn.event.*`, `plc.event.*`,
/// `hyd.event.*`, `*.events.*`, `*.dynamic_events.*`, `*.world_event.*`,
/// `*.world_events.*`). Disabled by default unless enabled via
/// `OPENHERO_EVENTS`.
pub fn is_event_content(fqn: &str) -> bool {
    let lower = fqn.to_ascii_lowercase();
    const PREFIXES: [&str; 20] = [
        "enc.event.",
        "spn.event.",
        "plc.event.",
        "hyd.event.",
        "enc.events.",
        "spn.events.",
        "plc.events.",
        "hyd.events.",
        "enc.dynamic_events.",
        "spn.dynamic_events.",
        "plc.dynamic_events.",
        "hyd.dynamic_events.",
        "enc.world_event.",
        "spn.world_event.",
        "plc.world_event.",
        "hyd.world_event.",
        "enc.world_events.",
        "spn.world_events.",
        "plc.world_events.",
        "hyd.world_events.",
    ];
    PREFIXES.iter().any(|p| lower.starts_with(p))
}

/// Reads active world-event tags from `OPENHERO_EVENTS` (comma-separated,
/// or `"all"`). Returns an empty list by default so world-event phase NPCs,
/// items, and triggers are disabled unless explicitly opted in.
pub fn active_events_from_env() -> Vec<String> {
    std::env::var("OPENHERO_EVENTS")
        .ok()
        .map(|v| {
            v.split(',')
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .collect()
        })
        .unwrap_or_default()
}

/// Whether a spawner `fqn` should spawn given the currently `active_events`.
/// Non-event spawners always return `true`; event spawners return `true` when
/// `active_events` contains `"all"` or a case-insensitive substring/prefix
/// matching the event FQN (e.g. `"bounty_hunting"`, `"gree"`, `"rakghoul"`).
pub fn event_content_active(fqn: &str, active_events: &[&str]) -> bool {
    if !is_event_content(fqn) {
        return true;
    }
    let lower = fqn.to_ascii_lowercase();
    active_events.iter().any(|ev| {
        let e = ev.trim().to_ascii_lowercase();
        !e.is_empty() && (e == "all" || lower.contains(&e))
    })
}

#[cfg(test)]
mod event_tests {
    #[test]
    fn event_spawners_are_told_apart() {
        use super::is_event_content;
        assert!(is_event_content(
            "enc.event.bounty_hunting.investigation.hutta.enc_hutta_shady_characters"
        ));
        assert!(is_event_content(
            "spn.event.bounty_hunting.kingpins.hut_kingpin_point_of_conflict"
        ));
        assert!(!is_event_content(
            "spn.location.hutta.class.bounty_hunter.multi.braden"
        ));
        assert!(is_event_content(
            "spn.dynamic_events.hutta.jiguuna_cleanup.droid_console"
        ));
        assert!(is_event_content("plc.event.rakghoul.canister"));
        assert!(is_event_content(
            "hyd.dynamic_events.coruscant.holding_the_line_2.trig_catwalk"
        ));
    }

    #[test]
    fn event_content_active_gates_by_active_events() {
        use super::event_content_active;
        let bounty = "enc.event.bounty_hunting.investigation.hutta.enc_hutta_shady_characters";
        let dyn_ev = "spn.dynamic_events.hutta.jiguuna_cleanup.droid_console";
        let normal = "spn.location.hutta.class.bounty_hunter.multi.braden";
        assert!(event_content_active(normal, &[]));
        assert!(!event_content_active(bounty, &[]));
        assert!(!event_content_active(dyn_ev, &[]));
        assert!(event_content_active(bounty, &["bounty_hunting"]));
        assert!(event_content_active(dyn_ev, &["dynamic_events"]));
        assert!(event_content_active(bounty, &["all"]));
        assert!(event_content_active(dyn_ev, &["all"]));
        assert!(!event_content_active(bounty, &["rakghoul"]));
    }
}

fn spawner_kind(path: &str) -> Option<SpawnerKind> {
    let lower = path.to_ascii_lowercase();
    if lower.ends_with(".spn_c") {
        Some(SpawnerKind::Creature)
    } else if lower.ends_with(".spn_p") {
        Some(SpawnerKind::Placeable)
    } else {
        None
    }
}

/// The record a spawner path names, plus the encounter slot when the path
/// carries `slot:encounter` or `encounter:slot`.
fn spawner_identity(
    path: &str,
    parent_path: Option<&str>,
) -> (String, String, Option<EncounterSlot>) {
    let full = asset_fqn(path);
    let (name, fqn) = match full.rsplit_once('.') {
        Some((_, leaf)) => (leaf.to_string(), full.clone()),
        None => (full.clone(), full.clone()),
    };
    let Some((left, right)) = full.split_once(':') else {
        return (name, fqn, None);
    };
    let parent = parent_path.map(parent_fqn);
    let left_is_encounter = looks_like_encounter(left)
        || parent
            .as_deref()
            .is_some_and(|parent| parent_matches(parent, left));
    let right_is_encounter = looks_like_encounter(right)
        || parent
            .as_deref()
            .is_some_and(|parent| parent_matches(parent, right));
    let (encounter, slot) = if right_is_encounter && !left_is_encounter {
        (right, last_segment(left))
    } else if left_is_encounter && !right_is_encounter {
        (left, right.to_string())
    } else {
        (right, last_segment(left))
    };
    let slot = slot.trim().to_ascii_uppercase();
    if encounter.is_empty() || slot.is_empty() {
        return (name, fqn, None);
    }
    (
        last_segment(encounter),
        encounter.to_string(),
        Some(EncounterSlot {
            fqn: encounter.to_string(),
            slot,
        }),
    )
}

fn asset_fqn(path: &str) -> String {
    let path = path.trim_start_matches(['\\', '/']);
    let lower = path.to_ascii_lowercase();
    let at = if lower.ends_with(".spn_c") || lower.ends_with(".spn_p") {
        path.len() - 6
    } else {
        path.len()
    };
    path[..at].replace(['\\', '/'], ".").to_ascii_lowercase()
}

fn parent_fqn(path: &str) -> String {
    let fqn = path
        .trim_start_matches(['\\', '/'])
        .replace(['\\', '/'], ".");
    let lower = fqn.to_ascii_lowercase();
    let at = lower.strip_suffix(".enc").map_or(fqn.len(), str::len);
    fqn[..at].to_ascii_lowercase()
}

fn looks_like_encounter(fqn: &str) -> bool {
    fqn.starts_with("enc.") || fqn.contains(".enc.") || fqn.ends_with(".enc")
}

fn parent_matches(parent: &str, candidate: &str) -> bool {
    parent == candidate || parent.ends_with(&format!(".{candidate}"))
}

fn last_segment(fqn: &str) -> String {
    fqn.rsplit(['.', ':']).next().unwrap_or(fqn).to_string()
}

pub fn world_transform(
    objects: &std::collections::HashMap<u64, &fmt_swtor::area::Instance>,
    id: u64,
) -> Option<(V3, Quat)> {
    let start = *objects.get(&id)?;
    let mut at = V3::from_array(start.position().unwrap_or([0.0; 3]));
    let mut turn = placement_turn(start.rotation().unwrap_or([0.0; 3]));
    let mut next = start.parent();
    if next.is_none_or(|p| p == 0 || p == id) {
        return Some((at, turn));
    }
    let mut seen: Option<std::collections::HashSet<u64>> = None;
    let mut depth = 0u32;
    while let Some(parent_id) = next {
        if parent_id == 0 || parent_id == id {
            break;
        }
        depth += 1;
        if depth > 4 {
            let set = seen.get_or_insert_with(|| std::collections::HashSet::from([id]));
            if !set.insert(parent_id) {
                break;
            }
        }
        let parent = *objects.get(&parent_id)?;
        let parent_turn = placement_turn(parent.rotation().unwrap_or([0.0; 3]));
        let scale = V3::from_array(parent.scale().unwrap_or([1.0; 3]));
        let offset = V3::new(at.x * scale.x, at.y * scale.y, at.z * scale.z);
        let moved = parent_turn.rotate(offset);
        at = V3::new(
            V3::from_array(parent.position().unwrap_or([0.0; 3])).x + moved.x,
            V3::from_array(parent.position().unwrap_or([0.0; 3])).y + moved.y,
            V3::from_array(parent.position().unwrap_or([0.0; 3])).z + moved.z,
        );
        turn = turn_product(parent_turn, turn);
        next = parent.parent();
    }
    Some((at, turn))
}

/// An instance's placement in the area, following its parent chain
/// (`fmt_swtor::area::PARENT`): position in game units, turn, and scale.
/// A child's position is in its parent's frame, scaled by the parent's
/// scale and turned by its turn; turns and scales compose. A parent that is
/// not in `objects` ends the chain there.
pub fn world_placement(
    objects: &std::collections::HashMap<u64, &fmt_swtor::area::Instance>,
    inst: &fmt_swtor::area::Instance,
) -> (V3, Quat, [f32; 3]) {
    let mut at = V3::from_array(inst.position().unwrap_or([0.0; 3]));
    let mut turn = placement_turn(inst.rotation().unwrap_or([0.0; 3]));
    let mut scale = inst.scale().unwrap_or([1.0; 3]);
    let mut seen = std::collections::HashSet::from([inst.id]);
    let mut next = inst.parent();
    while let Some(parent_id) = next {
        if parent_id == 0 || !seen.insert(parent_id) {
            break;
        }
        let Some(parent) = objects.get(&parent_id) else {
            break;
        };
        let parent_turn = placement_turn(parent.rotation().unwrap_or([0.0; 3]));
        let ps = parent.scale().unwrap_or([1.0; 3]);
        let moved = parent_turn.rotate(V3::new(at.x * ps[0], at.y * ps[1], at.z * ps[2]));
        at = V3::from_array(parent.position().unwrap_or([0.0; 3])) + moved;
        turn = turn_product(parent_turn, turn).normalized();
        scale = [scale[0] * ps[0], scale[1] * ps[1], scale[2] * ps[2]];
        next = parent.parent();
    }
    (at, turn, scale)
}

/// The rotation property (degrees: pitch about x, yaw about y, roll about z)
/// that [`placement_turn`] turns into `q`: the inverse of yaw, then pitch,
/// then roll.
pub fn turn_degrees(q: Quat) -> [f32; 3] {
    let [x, y, z, w] = q.to_xyzw();
    // Rotation matrix entries of R = Ry(yaw) Rx(pitch) Rz(roll).
    let m12 = 2.0 * (y * z - w * x);
    let m02 = 2.0 * (x * z + w * y);
    let m22 = 1.0 - 2.0 * (x * x + y * y);
    let m10 = 2.0 * (x * y + w * z);
    let m11 = 1.0 - 2.0 * (x * x + z * z);
    let pitch = (-m12).clamp(-1.0, 1.0).asin();
    let (yaw, roll) = if m12.abs() < 0.999_999 {
        (m02.atan2(m22), m10.atan2(m11))
    } else {
        // Gimbal lock: put it all in yaw.
        let m00 = 1.0 - 2.0 * (y * y + z * z);
        let m20 = 2.0 * (x * z - w * y);
        ((-m20).atan2(m00), 0.0)
    };
    [pitch.to_degrees(), yaw.to_degrees(), roll.to_degrees()]
}

/// `a` then `b`: the turn `b` makes of `a`'s result (Hamilton product).
pub fn turn_product(a: Quat, b: Quat) -> Quat {
    Quat {
        x: a.w * b.x + a.x * b.w + a.y * b.z - a.z * b.y,
        y: a.w * b.y - a.x * b.z + a.y * b.w + a.z * b.x,
        z: a.w * b.z + a.x * b.y - a.y * b.x + a.z * b.w,
        w: a.w * b.w - a.x * b.x - a.y * b.y - a.z * b.z,
    }
}

/// An instance's rotation property as a turn. The three numbers are
/// degrees. On the Jedi Knight's ship, upright furniture turns only by the
/// second (0, ±90, 180), so it is yaw about the vertical (y); the first is
/// read as pitch about x and the third as roll about z, applied yaw, then
/// pitch, then roll. [verify] the direction of positive yaw, and the order
/// when more than one is non-zero (none on that ship).
pub fn placement_turn(r: [f32; 3]) -> Quat {
    let [pitch, yaw, roll] = r;
    let yaw = Quat::from_axis_degrees(V3::Y, yaw);
    let pitch = Quat::from_axis_degrees(V3::X, pitch);
    let roll = Quat::from_axis_degrees(V3::Z, roll);
    turn_product(yaw, turn_product(pitch, roll))
}

#[cfg(test)]
mod tests {
    use super::*;
    use fmt_swtor::area::{Instance, PARENT, POSITION, Prop, ROTATION};

    #[test]
    fn turn_degrees_inverts_placement_turn() {
        for r in [
            [0.0, 0.0, 0.0],
            [0.0, 90.0, 0.0],
            [17.8, 88.1, -0.6],
            [3.3, -81.6, 7.5],
            [-40.0, 170.0, 25.0],
        ] {
            let back = turn_degrees(placement_turn(r));
            let (a, b) = (placement_turn(r), placement_turn(back));
            let dot = (a.x * b.x + a.y * b.y + a.z * b.z + a.w * b.w).abs();
            assert!(dot > 0.99999, "{r:?} -> {back:?}");
            for k in 0..3 {
                assert!((back[k] - r[k]).abs() < 0.01, "{r:?} -> {back:?}");
            }
        }
    }

    #[test]
    fn a_child_is_placed_in_its_parents_frame() {
        let parent = Instance {
            id: 1,
            asset: 0,
            props: vec![
                (POSITION, Prop::Vec3([10.0, 0.0, 0.0])),
                (ROTATION, Prop::Vec3([0.0, 90.0, 0.0])),
                (fmt_swtor::area::SCALE, Prop::Vec3([0.5; 3])),
            ],
        };
        let child = Instance {
            id: 2,
            asset: 0,
            props: vec![
                (POSITION, Prop::Vec3([0.0, 0.0, 2.0])),
                (PARENT, Prop::Long(1)),
            ],
        };
        let objects = std::collections::HashMap::from([(1u64, &parent), (2u64, &child)]);
        let (at, turn, scale) = world_placement(&objects, &child);
        // 2 units along the parent's z, halved, turned 90 degrees about y.
        let want = V3::from_array([10.0, 0.0, 0.0])
            + placement_turn([0.0, 90.0, 0.0]).rotate(V3::new(0.0, 0.0, 1.0));
        assert!((at - want).length() < 1e-5, "{at:?}");
        assert_eq!(scale, [0.5; 3]);
        assert!((turn_degrees(turn)[1] - 90.0).abs() < 1e-3);
    }

    #[test]
    fn spawner_paths_keep_direct_and_encounter_identity() {
        let (name, fqn, encounter) =
            spawner_identity("\\world\\areas\\ship\\c2n2_ship.spn_c", None);
        assert_eq!(
            (name.as_str(), fqn.as_str()),
            ("c2n2_ship", "world.areas.ship.c2n2_ship")
        );
        assert!(encounter.is_none());
        assert_eq!(
            spawner_kind("\\world\\areas\\ship\\vendor.spn_p"),
            Some(SpawnerKind::Placeable)
        );

        let (name, fqn, encounter) =
            spawner_identity("\\world\\areas\\ship\\SLOT:enc.foo.spn_c", None);
        assert_eq!((name.as_str(), fqn.as_str()), ("foo", "enc.foo"));
        assert_eq!(encounter.unwrap().slot, "SLOT");

        let (_, fqn, encounter) =
            spawner_identity("\\world\\areas\\ship\\enc.foo:SLOT.spn_c", None);
        assert_eq!(fqn, "world.areas.ship.enc.foo");
        assert_eq!(encounter.unwrap().slot, "SLOT");
    }

    #[test]
    fn spawner_rotation_is_composed_with_its_parents() {
        let parent = Instance {
            id: 1,
            asset: 10,
            props: vec![
                (POSITION, Prop::Vec3([10.0, 0.0, 0.0])),
                (ROTATION, Prop::Vec3([0.0, 90.0, 0.0])),
            ],
        };
        let child = Instance {
            id: 2,
            asset: 11,
            props: vec![
                (POSITION, Prop::Vec3([0.0, 0.0, 2.0])),
                (PARENT, Prop::Long(1)),
            ],
        };
        let objects: std::collections::HashMap<u64, &Instance> =
            [(1, &parent), (2, &child)].into_iter().collect();
        let (at, turn) = world_transform(&objects, 2).unwrap();
        // A quarter yaw on the parent takes the child's +z offset to +x.
        assert!((at.x - 12.0).abs() < 1e-4 && at.y.abs() < 1e-4, "{at:?}");
        let forward = turn.rotate(V3::Z);
        assert!(
            (forward.x - 1.0).abs() < 1e-4 && forward.y.abs() < 1e-4,
            "{forward:?}"
        );
    }

    #[test]
    fn a_ring_keeps_the_spawner_and_gives_each_a_place() {
        let one = Spawner {
            name: "a".into(),
            path: "a".into(),
            fqn: "spn.a".into(),
            kind: SpawnerKind::Creature,
            encounter: None,
            encounter_instance: Some(4),
            idle: None,
            position: [10.0, 2.0, 5.0],
            rotation: Quat::IDENTITY,
        };
        assert!(one.ring(0).is_empty());
        let more = one.ring(8);
        assert_eq!(more.len(), 8);
        let mut rolls: Vec<u64> = more.iter().map(Spawner::roll).collect();
        rolls.push(one.roll());
        rolls.sort_unstable();
        rolls.dedup();
        assert_eq!(rolls.len(), 9);
        for copy in &more {
            assert_eq!(copy.position[1], 2.0);
            assert_eq!((&copy.fqn, copy.encounter_instance), (&one.fqn, Some(4)));
            let [dx, dz] = [copy.position[0] - 10.0, copy.position[2] - 5.0];
            assert!(dx.hypot(dz) > 1.4);
        }
    }

    #[test]
    fn placement_yaw_turns_about_the_vertical() {
        let q = placement_turn([0.0, 90.0, 0.0]);
        let up = q.rotate(V3::Y);
        assert!((up.y - 1.0).abs() < 1e-5, "{up:?}");
        // A quarter yaw takes +z to +x (counter-clockwise seen from above).
        let forward = q.rotate(V3::Z);
        assert!(
            (forward.x - 1.0).abs() < 1e-5 && forward.z.abs() < 1e-5,
            "{forward:?}"
        );
        let none = placement_turn([0.0, 0.0, 0.0]);
        assert!(none.same_turn(Quat::IDENTITY, 1e-6));
    }
}
