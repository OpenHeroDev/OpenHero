//! Quick Travel bind points, cooldowns, and `travel.txt` persistence.
//!
//! Discovers nearby `mpn.*` bind terminals as the player approaches them,
//! persists unlocked bind points and Quick Travel cooldown timestamps in
//! `saves/<char_id>/travel.txt` via [`crate::save::travel_path`], and gates
//! Quick Travel on discovery, cooldown, and Hydra restriction flags.

use std::collections::HashSet;
use std::path::Path;

use swtor_world::map_notes::AreaNote;
use crate::save::{SCHEMA_VERSION, atomic_write_str, travel_path};

/// Proximity radius in metres within which a bind terminal is discovered.
pub const BIND_DISCOVERY_RADIUS_M: f32 = 15.0;

/// Default Quick Travel cooldown in seconds (6 minutes).
pub const QUICK_TRAVEL_COOLDOWN_SECS: u64 = 360;

/// One Quick Travel bind terminal extracted from an area's map notes.
#[derive(Debug, Clone, PartialEq)]
pub struct BindPoint {
    pub id: u64,
    pub record: String,
    pub name: String,
    /// Position in metres (Bevy world space).
    pub position: [f32; 3],
    pub pages: Vec<String>,
}

/// Reason why Quick Travel cannot be started right now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QuickTravelBlockReason {
    ForbiddenByArea,
    Undiscovered,
    OnCooldown { remaining_secs: u64 },
}

/// Per-character travel state persisted in `saves/<char_id>/travel.txt`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TravelState {
    pub discovered_binds: HashSet<String>,
    pub quick_travel_cooldown_until: u64,
    pub docked_area: Option<String>,
    pub docked_path: Option<String>,
}

impl TravelState {
    /// Returns `true` when `record` has been discovered by this character.
    pub fn is_discovered(&self, record: &str) -> bool {
        let key = record.trim().to_ascii_lowercase();
        !key.is_empty() && self.discovered_binds.contains(&key)
    }

    /// Marks `record` as discovered, returning `true` if it was newly added.
    pub fn mark_discovered(&mut self, record: &str) -> bool {
        let key = record.trim().to_ascii_lowercase();
        if key.is_empty() {
            return false;
        }
        self.discovered_binds.insert(key)
    }

    /// Discovers any bind points within `radius_m` of `player_pos` (metres)
    /// and returns the display names of newly discovered bind points.
    pub fn discover_nearby(
        &mut self,
        points: &[BindPoint],
        player_pos: [f32; 3],
        radius_m: f32,
    ) -> Vec<String> {
        let r2 = radius_m * radius_m;
        let mut unlocked = Vec::new();
        for bp in points {
            let dx = bp.position[0] - player_pos[0];
            let dy = bp.position[1] - player_pos[1];
            let dz = bp.position[2] - player_pos[2];
            if dx * dx + dy * dy + dz * dz <= r2 && self.mark_discovered(&bp.record) {
                unlocked.push(bp.name.clone());
            }
        }
        unlocked
    }

    /// Returns remaining Quick Travel cooldown seconds at `now_secs`.
    pub fn cooldown_remaining(&self, now_secs: u64) -> u64 {
        self.quick_travel_cooldown_until.saturating_sub(now_secs)
    }

    /// Checks whether Quick Travel to `record` is allowed at `now_secs`.
    pub fn can_quick_travel(
        &self,
        record: &str,
        now_secs: u64,
        forbidden: bool,
    ) -> Result<(), QuickTravelBlockReason> {
        if forbidden {
            return Err(QuickTravelBlockReason::ForbiddenByArea);
        }
        if !self.is_discovered(record) {
            return Err(QuickTravelBlockReason::Undiscovered);
        }
        let remaining_secs = self.cooldown_remaining(now_secs);
        if remaining_secs > 0 {
            return Err(QuickTravelBlockReason::OnCooldown { remaining_secs });
        }
        Ok(())
    }

    /// Starts the Quick Travel cooldown at `now_secs` for `cooldown_secs`.
    pub fn trigger_cooldown(&mut self, now_secs: u64, cooldown_secs: u64) {
        self.quick_travel_cooldown_until = now_secs.saturating_add(cooldown_secs);
    }
}

/// One reachable planetary destination for the player ship's Galaxy Map console.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GalaxyDestination {
    pub area_id: String,
    pub name: String,
    pub faction: Option<String>,
    pub region: String,
    pub skyscene_room: String,
    pub min_level: u8,
    pub max_level: u8,
}

