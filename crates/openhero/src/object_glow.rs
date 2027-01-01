//! The blue light on objects the player has a reason to use.
//!
//! SWTOR shows it with two of its own effects. One pulses on every object
//! that a mission needs, that offers a mission, that holds loot, that gives a
//! new codex entry or that anyone can use at any time. The other is added to
//! the object under the mouse, and begins with a short flash. Both effects are
//! projectors that add light to the object's own surfaces, more at the edges
//! than where a surface faces the camera.
//!
//! Here each glowing model gets a child that draws the same mesh once more
//! with the projector material. All objects with the same look share one
//! material, so a glowing object changes none of its own materials.
//! [`choose`] is the one place that decides what glows.

use std::collections::{HashMap, HashSet};

use bevy::camera::primitives::Aabb;
use bevy::camera::visibility::{NoAutoAabb, RenderLayers};
use bevy::light::{NotShadowCaster, NotShadowReceiver};
use bevy::mesh::skinning::SkinnedMesh;
use bevy::prelude::*;
use fmt_swtor::fxspec::{Curve, FxProjector, parse_scalar_curve, read_fxspec_xml};
use openhero_state::phases::{PhasedPlaceableEntry, PhasedPlaceables};
use play::interact::{Interactable, InteractableKind};
use swtor_world::placeables::glow::Interest;
use swtor_world::quests::Missions;
use viewer_fx::fx::{ProjectorDecalExt, ProjectorDecalMaterial};

use crate::combat_input::{Pick, hovered};
use crate::{Game, QuestIndex};

/// How often the objects are looked at again, in seconds. A change of the
/// object under the mouse is seen at once.
const LOOK_AGAIN: f32 = 0.2;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Look {
    /// The object can be used for something.
    Pulse,
    /// The mouse is over it.
    Pointed,
    /// The mouse has just reached it.
    Flash,
}

impl Look {
    const ALL: [Look; 3] = [Look::Pulse, Look::Pointed, Look::Flash];

    /// The game's effect file for the look, and which of its projectors it is.
    fn source(self) -> (&'static str, usize) {
        match self {
            Look::Pulse => ("selection_pulse", 0),
            Look::Pointed => ("selection_selected", 0),
            Look::Flash => ("selection_selected", 1),
        }
    }
}

/// How a look lights a surface.
#[derive(Clone, Debug, PartialEq)]
struct Light {
    color: [f32; 4],
    intensity: Curve<f32>,
    /// The share of the light where a surface is seen from the side.
    edge: f32,
    /// The share where it faces the camera.
    facing: f32,
}

impl Light {
    /// The values of the game's files, for an install that lacks them.
    fn known(look: Look) -> Self {
        let (color, intensity, edge, facing) = match look {
            Look::Pulse | Look::Pointed => (
                [0.135, 0.311, 0.804, 1.0],
                "[.0:.25:S][1.0:.5:S]P;1.0",
                3.0,
                0.25,
            ),
            Look::Flash => (
                [0.132, 0.312, 0.808, 1.0],
                "[.0:.0:I][.17:.76:L][1.0:.0:I]O;.25",
                2.0,
                -1.0,
            ),
        };
        Self {
            color,
            intensity: parse_scalar_curve(intensity).unwrap_or_else(|| Curve::constant(0.0)),
            edge,
            facing,
        }
    }

    fn of(projector: &FxProjector, look: Look) -> Self {
        let known = Self::known(look);
        let at_start = |curve: &Option<Curve<f32>>, known: f32| {
            curve.as_ref().map_or(known, |c| c.sample_at(0.0, 1.0))
        };
        Self {
            color: projector
                .color
                .as_ref()
                .map_or(known.color, |c| c.sample_at(0.0, 1.0)),
            edge: at_start(&projector.fresnel_edge, known.edge),
            facing: at_start(&projector.fresnel_facing, known.facing),
            intensity: projector.color_intensity.clone().unwrap_or(known.intensity),
        }
    }

    fn read(install: &tor_vfs::Install, look: Look) -> Self {
        let (file, index) = look.source();
        let path = format!("/resources/art/fx/fxspec/selections/{file}.fxspec");
        let read = install
            .read(&path)
            .and_then(Result::ok)
            .and_then(|bytes| read_fxspec_xml(&bytes).ok());
        match read.as_ref().and_then(|spec| spec.projectors.get(index)) {
            Some(projector) => Self::of(projector, look),
            None => {
                warn!("object glow: {path} cannot be read, so its known values are used");
                Self::known(look)
            }
        }
    }

    fn strength(&self, seconds: f32) -> f32 {
        self.intensity.sample_at(seconds, 1.0)
    }

