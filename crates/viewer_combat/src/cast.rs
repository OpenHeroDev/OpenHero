//! A conversation's own cast: the NPCs and placeables its cutscenes move
//! that the area does not place, such as the Jedi Knight's arrival dropship
//! (`plc.generic.vehicle.cinematic.rep_dropship`) and the padawans waiting on
//! the landing pad. Each is queued for dressing as the area's NPCs are, as a
//! spawner that names its record directly, out of sight below the player
//! until the cutscene stands it on a mark.

use bevy::prelude::*;

use crate::{Game, PendingAreaNpcs, Walk};

/// How far below the player a cast member waits for its first mark, in
/// metres: under the ground, and inside the NPC streaming radius.
const WAIT_BELOW: f32 = 30.0;

/// How far apart cast members wait, in metres: more than the 1.5 m within
/// which the dresser draws one look only once.
const CAST_SPACING: f32 = 2.0;

/// `master_orgus_din` and `Master Orgus-Din` alike, for matching names.
pub fn norm(s: &str) -> String {
    s.chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .map(|c| c.to_ascii_lowercase())
        .collect()
}

/// The cast records a conversation names that the area places no spawner
/// for, as (spawner name, record). Stages, and the utility stand-ins that
/// only carry effects (`npc.cinematic_extras.utility.invisible_npc_01`), are
/// left out.
pub fn missing_cast(
    game: &Game,
    conversation: &fmt_swtor::cnv::Conversation,
    dressed: &[String],
) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = vec![];
    for (_, fqn) in &conversation.cast {
        if !(fqn.starts_with("npc.") || fqn.starts_with("plc.")) || fqn.contains(".utility.") {
            continue;
        }
        let short = fqn.rsplit('.').next().unwrap_or(fqn).to_string();
        let key = norm(&short);
        // The area's own NPC of that name stands in, as the director picks it
        // (`overseer_harkun_intro` for `overseer_harkun`): a copy beside it
        // was a duplicate.
        let placed = game.npcs.iter().any(|n| norm(&n.name).contains(&key))
            || dressed.iter().any(|d| norm(d).contains(&key));
        if !placed && !out.iter().any(|(name, _)| norm(name) == key) {
            out.push((short, fqn.clone()));
        }
    }
    out
}

/// Has the area's own people in `conversation` dressed before everyone else,
/// and returns the spawner names of those who still wait for it. The area
/// places them, so [`missing_cast`] leaves them out. Someone who stands too
/// far from the player to be dressed does not count.
pub fn placed_cast_first(
    pending: &mut PendingAreaNpcs,
    walk: Option<&Walk>,
    conversation: &fmt_swtor::cnv::Conversation,
) -> Vec<String> {
    let Some(walk) = walk else { return vec![] };
    let feet = viewer::area_to_bevy(walk.motion.feet);
    let reach = pending.stream_radius * pending.stream_radius;
    let cast: Vec<String> = conversation
        .cast
        .iter()
        .filter(|(_, fqn)| fqn.starts_with("npc."))
        .map(|(_, fqn)| norm(fqn.rsplit('.').next().unwrap_or(fqn)))
        .filter(|name| !name.is_empty())
        .collect();
    let mut waiting: Vec<String> = vec![];
    for spawner in &pending.pending {
        let near = Vec3::from(spawner.position).distance_squared(feet) <= reach;
        if !near || waiting.contains(&spawner.name) {
            continue;
        }
        let name = norm(&spawner.name);
        if cast.iter().any(|wanted| name.contains(wanted)) {
            waiting.push(spawner.name.clone());
        }
    }
    pending.first.extend(waiting.iter().cloned());
    waiting
}

/// The spawner names of every dressed body.
pub fn dressed(bodies: &Query<&viewer_bodies::SkinnedBody>) -> Vec<String> {
    bodies.iter().filter_map(|b| b.spawner.clone()).collect()
}

/// Queues `cast` for dressing, out of sight below the player. Answers the
/// names queued now (none twice).
pub fn queue(
    pending: &mut PendingAreaNpcs,
    walk: Option<&Walk>,
    cast: &[(String, String)],
) -> Vec<String> {
    let Some(walk) = walk else { return vec![] };
    let feet = viewer::area_to_bevy(walk.motion.feet);
    let mut queued = vec![];
    for (name, fqn) in cast {
        if pending.pending.iter().any(|s| s.name == *name) {
            continue;
        }
        // Each waits on a spot of its own. Cast members that wear the same
        // look (the Consular intro's four `jedi_cameo_`s) all waited on one
        // spot, where the dresser took the second and later for an area's
        // duplicate spawner of the first and drew only one of them.
        // In a row of 16, which stays well inside the streaming radius.
        let spread = (pending.first.len() % 16) as f32 * CAST_SPACING;
        pending.pending.push(viewer::model::Spawner {
            name: name.clone(),
            path: String::new(),
            fqn: fqn.clone(),
            kind: viewer::model::SpawnerKind::Creature,
            encounter: None,
            encounter_instance: None,
            idle: None,
            position: [feet.x + spread, feet.y - WAIT_BELOW, feet.z],
            rotation: fmt_swtor::math::Quat::IDENTITY,
        });
        pending.first.insert(name.clone());
        queued.push(name.clone());
    }
    queued
}

