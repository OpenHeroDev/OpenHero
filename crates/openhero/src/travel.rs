//! Quick Travel bind points, cooldowns, and channelled teleportation.
//!
//! Tracks `mpn.*` bind terminals in the active area, discovers them as the
//! player approaches within [`swtor_world::travel::BIND_DISCOVERY_RADIUS_M`],
//! persists discovered bind points and cooldowns in `saves/<char_id>/travel.txt`,
//! enforces [`crate::hydra_runner::actors::is_quick_travel_forbidden`], and
//! pushes `getsQuickTravelMapNoteData` / `getsMapNoteData` into `flash_hud`.

use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

use bevy::prelude::*;
use swtor_world::travel::{
    BIND_DISCOVERY_RADIUS_M, BindPoint, QUICK_TRAVEL_COOLDOWN_SECS, QuickTravelBlockReason,
    TravelState, bind_points_from_notes, format_bind_name, load_travel_state, save_travel_state,
};

use crate::Game;
use crate::hydra_runner::travel_requests::{self, BindRequest};

/// Quick Travel channel duration in seconds.
pub(crate) const QUICK_TRAVEL_CAST_S: f32 = 3.0;

static SELECTED_BIND: Mutex<Option<u64>> = Mutex::new(None);

/// Records a bind point selection from Flash (`cmdSelectQuickTravelLocation`).
pub(crate) fn select(bind_point_id: u64) {
    if let Ok(mut pending) = SELECTED_BIND.lock() {
        *pending = Some(bind_point_id);
    }
}

#[derive(Debug, Clone)]
pub(crate) struct QuickTravelChannel {
    pub target: BindPoint,
    pub start_feet: [f32; 3],
    pub elapsed_s: f32,
    pub duration_s: f32,
}

/// Active area's Quick Travel bind points and character persistence state.
#[derive(Resource, Default)]
pub(crate) struct QuickTravel {
    pub area: String,
    pub toon: Option<u32>,
    pub points: Vec<BindPoint>,
    pub state: TravelState,
    pub channel: Option<QuickTravelChannel>,
    pub last_sync_hash: u64,
}

fn char_id(toon: Option<u32>) -> String {
    toon.map_or_else(
        || swtor_world::save::DEFAULT_CHAR_ID.to_string(),
        |id| id.to_string(),
    )
}

fn now_unix_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

fn compute_sync_hash(points: &[BindPoint], state: &TravelState, forbidden: bool) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    points.len().hash(&mut h);
    for bp in points {
        bp.id.hash(&mut h);
        state.is_discovered(&bp.record).hash(&mut h);
    }
    state.quick_travel_cooldown_until.hash(&mut h);
    forbidden.hash(&mut h);
    h.finish()
}

/// Whether the player may not Quick Travel from where they stand: a script
/// forbids it, or they are in an exhaustion zone.
fn travel_forbidden() -> bool {
    crate::hydra_runner::actors::is_quick_travel_forbidden() || travel_requests::in_exhaustion()
}

/// The area's bind points. A script can also bind the character to a map
/// note that is not a bind terminal, and that note is then one of them.
fn area_bind_points(
    notes: &[swtor_world::map_notes::AreaNote],
    state: &TravelState,
) -> Vec<BindPoint> {
    let mut points = bind_points_from_notes(notes);
    for note in notes {
        if state.is_discovered(&note.record)
            && !points
                .iter()
                .any(|p| p.record.eq_ignore_ascii_case(&note.record))
        {
            points.push(BindPoint {
                id: note.id,
                record: note.record.clone(),
                name: note
                    .text
                    .as_deref()
                    .map(str::trim)
                    .filter(|t| !t.is_empty())
                    .map_or_else(|| format_bind_name(&note.record), str::to_string),
                position: note.at,
                pages: note.pages.clone(),
            });
        }
    }
    points
}

/// Gives the character the bind points scripts asked for. Answers whether
/// any was new to them.
fn apply_binds(qt: &mut QuickTravel, log: &mut Vec<String>, requests: Vec<BindRequest>) -> bool {
    let mut changed = false;
    for request in requests {
        match request {
            // The HUD already tells the player about a discovery.
            BindRequest::Discover(record) => changed |= qt.state.mark_discovered(&record),
            BindRequest::Bind(record) => {
                changed |= qt.state.mark_discovered(&record);
                log.push(format!(
                    "You can now Quick Travel to {}.",
                    format_bind_name(&record)
                ));
            }
        }
    }
    changed
}