fn is_excluded_from_galaxy_map(name_lower: &str) -> bool {
    const EXCLUDED_KEYWORDS: [&str; 28] = [
        "defender",
        "fury",
        "x-70",
        "d5-mantis",
        "xs freighter",
        "bt-7",
        "apartment",
        "sky palace",
        "homestead",
        "retreat",
        "mobile base",
        "hideout",
        "noble estate",
        "penthouse",
        "safehouse",
        "villa",
        "farmstead",
        "warzone",
        "huttball",
        "voidstar",
        "novare coast",
        "ancient hypergates",
        "civil war",
        "proving grounds",
        "escort",
        "ambush",
        "sweep",
        "galaxy map",
    ];
    if EXCLUDED_KEYWORDS.iter().any(|kw| name_lower.contains(kw)) {
        return true;
    }
    // Exclude operations, flashpoints, and story-only instanced chapters.
    const NON_PLANET_AREAS: [&str; 26] = [
        "eternity vault",
        "karagga",
        "explosive conflict",
        "terror from beyond",
        "scum and villainy",
        "dread fortress",
        "dread palace",
        "ravagers",
        "temple of sacrifice",
        "gods from the machine",
        "nature of progress",
        "r-4 anomaly",
        "children of nul",
        "black talon",
        "esseles",
        "hammer station",
        "athiss",
        "mandalorian raiders",
        "cademimu",
        "colicoid",
        "red reaper",
        "taral v",
        "maelstrom prison",
        "boarding party",
        "foundry",
        "directive 7",
    ];
    NON_PLANET_AREAS.iter().any(|kw| name_lower.contains(kw))
}

fn infer_galaxy_metadata(name: &str) -> (&'static str, &'static str, u8, u8) {
    let lower = name.to_ascii_lowercase();
    if lower.contains("korriban") {
        ("Seat of the Empire", "skyscene_korriban", 1, 10)
    } else if lower.contains("hutta") {
        ("Hutt Space", "skyscene_hutta", 1, 10)
    } else if lower.contains("tython") {
        ("Deep Core", "skyscene_tython", 1, 10)
    } else if lower.contains("ord mantell") {
        ("Core Worlds", "skyscene_ord_mantell", 1, 10)
    } else if lower.contains("coruscant") {
        ("Core Worlds", "skyscene_coruscant", 10, 16)
    } else if lower.contains("dromund kaas") {
        ("Seat of the Empire", "skyscene_dromund_kaas", 10, 16)
    } else if lower.contains("fleet") {
        ("Galactic Core", "skyscene", 10, 80)
    } else if lower.contains("balmorra") {
        ("Core Worlds", "skyscene_balmorra", 16, 20)
    } else if lower.contains("taris") {
        ("Outer Rim", "skyscene_taris", 16, 20)
    } else if lower.contains("nar shaddaa") {
        ("Hutt Space", "skyscene_nar_shaddaa", 20, 24)
    } else if lower.contains("tatooine") {
        ("Outer Rim", "skyscene_tatooine", 24, 28)
    } else if lower.contains("alderaan") {
        ("Core Worlds", "skyscene_alderaan", 28, 32)
    } else if lower.contains("quesh") {
        ("Hutt Space", "skyscene_quesh", 36, 37)
    } else if lower.contains("hoth") {
        ("Outer Rim", "skyscene_hoth", 37, 41)
    } else if lower.contains("belsavis") {
        ("Outer Rim", "skyscene_belsavis", 41, 44)
    } else if lower.contains("voss") {
        ("Outer Rim", "skyscene_voss", 44, 47)
    } else if lower.contains("corellia") {
        ("Core Worlds", "skyscene_corellia", 47, 50)
    } else if lower.contains("ilum") {
        ("Unknown Regions", "skyscene_ilum", 50, 50)
    } else if lower.contains("makeb") {
        ("Hutt Space", "skyscene_makeb", 50, 55)
    } else if lower.contains("oricon") {
        ("Outer Rim", "skyscene_oricon", 55, 55)
    } else if lower.contains("rishi") || lower.contains("yavin") {
        ("Outer Rim", "skyscene_rishi", 55, 60)
    } else if lower.contains("odessen") || lower.contains("zakuul") {
        ("Wild Space", "skyscene_odessen", 60, 70)
    } else if lower.contains("ossus") || lower.contains("onderon") || lower.contains("mek-sha") {
        ("Outer Rim", "skyscene_onderon", 70, 75)
    } else {
        ("Outer Rim", "skyscene", 1, 80)
    }
}