/// When a conversation opens, its missing placeables are queued and the area's
/// own people in it are dressed next, once per conversation per area load.
pub fn spawn_conversation_cast(
    mut game: ResMut<Game>,
    walk: Option<Res<Walk>>,
    pending: Option<ResMut<PendingAreaNpcs>>,
    bodies: Query<&viewer_bodies::SkinnedBody>,
    area: Option<Res<openhero_state::AreaGeneration>>,
    mut asked: Local<(u32, std::collections::HashSet<String>)>,
) {
    let Some(talk) = game.talk.as_ref() else {
        return;
    };
    // The bodies of an area go when the player leaves it.
    let area = area.map_or(0, |area| area.0);
    if asked.0 != area {
        *asked = (area, Default::default());
    }
    if asked.1.contains(&talk.name) {
        return;
    }
    let Some(mut pending) = pending else { return };
    asked.1.insert(talk.name.clone());
    placed_cast_first(&mut pending, walk.as_deref(), &talk.walk.conversation);
    // NPCs the scene needs are dressed by the conversation player itself
    // (`viewer_talk`, at once, as it opens); placeables are left to this.
    let cast: Vec<(String, String)> =
        missing_cast(&game, &talk.walk.conversation, &dressed(&bodies))
            .into_iter()
            .filter(|(_, fqn)| fqn.starts_with("plc."))
            .collect();
    let queued = queue(&mut pending, walk.as_deref(), &cast);
    if !queued.is_empty() {
        let line = format!("cutscene cast: {}", queued.join(", "));
        info!("{line}");
        game.log.push(line);
    }
}

/// `OPENHERO_CAST_DEBUG=<spawner name>`: once a second, where that body
/// stands, whether it shows, and where its first joints and pieces are.
pub fn debug_cast(
    bodies: Query<(
        &viewer_bodies::SkinnedBody,
        &Transform,
        &Visibility,
        &InheritedVisibility,
    )>,
    joints: Query<&GlobalTransform>,
    pieces: Query<(
        &ViewVisibility,
        Option<&Mesh3d>,
        Option<&bevy::camera::primitives::Aabb>,
        &GlobalTransform,
        Option<&MeshMaterial3d<StandardMaterial>>,
    )>,
    time: Res<Time>,
    mut last: Local<f32>,
) {
    let Ok(want) = std::env::var("OPENHERO_CAST_DEBUG") else {
        return;
    };
    if time.elapsed_secs() - *last < 1.0 {
        return;
    }
    *last = time.elapsed_secs();
    for (body, tr, vis, inherited) in &bodies {
        if body.spawner.as_deref() != Some(want.as_str()) {
            continue;
        }
        let js: Vec<String> = body
            .joints
            .iter()
            .take(6)
            .filter_map(|j| joints.get(*j).ok())
            .map(|g| {
                format!(
                    "{:.1},{:.1},{:.1}",
                    g.translation().x,
                    g.translation().y,
                    g.translation().z
                )
            })
            .collect();
        let shown = body
            .pieces
            .iter()
            .filter_map(|p| pieces.get(*p).ok())
            .filter(|(v, ..)| v.get())
            .count();
        for p in &body.pieces {
            if let Ok((_, mesh, aabb, g, mat)) = pieces.get(*p) {
                info!(
                    "cast debug {want} piece: mesh {} material {} aabb {:?} at {:?} scale {:?}",
                    mesh.is_some(),
                    mat.is_some(),
                    aabb.map(|a| (a.center, a.half_extents)),
                    g.translation(),
                    g.compute_transform().scale
                );
            }
        }
        if let Some(root) = body.joints.get(3).and_then(|j| joints.get(*j).ok()) {
            let t = root.compute_transform();
            info!(
                "cast debug {want} joint 3: scale {:?} rotation {:?}",
                t.scale, t.rotation
            );
            if let Some(inv) = body.inverse_bind.get(3) {
                let m = root.to_matrix() * *inv;
                info!(
                    "cast debug {want}: base {:?} middle {:?} top {:?}",
                    m.transform_point3(Vec3::new(0.0, 0.0, 0.0)),
                    m.transform_point3(Vec3::new(0.0, 13.0, 0.0)),
                    m.transform_point3(Vec3::new(0.0, 27.0, 0.0))
                );
            }
        }
        let g = |a: &Option<viewer_bodies::ActiveGesture>| {
            a.as_ref()
                .map(|a| {
                    format!(
                        "{:.2}s@{:.2} w{:.2} holds {}",
                        a.clip.length, a.time, a.weight, a.holds
                    )
                })
                .unwrap_or_else(|| "-".into())
        };
        info!(
            "cast debug {want}: posture {} gesture {} outgoing {} queue {}",
            g(&body.cutscene_anim.posture),
            g(&body.cutscene_anim.gesture),
            g(&body.cutscene_anim.outgoing),
            body.cutscene_anim.queue.len()
        );
        info!(
            "cast debug {want}: at {:.1},{:.1},{:.1} vis {vis:?} inherited {} pieces {} ({} in view) joints {js:?}",
            tr.translation.x,
            tr.translation.y,
            tr.translation.z,
            inherited.get(),
            body.pieces.len(),
            shown
        );
    }
}