    fn material(&self) -> ProjectorDecalMaterial {
        let [r, g, b, a] = self.color;
        ProjectorDecalMaterial {
            base: StandardMaterial {
                base_color: Color::srgba(r, g, b, a),
                unlit: true,
                alpha_mode: AlphaMode::Add,
                cull_mode: None,
                // The same surface is already in the depth buffer.
                depth_bias: 1.0,
                ..default()
            },
            extension: viewer::bindless::Bindless(ProjectorDecalExt {
                fresnel_edge: self.edge,
                fresnel_facing: self.facing,
                is_additive: 1,
                intensity: self.strength(0.0),
                project_two_sided: 1,
                // The game's projector covers the whole object.
                box_falloff: 0,
                use_hue_ramp: 0,
                has_layer1: 0,
                hue0: Vec4::ONE,
                hue1: Vec4::ONE,
                hue2: Vec4::ONE,
                hue3: Vec4::ONE,
                world_to_proj: Mat4::IDENTITY,
                layer1_blend_mode: 0,
                layer1_use_hue_ramp: 0,
                layer1_intensity: 0.0,
                layer1_uv_scale_offset: Vec4::new(1.0, 1.0, 0.0, 0.0),
                layer1_color: Vec4::ZERO,
                layer1_hue0: Vec4::ONE,
                layer1_hue1: Vec4::ONE,
                layer1_hue2: Vec4::ONE,
                layer1_hue3: Vec4::ONE,
                fresnel1: Vec4::ZERO,
                angle0: Vec4::ZERO,
                angle1: Vec4::ZERO,
                layer1_texture: None,
            }),
        }
    }
}

/// One look, read from the install, and the material all its objects share.
struct Shared {
    light: Light,
    material: Handle<ProjectorDecalMaterial>,
}

#[derive(Resource, Default)]
pub(crate) struct ObjectGlow {
    looks: HashMap<Look, Shared>,
    /// The child that draws a look on a model, by the model.
    on: HashMap<(Entity, Look), Entity>,
    /// The object under the mouse, and when the mouse reached it.
    pointed: Option<u64>,
    pointed_at: f32,
    talking: bool,
    looked_at: f32,
}

/// The child of a model that draws its glow.
#[derive(Component)]
pub(crate) struct Glows(Look);

/// The object the player points at and can use. In the action camera it is
/// the one the Interact key would use.
fn pointed_at(game: &Game) -> Option<u64> {
    if game.talk.is_some() {
        return None;
    }
    let index = match hovered() {
        Some(Pick::Interactable(index)) => index,
        _ if game.rig.mode == play::camera::Mode::Action => match game.interact_target {
            Some(viewer::state::InteractTarget::Object(index)) => index,
            _ => return None,
        },
        _ => return None,
    };
    let item = game.interactables.get(index)?;
    (can_use(game, item) && item.kind != InteractableKind::Decoration).then_some(item.id)
}

fn can_use(game: &Game, item: &Interactable) -> bool {
    !item.restricted && !item.phased_out && !game.destroyed_objects.contains(&item.id)
}

/// Whether a held mission's current task is done at the object. Missions know
/// it by its own record or by the spawner that places it.
fn mission_needs(
    missions: &Missions,
    log: &sim::quests::Log,
    record: &str,
    spawners: &[Vec<String>],
) -> bool {
    std::iter::once(record)
        .chain(spawners.iter().flatten().map(String::as_str))
        .any(|name| {
            missions.current_use_target(log, name)
                || missions.current_kill_target(log, name)
                || missions.talk_undecided(log, name)
        })
}

/// The models of one object that glow, and how.
fn looks_of(
    entry: &PhasedPlaceableEntry,
    state: Option<&str>,
    pulses: bool,
    pointed: Option<bool>,
) -> Vec<(Entity, Look)> {
    let mut out = Vec::new();
    if !pulses && pointed.is_none() {
        return out;
    }
    for (piece, entities) in &entry.child_pieces {
        if !entry.meta.glow.piece_glows(piece, state) {
            continue;
        }
        for &entity in entities {
            if pulses {
                out.push((entity, Look::Pulse));
            }
            if let Some(just_now) = pointed {
                out.push((entity, Look::Pointed));
                if just_now {
                    out.push((entity, Look::Flash));
                }
            }
        }
    }
    out
}