/// Reloads bind points on area change, discovers nearby bind terminals, and
/// pushes Quick Travel map note data to `flash_hud`.
pub(crate) fn track(
    mut qt: ResMut<QuickTravel>,
    mut game: ResMut<Game>,
    area: Option<Res<viewer::AreaPlay>>,
    install: Option<Res<viewer::SharedInstall>>,
    catalog: Option<Res<viewer::SharedCatalog>>,
    walk: Option<Res<viewer::Walk>>,
) {
    let toon = crate::story::current_toon();
    if qt.toon != toon {
        qt.toon = toon;
        let id = char_id(toon);
        qt.state = ::input::settings_dir()
            .map(|dir| load_travel_state(&dir, &id))
            .unwrap_or_default();
        qt.last_sync_hash = 0;
    }

    // Nothing is found or saved during a scene. The player still stands at the
    // bind point when it is over.
    let held = game.saves_held();
    if !held && apply_binds(&mut qt, &mut game.log, travel_requests::take_binds()) {
        // The area's points are read again, because one may be new.
        qt.area.clear();
        if let Some(dir) = ::input::settings_dir() {
            let _ = save_travel_state(&dir, &char_id(qt.toon), &qt.state);
        }
    }

    let Some(area) = area else {
        return;
    };
    if qt.area != area.id {
        qt.area = area.id.clone();
        qt.channel = None;
        qt.last_sync_hash = 0;
        qt.points = match (install.as_ref(), catalog.as_ref()) {
            (Some(inst), Some(cat)) => {
                let notes = swtor_world::map_notes::load(&inst.0, &cat.0, &area.id);
                area_bind_points(&notes, &qt.state)
            }
            _ => Vec::new(),
        };
    }

    if let Some(walk) = walk.as_ref().filter(|_| !held) {
        let qt = &mut *qt;
        let feet = viewer::area_to_bevy(walk.motion.feet).to_array();
        let unlocked = qt
            .state
            .discover_nearby(&qt.points, feet, BIND_DISCOVERY_RADIUS_M);
        if !unlocked.is_empty() {
            for name in &unlocked {
                game.log
                    .push(format!("You've discovered a new bind point: {name}."));
            }
            if let Some(dir) = ::input::settings_dir() {
                let _ = save_travel_state(&dir, &char_id(qt.toon), &qt.state);
            }
        }
    }

    let forbidden = travel_forbidden();
    let sync_hash = compute_sync_hash(&qt.points, &qt.state, forbidden);
    if sync_hash != qt.last_sync_hash {
        qt.last_sync_hash = sync_hash;
        #[cfg(feature = "flash_hud")]
        push_quick_travel_answers(&qt.points, &qt.state, now_unix_secs(), forbidden);
    }
}

#[cfg(feature = "flash_hud")]
fn push_quick_travel_answers(
    points: &[BindPoint],
    state: &TravelState,
    now_secs: u64,
    forbidden: bool,
) {
    use flash_hud::Value;
    let ready = !forbidden && state.cooldown_remaining(now_secs) == 0;
    let mut flat = Vec::with_capacity(points.len() * 7);
    let mut batch: Vec<(String, Value)> = Vec::with_capacity(points.len() + 1);
    for bp in points {
        let discovered = state.is_discovered(&bp.record);
        let variable_id = if discovered { bp.id as f64 } else { 0.0 };
        let entry = vec![
            Value::String(bp.name.clone()),
            Value::Number(variable_id),
            Value::Number(bp.id as f64),
            Value::Number(bp.id as f64),
            Value::Bool(!discovered),
            Value::Number(0.0),
            Value::Bool(discovered && ready),
        ];
        flat.extend(entry.iter().cloned());
        batch.push((format!("getsMapNoteData:{}", bp.id), Value::List(entry)));
    }
    batch.push(("getsQuickTravelMapNoteData".to_string(), Value::List(flat)));
    flash_hud::set_answers_batch(batch);
}