/// `OPENHERO_HEIGHT_LOG=1`: four times a second while a conversation plays,
/// each dressed actor's head height above its feet and the clips driving it
/// (length, time, weight), to catch a body squashed by a clip.
pub fn debug_heights(
    game: Res<Game>,
    bodies: Query<(&viewer_bodies::SkinnedBody, &Transform, &Visibility)>,
    joints: Query<&GlobalTransform>,
    time: Res<Time>,
    mut last: Local<f32>,
) {
    if std::env::var_os("OPENHERO_HEIGHT_LOG").is_none() || game.talk.is_none() {
        return;
    }
    if time.elapsed_secs() - *last < 0.25 {
        return;
    }
    *last = time.elapsed_secs();
    let at = game.talk.as_ref().and_then(|t| t.walk.at);
    for (body, tr, vis) in &bodies {
        if matches!(vis, Visibility::Hidden) {
            continue;
        }
        let Some(head) = viewer_bodies::head_joint(body).and_then(|j| joints.get(j).ok()) else {
            continue;
        };
        let h = head.translation().y - tr.translation.y;
        let g = |a: &Option<viewer_bodies::ActiveGesture>| {
            a.as_ref()
                .map(|a| format!("{:.2}s@{:.2} w{:.2}", a.clip.length, a.time, a.weight))
                .unwrap_or_else(|| "-".into())
        };
        info!(
            "height {} node {:?}: head {:.2} m at {:.1},{:.1} (feet {:.1},{:.1}), posture {} gesture {} outgoing {} snapshot {}",
            body.spawner.as_deref().unwrap_or("player"),
            at,
            h,
            head.translation().x,
            head.translation().z,
            tr.translation.x,
            tr.translation.z,
            g(&body.cutscene_anim.posture),
            g(&body.cutscene_anim.gesture),
            g(&body.cutscene_anim.outgoing),
            body.cutscene_anim
                .snapshot
                .as_ref()
                .map_or("-".into(), |(_, w)| format!("{w:.2}")),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spawner(name: &str, x: f32) -> viewer::model::Spawner {
        viewer::model::Spawner {
            name: name.into(),
            path: name.into(),
            fqn: format!("spn.test.{name}"),
            kind: viewer::model::SpawnerKind::Creature,
            encounter: None,
            encounter_instance: None,
            idle: None,
            position: [x, 0.0, 0.0],
            rotation: fmt_swtor::math::Quat::IDENTITY,
        }
    }

    /// The Inquisitor's intro on Korriban opened before the streamer had made
    /// Overseer Harkun, and an extra led the scene in his place.
    #[test]
    fn the_areas_own_people_in_a_scene_are_dressed_first() {
        let dir = std::env::temp_dir().join(format!("openhero_placed_{}", std::process::id()));
        std::fs::create_dir_all(dir.join("Assets")).unwrap();
        let install = std::sync::Arc::new(tor_vfs::Install::open(&dir).unwrap());
        let mut pending = PendingAreaNpcs::new(install, Default::default(), 65.0);
        pending.pending = vec![
            spawner("jaxun", 2.0),
            spawner("arrival_door", 3.0),
            spawner("overseer_harkun_intro", 4.0),
            // The same person stands there twice.
            spawner("overseer_harkun_intro", 5.0),
            spawner("Kory", 40.0),
            spawner("kory_in_the_valley", 400.0),
        ];
        let conversation = fmt_swtor::cnv::Conversation {
            cast: vec![
                (1, "npc.location.korriban.multi.overseer_harkun".into()),
                (2, "npc.location.korriban.multi.kory".into()),
                (3, "plc.location.korriban.arrival_door".into()),
                (4, String::new()),
            ],
            ..Default::default()
        };
        let none = placed_cast_first(&mut pending, None, &conversation);
        assert!(none.is_empty() && pending.first.is_empty());

        let walk = Walk::default();
        let waiting = placed_cast_first(&mut pending, Some(&walk), &conversation);
        assert_eq!(waiting, ["overseer_harkun_intro", "Kory"]);
        assert_eq!(pending.first, waiting.into_iter().collect());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