/// Filters `areas` (from `data/areas.txt` / `mapAreasDataProto`) to reachable
/// planetary spaceports, fleets, and orbital stations for the player's faction.
pub fn galaxy_destinations_from_areas(
    areas: &[swtor_world::arealist::Area],
    republic: Option<bool>,
) -> Vec<GalaxyDestination> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    for area in areas {
        if area.id.is_empty() || !seen.insert(area.id.clone()) {
            continue;
        }
        let raw_name = if area.name.trim().is_empty() {
            area.id.as_str()
        } else {
            area.name.trim()
        };
        let lower = raw_name.to_ascii_lowercase();
        if is_excluded_from_galaxy_map(&lower) {
            continue;
        }
        let faction = if lower.starts_with("(republic)") {
            Some("republic".to_string())
        } else if lower.starts_with("(empire)") {
            Some("empire".to_string())
        } else {
            None
        };
        if let (Some(is_rep), Some(fac)) = (republic, faction.as_deref()) {
            if (is_rep && fac == "empire") || (!is_rep && fac == "republic") {
                continue;
            }
        }
        let clean_name = raw_name
            .trim_start_matches("(Republic)")
            .trim_start_matches("(Empire)")
            .trim()
            .to_string();
        let (region, skyscene_room, min_level, max_level) = infer_galaxy_metadata(&clean_name);
        out.push(GalaxyDestination {
            area_id: area.id.clone(),
            name: clean_name,
            faction,
            region: region.to_string(),
            skyscene_room: skyscene_room.to_string(),
            min_level,
            max_level,
        });
    }
    out
}

/// Updates `docked_area` and `docked_path` in `saves/<char_id>/travel.txt`,
/// preserving discovered bind points, cooldowns, and taxi records.
pub fn set_docked_destination(
    settings_dir: &Path,
    char_id: &str,
    area_id: &str,
    path: Option<&str>,
) -> std::io::Result<TravelState> {
    let mut state = load_travel_state(settings_dir, char_id);
    state.docked_area = Some(area_id.to_string());
    state.docked_path = path.map(str::to_string);
    save_travel_state(settings_dir, char_id, &state)?;
    Ok(state)
}

/// Reads the ship's currently docked `(area_id, path)` from `travel.txt`.
pub fn docked_destination(settings_dir: &Path, char_id: &str) -> Option<(String, Option<String>)> {
    let state = load_travel_state(settings_dir, char_id);
    state.docked_area.map(|area| (area, state.docked_path))
}

/// Returns `true` when `note` represents a Quick Travel bind terminal.
pub fn is_bind_point_note(note: &AreaNote) -> bool {
    let icon = note.icon.to_ascii_lowercase();
    let rec = note.record.to_ascii_lowercase();
    icon == "bindpoint"
        || icon.contains("bindpoint")
        || rec.contains(".bindpoint")
        || rec.contains("bind_point")
}

/// Formats a readable bind point name from an `mpn.*` record name.
pub fn format_bind_name(record: &str) -> String {
    let stem = record.rsplit('.').next().unwrap_or(record);
    let mut words = Vec::new();
    for raw in stem.split('_') {
        if raw.is_empty() {
            continue;
        }
        let lower = raw.to_ascii_lowercase();
        let is_numbered_prefix = |prefix: &str| {
            lower
                .strip_prefix(prefix)
                .is_some_and(|rest| !rest.is_empty() && rest.chars().all(|c| c.is_ascii_digit()))
        };
        if is_numbered_prefix("hub")
            || is_numbered_prefix("poi")
            || lower == "bindpoint"
            || lower == "bind"
            || lower == "mpn"
        {
            continue;
        }
        let mut chars = raw.chars();
        if let Some(first) = chars.next() {
            let mut word = first.to_ascii_uppercase().to_string();
            word.push_str(&chars.as_str().to_ascii_lowercase());
            words.push(word);
        }
    }
    if words.is_empty() {
        stem.to_string()
    } else {
        words.join(" ")
    }
}