/// Validates and starts a Quick Travel channel to `bind_point_id`.
pub(crate) fn start_quick_travel(
    qt: &mut QuickTravel,
    log: &mut Vec<String>,
    walk: &viewer::Walk,
    bind_point_id: u64,
    now_secs: u64,
    forbidden: bool,
) -> bool {
    let Some(target) = qt.points.iter().find(|bp| bp.id == bind_point_id).cloned() else {
        log.push("Unknown Quick Travel bind point.".to_string());
        return false;
    };
    // Bind points stand at medical centers. The data does not link the two,
    // so a closed medical center closes the bind points within the distance
    // at which a bind point is discovered.
    if travel_requests::closed_center_near(target.position, BIND_DISCOVERY_RADIUS_M) {
        log.push(format!("{} is closed.", target.name));
        return false;
    }
    match qt
        .state
        .can_quick_travel(&target.record, now_secs, forbidden)
    {
        Ok(()) => {
            let feet = viewer::area_to_bevy(walk.motion.feet).to_array();
            qt.channel = Some(QuickTravelChannel {
                target: target.clone(),
                start_feet: feet,
                elapsed_s: 0.0,
                duration_s: QUICK_TRAVEL_CAST_S,
            });
            log.push(format!("Quick Traveling to {}...", target.name));
            true
        }
        Err(QuickTravelBlockReason::ForbiddenByArea) => {
            log.push("You cannot Quick Travel from this area.".to_string());
            false
        }
        Err(QuickTravelBlockReason::Undiscovered) => {
            log.push("You have not discovered that bind point yet.".to_string());
            false
        }
        Err(QuickTravelBlockReason::OnCooldown { remaining_secs }) => {
            log.push(format!(
                "Quick Travel is on cooldown ({remaining_secs}s remaining)."
            ));
            false
        }
    }
}

