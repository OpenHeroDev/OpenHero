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
    TravelState, bind_points_from_notes, load_travel_state, save_travel_state,
};

use crate::Game;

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
                bind_points_from_notes(&notes)
            }
            _ => Vec::new(),
        };
    }

    if let Some(walk) = walk.as_ref() {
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

    let forbidden = crate::hydra_runner::actors::is_quick_travel_forbidden();
    let sync_hash = compute_sync_hash(&qt.points, &qt.state, forbidden);
    if sync_hash != qt.last_sync_hash {
        qt.last_sync_hash = sync_hash;
        #[cfg(feature = "flash_hud")]
        push_quick_travel_answers(
            &qt.points,
            &qt.state,
            now_unix_secs(),
            forbidden,
        );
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
    let forbidden = crate::hydra_runner::actors::is_quick_travel_forbidden();
    let now_secs = now_unix_secs();

    if let Some(bind_id) = SELECTED_BIND.lock().ok().and_then(|mut s| s.take()) {
        if start_quick_travel(&mut qt, &mut game.log, walk, bind_id, now_secs, forbidden) {
            #[cfg(feature = "flash_hud")]
            if let Some(o) = overlay.as_deref() {
                o.thread.invoke(
                    "showQuickTravelMap",
                    vec![flash_hud::Value::Bool(false)],
                );
            }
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
    let current_feet = viewer::area_to_bevy(walk.motion.feet).to_array();
    let moved_sq = (current_feet[0] - ch.start_feet[0]).powi(2)
        + (current_feet[2] - ch.start_feet[2]).powi(2);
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
    let settled =
        viewer::area_to_bevy(walk.collision.spawn_feet(&walk.body, viewer::bevy_to_area(placed)));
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
    game.log
        .push(format!("Arrived at {}.", ch.target.name));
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
        let unlocked = qt
            .state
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
        qt.state
            .trigger_cooldown(1000, QUICK_TRAVEL_COOLDOWN_SECS);
        assert!(!start_quick_travel(&mut qt, &mut log, &walk, 42, 1100, false));
        assert!(start_quick_travel(&mut qt, &mut log, &walk, 42, 1360, false));
    }
}