/// Extracts deduplicated Quick Travel bind points from an area's map notes.
pub fn bind_points_from_notes(notes: &[AreaNote]) -> Vec<BindPoint> {
    let mut points: Vec<BindPoint> = Vec::new();
    for note in notes {
        if !is_bind_point_note(note) {
            continue;
        }
        let key = note.record.to_ascii_lowercase();
        if points
            .iter()
            .any(|existing| existing.record.eq_ignore_ascii_case(&key))
        {
            continue;
        }
        let name = note
            .text
            .as_deref()
            .map(str::trim)
            .filter(|t| !t.is_empty())
            .map(str::to_string)
            .unwrap_or_else(|| format_bind_name(&note.record));
        points.push(BindPoint {
            id: note.id,
            record: note.record.clone(),
            name,
            position: note.at,
            pages: note.pages.clone(),
        });
    }
    points.sort_by_key(|bp| bp.name.to_ascii_lowercase());
    points
}

/// Loads [`TravelState`] from `saves/<char_id>/travel.txt`.
pub fn load_travel_state(settings_dir: &Path, char_id: &str) -> TravelState {
    let Ok(text) = std::fs::read_to_string(travel_path(settings_dir, char_id)) else {
        return TravelState::default();
    };
    parse_travel_state(&text)
}

/// Parses [`TravelState`] from the text contents of `travel.txt`.
pub fn parse_travel_state(text: &str) -> TravelState {
    let mut state = TravelState::default();
    for raw_line in text.lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let (key, val) = if let Some((k, v)) = line.split_once('=') {
            let k = k.trim();
            if !k.contains(' ') {
                (k, v.trim())
            } else {
                line.split_once(' ')
                    .map_or((line, ""), |(k, v)| (k.trim(), v.trim()))
            }
        } else {
            line.split_once(' ')
                .map_or((line, ""), |(k, v)| (k.trim(), v.trim()))
        };
        match key {
            "bind" if !val.is_empty() => {
                state.mark_discovered(val);
            }
            "qt_cooldown_until" => {
                if let Ok(ts) = val.parse::<u64>() {
                    state.quick_travel_cooldown_until = ts;
                }
            }
            "docked_area" if !val.is_empty() => {
                state.docked_area = Some(val.to_string());
            }
            "docked_path" if !val.is_empty() => {
                state.docked_path = Some(val.to_string());
            }
            _ => {}
        }
    }
    state
}