/// Decides which objects glow, and gives their models the children that draw
/// it or takes them away.
#[allow(clippy::too_many_arguments, clippy::type_complexity)]
pub(crate) fn choose(
    mut commands: Commands,
    time: Res<Time>,
    game: Res<Game>,
    mut index: ResMut<QuestIndex>,
    install: Option<Res<viewer::SharedInstall>>,
    placeables: Option<Res<PhasedPlaceables>>,
    markers: Res<crate::mission_markers::MissionMarkers>,
    #[cfg(feature = "flash_hud")] codex: Option<Res<crate::flash::codex::Codex>>,
    mut glow: ResMut<ObjectGlow>,
    mut materials: ResMut<Assets<ProjectorDecalMaterial>>,
    models: Query<
        (
            &Mesh3d,
            Option<&SkinnedMesh>,
            Option<&Aabb>,
            Option<&RenderLayers>,
        ),
        Without<Glows>,
    >,
) {
    let (Some(install), Some(placeables)) = (install, placeables) else {
        return;
    };
    let glow = &mut *glow;
    let now = time.elapsed_secs();
    let pointed = pointed_at(&game);
    let talking = game.talk.is_some();
    if pointed == glow.pointed
        && talking == glow.talking
        && (now - glow.looked_at).abs() < LOOK_AGAIN
    {
        return;
    }
    if pointed != glow.pointed {
        glow.pointed = pointed;
        glow.pointed_at = now;
    }
    glow.talking = talking;
    glow.looked_at = now;
    if placeables.entries.is_empty() && glow.on.is_empty() {
        return;
    }
    if glow.looks.is_empty() {
        for look in Look::ALL {
            let light = Light::read(&install.0, look);
            let material = materials.add(light.material());
            glow.looks.insert(look, Shared { light, material });
        }
    }
    let flash_secs = glow
        .looks
        .get(&Look::Flash)
        .and_then(|shared| shared.light.intensity.cycle_duration)
        .unwrap_or(0.25);
    let just_now = now - glow.pointed_at < flash_secs;

    let missions = index.loaded();
    let log = &game.world.quests;
    let objects: HashMap<u64, &Interactable> =
        game.interactables.iter().map(|i| (i.id, i)).collect();
    let offering = markers.offering_objects(&game.npcs);
    let mut wanted: HashSet<(Entity, Look)> = HashSet::new();
    for (at, entry) in placeables.entries.iter().enumerate() {
        let Some(&item) = entry.interactable_id.and_then(|id| objects.get(&id)) else {
            continue;
        };
        if item.phased_out || item.kind == InteractableKind::Decoration {
            continue;
        }
        let spawners = placeables.spawners_of(at);
        #[cfg(feature = "flash_hud")]
        let lacks_entry = entry
            .meta
            .rules
            .codex
            .as_deref()
            .is_some_and(|name| codex.as_deref().is_some_and(|c| c.lacks(name)));
        #[cfg(not(feature = "flash_hud"))]
        let lacks_entry = false;
        let pulses = entry.meta.glow.pulses(Interest {
            usable: can_use(&game, item),
            mission: missions.is_some_and(|m| mission_needs(m, log, &item.record, spawners)),
            offers: offering.iter().any(|(spawner, place)| {
                place.distance(Vec3::from(item.position)) <= crate::mission_markers::SAME_PLACE_M
                    && spawners.iter().flatten().any(|name| name == spawner)
            }),
            loot: item.kind == InteractableKind::LootChest,
            codex: lacks_entry,
            talking,
        });
        let pointed = (glow.pointed == Some(item.id)).then_some(just_now);
        wanted.extend(looks_of(entry, placeables.state_of(at), pulses, pointed));
    }

    glow.on.retain(|key, child| {
        let keep = wanted.contains(key) && models.contains(key.0);
        if !keep {
            commands.entity(*child).try_despawn();
        }
        keep
    });
    for (model, look) in wanted {
        if glow.on.contains_key(&(model, look)) {
            continue;
        }
        // A stand-in that only blocks the way has no mesh.
        let Ok((mesh, skinned, bounds, layers)) = models.get(model) else {
            continue;
        };
        let Some(shared) = glow.looks.get(&look) else {
            continue;
        };
        let mut child = commands.spawn((
            Glows(look),
            ChildOf(model),
            Transform::IDENTITY,
            Visibility::Inherited,
            mesh.clone(),
            MeshMaterial3d(shared.material.clone()),
            camera_layers(layers),
            NotShadowCaster,
            NotShadowReceiver,
        ));
        if let Some(skinned) = skinned {
            child.insert(skinned.clone());
        }
        if let Some(bounds) = bounds {
            child.insert((*bounds, NoAutoAabb));
        }
        glow.on.insert((model, look), child.id());
    }
}

/// The layers a glow is drawn on. Its model can be drawn for the shadows
/// only, and the glow then goes away.
fn camera_layers(model: Option<&RenderLayers>) -> RenderLayers {
    let camera = RenderLayers::layer(0);
    if model.is_none_or(|layers| layers.intersects(&camera)) {
        camera
    } else {
        RenderLayers::none()
    }
}