/// Processes pending Flash bind-point selections and advances any active
/// Quick Travel channel bar, teleporting the player on completion.
pub(crate) fn run_channel(
    mut qt: ResMut<QuickTravel>,
    mut game: ResMut<Game>,
    mut walk: Option<ResMut<viewer::Walk>>,
    time: Res<Time>,
    #[cfg(feature = "flash_hud")] overlay: Option<Res<crate::flash::Overlay>>,
) {
    let Some(walk) = walk.as_deref_mut() else {
        return;
    };
    let forbidden = travel_forbidden();
    let now_secs = now_unix_secs();

    if let Some(bind_id) = SELECTED_BIND.lock().ok().and_then(|mut s| s.take())
        && start_quick_travel(&mut qt, &mut game.log, walk, bind_id, now_secs, forbidden)
    {
        #[cfg(feature = "flash_hud")]
        if let Some(o) = overlay.as_deref() {
            o.thread
                .invoke("showQuickTravelMap", vec![flash_hud::Value::Bool(false)]);
        }
    }

    let Some(mut ch) = qt.channel.take() else {
        return;
    };
    if forbidden {
        game.log
            .push("Quick Travel cancelled: restricted in this area.".to_string());
        return;
    }
    if game.saves_held() {
        game.log
            .push("Quick Travel interrupted by a conversation.".to_string());
        return;
    }
    let current_feet = viewer::area_to_bevy(walk.motion.feet).to_array();
    let moved_sq =
        (current_feet[0] - ch.start_feet[0]).powi(2) + (current_feet[2] - ch.start_feet[2]).powi(2);
    if moved_sq > 0.25 {
        game.log
            .push("Quick Travel interrupted by movement.".to_string());
        return;
    }

    ch.elapsed_s += time.delta_secs();
    if ch.elapsed_s < ch.duration_s {
        qt.channel = Some(ch);
        return;
    }

    let placed = Vec3::from(ch.target.position);
    let settled = viewer::area_to_bevy(
        walk.collision
            .spawn_feet(&walk.body, viewer::bevy_to_area(placed)),
    );
    walk.motion = viewer::collision::Motion {
        feet: viewer::bevy_to_area(settled),
        ..Default::default()
    };
    if let Some(player) = game
        .world
        .units
        .iter_mut()
        .find(|u| u.id == sim::demo::PLAYER)
    {
        player.position = viewer::from_bevy(settled).map(|v| v.round() as i32);
    }
    qt.state
        .trigger_cooldown(now_secs, QUICK_TRAVEL_COOLDOWN_SECS);
    qt.last_sync_hash = 0;
    if let Some(dir) = ::input::settings_dir() {
        let _ = save_travel_state(&dir, &char_id(qt.toon), &qt.state);
    }
    game.log.push(format!("Arrived at {}.", ch.target.name));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_bind(id: u64, record: &str, name: &str, pos: [f32; 3]) -> BindPoint {
        BindPoint {
            id,
            record: record.into(),
            name: name.into(),
            position: pos,
            pages: vec!["map_tython".into()],
        }
    }

    #[test]
    fn quick_travel_enforces_discovery_cooldown_and_hydra_forbidden() {
        crate::hydra_runner::actors::set_quick_travel_forbidden(false);
        let mut qt = QuickTravel {
            area: "tython".into(),
            points: vec![test_bind(
                42,
                "mpn.location.tython.bindpoint.temple",
                "Jedi Temple",
                [10.0, 0.0, 20.0],
            )],
            ..Default::default()
        };
        let mut log = Vec::new();
        let walk = viewer::Walk::default();

        // Undiscovered bind point is rejected.
        assert!(!start_quick_travel(
            &mut qt,
            &mut log,
            &walk,
            42,
            1000,
            crate::hydra_runner::actors::is_quick_travel_forbidden()
        ));

        // Approach and discover.
        let unlocked =
            qt.state
                .discover_nearby(&qt.points, [12.0, 0.0, 20.0], BIND_DISCOVERY_RADIUS_M);
        assert_eq!(unlocked, vec!["Jedi Temple"]);

        // Hydra forbidden blocks Quick Travel.
        crate::hydra_runner::actors::set_quick_travel_forbidden(true);
        assert!(crate::hydra_runner::actors::is_quick_travel_forbidden());
        assert!(!start_quick_travel(
            &mut qt,
            &mut log,
            &walk,
            42,
            1000,
            crate::hydra_runner::actors::is_quick_travel_forbidden()
        ));

        // When allowed and off cooldown, channel starts.
        crate::hydra_runner::actors::set_quick_travel_forbidden(false);
        assert!(start_quick_travel(
            &mut qt,
            &mut log,
            &walk,
            42,
            1000,
            crate::hydra_runner::actors::is_quick_travel_forbidden()
        ));
        assert!(qt.channel.is_some());

        // Cooldown blocks subsequent Quick Travel until expired.
        qt.state.trigger_cooldown(1000, QUICK_TRAVEL_COOLDOWN_SECS);
        assert!(!start_quick_travel(
            &mut qt, &mut log, &walk, 42, 1100, false
        ));
        assert!(start_quick_travel(
            &mut qt, &mut log, &walk, 42, 1360, false
        ));
    }

    #[test]
    fn a_script_binds_to_any_map_note() {
        let note = swtor_world::map_notes::AreaNote {
            id: 5,
            at: [1.0, 2.0, 3.0],
            pages: vec![],
            record: "mpn.location.korriban.hearthstone.sith_academy".into(),
            icon: String::new(),
            hidden: false,
            hidden_on_minimap: false,
            offmap_arrow: false,
            breadcrumb_only: false,
            do_not_breadcrumb: false,
            show_ghosted: false,
            rotation_y: 0.0,
            text: None,
            taxi: None,
            link_area: None,
            link_map: None,
            metadata_int: None,
            metadata_id: None,
        };
        let mut qt = QuickTravel::default();
        let mut log = Vec::new();
        assert!(area_bind_points(std::slice::from_ref(&note), &qt.state).is_empty());
        let bind = || vec![BindRequest::Bind(note.record.clone())];
        assert!(apply_binds(&mut qt, &mut log, bind()));
        assert_eq!(log, ["You can now Quick Travel to Sith Academy."]);
        assert!(!apply_binds(&mut qt, &mut log, bind()), "already saved");
        qt.points = area_bind_points(std::slice::from_ref(&note), &qt.state);
        assert_eq!(qt.points.len(), 1);
        let walk = viewer::Walk::default();
        assert!(start_quick_travel(
            &mut qt, &mut log, &walk, 5, 1_000, false
        ));
    }

    #[test]
    fn a_closed_medical_center_closes_its_bind_point() {
        let _guard = crate::hydra_runner::test_guard();
        let at = [900.0, 5.0, 900.0];
        let record = "mpn.test.bindpoint.clinic";
        let mut qt = QuickTravel {
            points: vec![test_bind(7, record, "Clinic", at)],
            ..Default::default()
        };
        qt.state.mark_discovered(record);
        let mut log = Vec::new();
        let walk = viewer::Walk::default();
        travel_requests::set_center_closed([905.0, 5.0, 900.0], true);
        assert!(!start_quick_travel(
            &mut qt, &mut log, &walk, 7, 1_000, false
        ));
        travel_requests::set_center_closed([905.0, 5.0, 900.0], false);
        assert!(start_quick_travel(
            &mut qt, &mut log, &walk, 7, 1_000, false
        ));
    }
}