/// Atomically saves [`TravelState`] to `saves/<char_id>/travel.txt` while
/// preserving `taxi` and any other unrelated keys.
pub fn save_travel_state(
    settings_dir: &Path,
    char_id: &str,
    state: &TravelState,
) -> std::io::Result<()> {
    let path = travel_path(settings_dir, char_id);
    let mut preserved = Vec::new();
    if let Ok(existing) = std::fs::read_to_string(&path) {
        for raw_line in existing.lines() {
            let line = raw_line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let key = line
                .split(['=', ' '])
                .next()
                .unwrap_or("")
                .trim();
            if !matches!(
                key,
                "schema_version" | "bind" | "qt_cooldown_until" | "docked_area" | "docked_path"
            ) {
                preserved.push(line.to_string());
            }
        }
    }
    let mut binds: Vec<String> = state.discovered_binds.iter().cloned().collect();
    binds.sort();
    binds.dedup();
    let mut out = format!("schema_version = {SCHEMA_VERSION}\n");
    for line in preserved {
        out.push_str(&line);
        out.push('\n');
    }
    out.push_str(&format!(
        "qt_cooldown_until {}\n",
        state.quick_travel_cooldown_until
    ));
    if let Some(area) = state.docked_area.as_deref() {
        out.push_str(&format!("docked_area {area}\n"));
    }
    if let Some(dock_path) = state.docked_path.as_deref() {
        out.push_str(&format!("docked_path {dock_path}\n"));
    }
    for bind in binds {
        out.push_str(&format!("bind {bind}\n"));
    }
    atomic_write_str(&path, &out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn note(id: u64, record: &str, icon: &str, text: Option<&str>, at: [f32; 3]) -> AreaNote {
        AreaNote {
            id,
            at,
            pages: vec!["map_tython_overworld".into()],
            record: record.into(),
            icon: icon.into(),
            hidden: false,
            hidden_on_minimap: false,
            offmap_arrow: false,
            breadcrumb_only: false,
            do_not_breadcrumb: false,
            show_ghosted: false,
            rotation_y: 0.0,
            text: text.map(str::to_string),
            taxi: None,
            link_area: None,
            link_map: None,
            metadata_int: None,
            metadata_id: None,
        }
    }

    #[test]
    fn extracts_and_discovers_nearby_bind_points() {
        let notes = vec![
            note(
                10,
                "mpn.location.tython.bindpoint.jedi_temple",
                "BindPoint",
                Some("Jedi Temple"),
                [100.0, 5.0, -40.0],
            ),
            note(
                11,
                "mpn.location.tython.bindpoint.poi05_kalikori_village",
                "BindPoint",
                None,
                [400.0, 10.0, 200.0],
            ),
            note(
                12,
                "mpn.location.tython.taxi.jeditemple",
                "Taxi",
                Some("Taxi Pad"),
                [102.0, 5.0, -40.0],
            ),
        ];
        let binds = bind_points_from_notes(&notes);
        assert_eq!(binds.len(), 2);
        assert_eq!(binds[0].name, "Jedi Temple");
        assert_eq!(binds[1].name, "Kalikori Village");

        let mut state = TravelState::default();
        let unlocked = state.discover_nearby(&binds, [105.0, 5.0, -40.0], BIND_DISCOVERY_RADIUS_M);
        assert_eq!(unlocked, vec!["Jedi Temple"]);
        assert!(state.is_discovered("mpn.location.tython.bindpoint.jedi_temple"));
        assert!(!state.is_discovered("mpn.location.tython.bindpoint.poi05_kalikori_village"));
    }

    #[test]
    fn enforces_cooldown_and_forbidden_gating() {
        let mut state = TravelState::default();
        let rec = "mpn.location.tython.bindpoint.jedi_temple";
        assert_eq!(
            state.can_quick_travel(rec, 1000, false),
            Err(QuickTravelBlockReason::Undiscovered)
        );
        state.mark_discovered(rec);
        assert_eq!(state.can_quick_travel(rec, 1000, false), Ok(()));
        assert_eq!(
            state.can_quick_travel(rec, 1000, true),
            Err(QuickTravelBlockReason::ForbiddenByArea)
        );

        state.trigger_cooldown(1000, QUICK_TRAVEL_COOLDOWN_SECS);
        assert_eq!(
            state.can_quick_travel(rec, 1100, false),
            Err(QuickTravelBlockReason::OnCooldown {
                remaining_secs: 260
            })
        );
        assert_eq!(state.can_quick_travel(rec, 1360, false), Ok(()));
    }

    #[test]
    fn persists_travel_txt_while_preserving_taxi_records() {
        let dir = std::env::temp_dir().join(format!(
            "openhero_travel_test_{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        crate::save::save_discovered_taxis(
            &dir,
            "char_1",
            &["tax.location.tython.jeditemple".to_string()],
        )
        .unwrap();

        let mut state = TravelState {
            quick_travel_cooldown_until: 12_345,
            docked_area: Some("4611686019869492753".into()),
            ..Default::default()
        };
        state.mark_discovered("mpn.location.tython.bindpoint.jedi_temple");
        save_travel_state(&dir, "char_1", &state).unwrap();

        let loaded = load_travel_state(&dir, "char_1");
        assert_eq!(loaded, state);
        let taxis = crate::save::load_discovered_taxis(&dir, "char_1").unwrap();
        assert_eq!(taxis, vec!["tax.location.tython.jeditemple"]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn filters_galaxy_destinations_and_persists_docked_planet() {
        let areas = vec![
            swtor_world::arealist::Area {
                id: "4611686019869492753".into(),
                name: "(Republic) Tython".into(),
            },
            swtor_world::arealist::Area {
                id: "4611686022825732973".into(),
                name: "(Empire) Korriban".into(),
            },
            swtor_world::arealist::Area {
                id: "4611686018427650020".into(),
                name: "Tatooine".into(),
            },
            swtor_world::arealist::Area {
                id: "4611686051284476033".into(),
                name: "(Republic) Defender (Jedi Knight)".into(),
            },
            swtor_world::arealist::Area {
                id: "4611686073553282778".into(),
                name: "Huttball".into(),
            },
        ];
        let rep = galaxy_destinations_from_areas(&areas, Some(true));
        assert_eq!(rep.len(), 2);
        assert_eq!(rep[0].name, "Tython");
        assert_eq!(rep[0].skyscene_room, "skyscene_tython");
        assert_eq!(rep[1].name, "Tatooine");

        let dir = std::env::temp_dir().join(format!(
            "openhero_docked_test_{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        set_docked_destination(&dir, "char_2", "4611686018427650020", Some("arrival_republic"))
            .unwrap();
        assert_eq!(
            docked_destination(&dir, "char_2"),
            Some((
                "4611686018427650020".to_string(),
                Some("arrival_republic".to_string())
            ))
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}