/// Keeps every glow on the mesh and the layers of its model, and moves the
/// pulse on. A material is written only while someone can see it.
#[allow(clippy::type_complexity)]
pub(crate) fn pulse(
    time: Res<Time>,
    glow: Res<ObjectGlow>,
    mut materials: ResMut<Assets<ProjectorDecalMaterial>>,
    models: Query<(&Mesh3d, Option<&RenderLayers>), Without<Glows>>,
    mut glows: Query<(
        &Glows,
        &ChildOf,
        &mut Mesh3d,
        &mut RenderLayers,
        &ViewVisibility,
    )>,
) {
    if glow.on.is_empty() {
        return;
    }
    let mut seen: HashSet<Look> = HashSet::new();
    for (look, model, mut mesh, mut layers, visible) in &mut glows {
        let Ok((model_mesh, model_layers)) = models.get(model.parent()) else {
            continue;
        };
        if mesh.0 != model_mesh.0 {
            mesh.0 = model_mesh.0.clone();
        }
        layers.set_if_neq(camera_layers(model_layers));
        if visible.get() {
            seen.insert(look.0);
        }
    }
    for look in seen {
        let Some(shared) = glow.looks.get(&look) else {
            continue;
        };
        let started = match look {
            Look::Pulse => 0.0,
            Look::Pointed | Look::Flash => glow.pointed_at,
        };
        let strength = shared.light.strength(time.elapsed_secs() - started);
        if let Some(mut material) = materials.get_mut(&shared.material) {
            material.extension.intensity = strength;
        }
    }
}

#[cfg(test)]
mod tests {
    use swtor_world::placeables::PlaceableMeta;
    use swtor_world::placeables::glow::GlowRules;

    use super::*;

    #[test]
    fn the_pulse_goes_up_and_down_in_two_seconds() {
        let pulse = Light::known(Look::Pulse);
        assert!((pulse.strength(0.0) - 0.25).abs() < 1e-4);
        assert!((pulse.strength(1.0) - 0.5).abs() < 1e-4);
        assert!((pulse.strength(2.0) - 0.25).abs() < 1e-4);
        let flash = Light::known(Look::Flash);
        assert!(flash.strength(0.0425) > 0.7);
        assert!(flash.strength(0.25).abs() < 1e-4);
        assert!(flash.strength(9.0).abs() < 1e-4);
    }

    #[test]
    fn live_looks_match_the_known_values() {
        let Some(root) = tor_vfs::Install::find() else {
            return;
        };
        let install = tor_vfs::Install::open(&root).unwrap();
        for look in Look::ALL {
            assert_eq!(Light::read(&install, look), Light::known(look), "{look:?}");
        }
    }

    #[test]
    fn only_the_models_that_take_part_glow() {
        let mut world = World::new();
        let [screen, desk] = [world.spawn_empty().id(), world.spawn_empty().id()];
        let entry = PhasedPlaceableEntry {
            record: "plc.test.console".into(),
            interactable_id: Some(1),
            root_entity: Entity::PLACEHOLDER,
            child_pieces: [
                ("/art/screen.gr2".to_string(), vec![screen]),
                ("/art/desk.gr2".to_string(), vec![desk]),
            ]
            .into(),
            marker_entity: None,
            meta: PlaceableMeta {
                glow: GlowRules {
                    pieces: Some(
                        [("/art/screen.gr2".to_string(), ["on".to_string()].into())].into(),
                    ),
                    ..Default::default()
                },
                ..Default::default()
            },
            collision_instances: Vec::new(),
            blocks_walking: true,
            door_lock: openhero_state::phases::DoorLock::Unlocked,
        };
        assert_eq!(
            looks_of(&entry, Some("On"), true, None),
            [(screen, Look::Pulse)]
        );
        assert_eq!(
            looks_of(&entry, Some("On"), true, Some(true)),
            [
                (screen, Look::Pulse),
                (screen, Look::Pointed),
                (screen, Look::Flash)
            ]
        );
        assert!(looks_of(&entry, Some("Off"), true, Some(false)).is_empty());
        assert!(looks_of(&entry, Some("On"), false, None).is_empty());
    }

    #[test]
    fn a_glow_is_not_drawn_where_its_model_only_casts_a_shadow() {
        assert_eq!(camera_layers(None), RenderLayers::layer(0));
        assert_eq!(
            camera_layers(Some(&RenderLayers::layer(0))),
            RenderLayers::layer(0)
        );
        assert_eq!(
            camera_layers(Some(&RenderLayers::layer(9))),
            RenderLayers::none()
        );
    }
}
