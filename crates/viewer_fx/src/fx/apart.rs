//! Effects that are drawn for one camera only, such as those on the blade at
//! the lightsaber workbench ([`DrawnApart`]).
//!
//! What an effect draws are entities of their own, which start and end while
//! it plays. The mark is put on the effect, and from there it goes on to all
//! of them, each with the render layers that keep it off other cameras.

use std::sync::Arc;

use bevy::prelude::*;
use viewer_bodies::custom_saber::DrawnApart;

use super::particle_sim::{FxModelParticleRoot, FxParticleEffect};
use super::{FxDecalOverlay, FxInstance, FxNode, FxParticleSystem};

/// Passes the marks on. It runs after the effects' nodes have started, and
/// again after the particles have, so nothing is drawn before it has its
/// layers.
pub fn keep_apart(
    mut commands: Commands,
    marked: Query<&DrawnApart>,
    mut effects: Query<(Entity, &mut FxInstance, Option<&FxParticleEffect>)>,
    systems: Query<(Entity, &FxParticleSystem)>,
    roots: Query<(Entity, &FxModelParticleRoot)>,
    children: Query<&Children>,
) {
    if marked.is_empty() {
        return;
    }
    let mut mark = |entity: Entity, apart: &DrawnApart| {
        if !marked.contains(entity) {
            commands
                .entity(entity)
                .try_insert((apart.clone(), apart.layers.clone()));
        }
    };
    let of = |from: &[Option<Entity>]| {
        let mut from = from.iter().flatten();
        from.find_map(|e| marked.get(*e).ok())
    };
    let mut nested = Vec::new();
    for (entity, effect, started_by) in &effects {
        let Some(apart) = of(&[Some(entity), started_by.map(|by| by.system)]) else {
            continue;
        };
        if !marked.contains(entity) {
            mark(entity, apart);
            nested.push(entity);
        }
        for part in effect.owned.iter().chain(effect.nodes.values()) {
            mark(*part, apart);
            for child in children.iter_descendants(*part) {
                mark(child, apart);
            }
        }
    }
    let of_system = |entity: Entity, system: &FxParticleSystem| {
        let [effect, parent] = system.started_by();
        of(&[Some(entity), effect, parent])
    };
    for (entity, system) in &systems {
        if let Some(apart) = of_system(entity, system) {
            mark(entity, apart);
            if let Some(trail) = system.trail_entity() {
                mark(trail, apart);
            }
        }
    }
    for (entity, root) in &roots {
        if let Ok((owner, system)) = systems.get(root.owner)
            && let Some(apart) = of_system(owner, system)
        {
            mark(entity, apart);
        }
    }
    // Whoever starts an effect apart from the world takes its sounds out. The
    // effects that its particles start are known here first.
    for entity in nested {
        if let Ok((_, mut effect, _)) = effects.get_mut(entity) {
            let spec = Arc::make_mut(&mut effect.spec);
            spec.sounds.clear();
            spec.voice_cues.clear();
            spec.camera_shakes.clear();
        }
    }
}

/// Removes all effects that are drawn apart from the world, at once, with all
/// they draw. An effect that a blade's particles started would otherwise fade
/// out for up to five seconds after the blade is gone.
pub fn clear_apart(world: &mut World) {
    let mut effects = world.query_filtered::<&FxInstance, With<DrawnApart>>();
    let mut found: Vec<Entity> = effects
        .iter(world)
        .flat_map(|effect| effect.owned.iter().chain(effect.nodes.values()).copied())
        .collect();
    let mut parts = world.query_filtered::<Entity, (
        With<DrawnApart>,
        Or<(With<FxInstance>, With<FxParticleSystem>, With<FxNode>)>,
    )>();
    found.extend(parts.iter(world));
    // The glow on a hilt hangs from the hilt and has no mark.
    let mut glows = world.query::<(Entity, &FxDecalOverlay)>();
    let of_found =
        |(entity, glow): (Entity, &FxDecalOverlay)| found.contains(&glow.0).then_some(entity);
    let glows: Vec<Entity> = glows.iter(world).filter_map(of_found).collect();
    for entity in found.into_iter().chain(glows) {
        let _ = world.try_despawn(entity);
    }
}

#[cfg(test)]
mod tests {
    use bevy::camera::visibility::RenderLayers;
    use play::{AbilityId, EntityId};

    use super::*;

    /// An effect with one node, which has a child.
    fn effect(world: &mut World, schedule: &mut Schedule) -> [Entity; 3] {
        let nobody = EntityId(0);
        let effect = world
            .spawn(viewer_bodies::fx::PendingFxSpawn {
                spec: Arc::new(swtor_combat_data::fx::ResolvedFx::default()),
                caster: nobody,
                target: Some(nobody),
                ability: AbilityId(0),
                ground_pos: None,
                anchor_override: None,
                target_entity: None,
                takes_caster_scale: false,
                is_weapon: true,
            })
            .id();
        schedule.run(world);
        let node = world.spawn_empty().id();
        let child = world.spawn(ChildOf(node)).id();
        let mut live = world.get_mut::<FxInstance>(effect).unwrap();
        live.nodes.insert("node".into(), node);
        [effect, node, child]
    }

    #[test]
    fn all_of_a_marked_effect_is_on_its_layers() {
        let mut world = World::new();
        let mut schedule = Schedule::default();
        schedule.add_systems((super::super::materialize_pending_fx_spawns, keep_apart).chain());
        let [marked, node, child] = effect(&mut world, &mut schedule);
        let others = effect(&mut world, &mut schedule);
        let camera = world.spawn_empty().id();
        let layers = RenderLayers::layer(7);
        world.entity_mut(marked).insert(DrawnApart {
            layers: layers.clone(),
            camera,
        });
        schedule.run(&mut world);
        for part in [node, child] {
            assert_eq!(world.get::<RenderLayers>(part), Some(&layers));
            assert_eq!(world.get::<DrawnApart>(part).unwrap().camera, camera);
        }
        // Another effect stays in the world.
        for part in others {
            assert!(world.get::<RenderLayers>(part).is_none());
            assert!(world.get::<DrawnApart>(part).is_none());
        }
        // The hilt on the stage is marked as well, and is not an effect.
        let mark = world.get::<DrawnApart>(marked).unwrap().clone();
        let hilt = world.spawn(mark).id();
        let glow = world.spawn((FxDecalOverlay(node), ChildOf(hilt))).id();
        clear_apart(&mut world);
        for gone in [marked, node, child, glow] {
            assert!(world.get_entity(gone).is_err());
        }
        assert!(world.get_entity(hilt).is_ok() && world.get_entity(others[0]).is_ok());
    }
}
