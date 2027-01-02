//! The lightsaber on the workbench in 3D: its own camera and light on a layer
//! of their own, drawn to a picture that the window shows.
//!
//! The saber lies across the picture with its blade to the left. It is the
//! hilt being built or the one the player has equipped. The parts of a built
//! hilt are read and painted on a worker, and what was on show stays up until
//! they are ready.
//!
//! A lit blade is the game's own effect, on points that no body has. It is
//! started when it is turned on and goes with those points, so taking them
//! down is all it takes to be rid of it.

use bevy::camera::visibility::RenderLayers;
use bevy::camera::{ImageRenderTarget, RenderTarget};
use bevy::core_pipeline::tonemapping::Tonemapping;
use bevy::prelude::*;
use bevy::tasks::{AsyncComputeTaskPool, Task, block_on, poll_once};
use saber_parts::bench::{LIFT, Show};
use saber_parts::catalog::Catalog;
use saber_parts::design::Piece;
use std::sync::Arc;
use viewer::materials::CharacterShader;
use viewer::uber_hueable::UberHueableMesh;
use viewer_bodies::custom_saber::{self, Blades, DrawnApart, WornSaber};
use viewer_bodies::driven::WeaponFxAnchor;
use viewer_fx::saber_marks::BLADE_LENGTH;

use crate::portrait::{self, PreviewPicture};

/// The layer only the workbench's camera, light and hilt are on.
const LAYER: usize = 7;
/// The least height the picture shows, in metres: on the parts' tab room for
/// the parts above and below the picked one.
const LEAST_TALL: f32 = 0.15;
const LEAST_TALL_PARTS: f32 = 2.0 * LIFT + 0.075;
/// Where the light comes from: above and in front. A hilt that lies across
/// the picture then has its highlight all along it.
const LIGHT_FROM: Vec3 = Vec3::new(0.0, 0.643, 0.766);
/// How much of the picture's width the hilt may take.
const FILL: f32 = 0.86;
/// How far a hilt that is not being taken apart leans, blade up.
const LEAN: f32 = 8.0;
/// How far the camera is from the saber, in metres. The game's blades are
/// drawn towards an eye that is somewhere, so the camera cannot be one that
/// looks along parallel lines. From here the lines are close to that.
const FAR: f32 = 4.0;
/// Where the stage is. Lamps and effects of an area are nowhere near it.
const STAGE: Vec3 = Vec3::new(0.0, -1000.0, 0.0);

/// The saber on the stage.
#[derive(Clone)]
pub(super) enum Subject {
    /// The hilt being built.
    Built(Show),
    /// The one the player has equipped.
    Worn(Arc<WornSaber>),
}

impl PartialEq for Subject {
    fn eq(&self, other: &Subject) -> bool {
        match (self, other) {
            (Subject::Built(a), Subject::Built(b)) => a == b,
            (Subject::Worn(a), Subject::Worn(b)) => Arc::ptr_eq(a, b),
            _ => false,
        }
    }
}

/// What the stage is to show.
#[derive(Clone, PartialEq)]
pub(super) struct Wanted {
    pub subject: Subject,
    /// Whether the hilt is being taken apart. It then stays across the
    /// picture, with room for the parts above and below the picked one.
    pub apart: bool,
    /// Whether the picture has room for the whole blade as well.
    pub whole: bool,
}

impl Wanted {
    /// From where to where the saber reaches, with its blades or without.
    fn reach(&self) -> (f32, f32) {
        let (mut low, mut high) = match &self.subject {
            Subject::Built(show) => (show.low, show.high),
            Subject::Worn(saber) => (saber.low, saber.high),
        };
        let mut blade = |at: f32, up: f32| {
            low = low.min(at + up * BLADE_LENGTH);
            high = high.max(at + up * BLADE_LENGTH);
        };
        match &self.subject {
            _ if !self.whole => {}
            Subject::Built(show) => {
                for (at, up) in &show.blades {
                    blade(*at, if *up { 1.0 } else { -1.0 });
                }
            }
            Subject::Worn(saber) => {
                for (_, at) in &saber.blades.blades {
                    // A guard's blade sticks out to the side.
                    blade(at.translation.y, (at.rotation * Vec3::Y).y);
                }
            }
        }
        (low, high)
    }

    /// From where to where the picked part of a built hilt reaches.
    fn picked(&self) -> Option<(f32, f32)> {
        match &self.subject {
            Subject::Built(show) => show.picked,
            Subject::Worn(_) => None,
        }
    }
}

/// The blades on the stage while they are on.
struct Lit {
    blades: Blades,
    /// The entity of every blade, and of every named point.
    anchors: Vec<Entity>,
    points: Vec<Entity>,
    /// Whether they still have to be lit, and then whether at their whole
    /// length at once. An effect starts where its blade is, and that is known
    /// one frame after the blade was put there.
    waiting: Option<bool>,
}

type Making = Task<Result<(), String>>;

#[derive(Default)]
pub(super) struct Stage {
    /// The camera, the light and the hilt's root.
    entities: Vec<Entity>,
    root: Option<Entity>,
    image: Option<Handle<Image>>,
    pub picture: Option<Handle<PreviewPicture>>,
    size: UVec2,
    parts: Vec<(Piece, Entity)>,
    /// What holds the equipped saber and the blades: it moves and rolls with
    /// the hilt.
    holder: Option<Entity>,
    /// The drawn pieces of the equipped saber, on the holder.
    worn: Vec<Entity>,
    lit: Option<Lit>,
    shown: Option<Wanted>,
    making: Option<(Wanted, Making)>,
    /// Why the hilt last asked for is not shown.
    pub problem: Option<String>,
    failed: Option<Wanted>,
    /// How far the player turned the hilt: about its own length, and about
    /// the upright.
    roll: f32,
    yaw: f32,
    zoom: f32,
}

/// The stores the hilt's meshes and textures go in.
#[derive(bevy::ecs::system::SystemParam)]
pub(crate) struct Stores<'w, 's> {
    pub meshes: ResMut<'w, Assets<Mesh>>,
    pub materials: ResMut<'w, Assets<StandardMaterial>>,
    pub images: ResMut<'w, Assets<Image>>,
    pub pictures: ResMut<'w, Assets<PreviewPicture>>,
    pub install: Option<Res<'w, viewer::SharedInstall>>,
    pub anchors: Query<'w, 's, &'static mut WeaponFxAnchor>,
}

/// The picture's middle along the hilt, and its height, in metres.
fn framing(wanted: &Wanted, aspect: f32, zoom: f32) -> (f32, f32) {
    let (low, high) = wanted.reach();
    let tall = (high - low) / FILL / aspect.max(0.1);
    let tall = if wanted.apart {
        tall.max(LEAST_TALL_PARTS)
    } else {
        tall.max(LEAST_TALL) * zoom
    };
    ((low + high) / 2.0, tall)
}

/// The size that a picture keeps. The place of a window on the screen decides
/// how the sides of its display area are rounded, so a window that moves would
/// otherwise need a new picture each time a side changes by one pixel.
pub(super) fn steady_size(last: UVec2, now: UVec2) -> UVec2 {
    let change = (now.as_ivec2() - last.as_ivec2()).abs();
    if change.max_element() <= 1 { last } else { now }
}

/// The lens that shows this height of what is [`FAR`] away.
fn lens(tall: f32) -> PerspectiveProjection {
    PerspectiveProjection {
        fov: 2.0 * (tall / 2.0 / FAR).atan(),
        ..default()
    }
}

impl Stage {
    pub fn turn(&mut self, apart: bool, by: Vec2) {
        self.roll += by.y;
        if !apart {
            self.yaw += by.x;
        }
    }

    /// Nearer for a positive `by`.
    pub fn zoom(&mut self, by: f32) {
        self.zoom = (self.zoom - by).clamp(-0.6, 0.6);
    }

    /// Where the picked part is in the picture, as fractions of it:
    /// left, top, right, bottom.
    pub fn frame(&self) -> Option<[f32; 4]> {
        let wanted = self.shown.as_ref()?;
        let (from, to) = wanted.picked()?;
        let aspect = self.size.x as f32 / self.size.y.max(1) as f32;
        let (middle, tall) = framing(wanted, aspect, 1.0);
        // The blade's end is on the left.
        let across = |at: f32| 0.5 - (at - middle) / (tall * aspect);
        let room = 0.010;
        let half = (LIFT / 2.0 - 0.004) / tall;
        Some([
            across(to + room).max(0.0),
            0.5 - half,
            across(from - room).min(1.0),
            0.5 + half,
        ])
    }

    /// Takes the blades down, and with them everything their effects draw.
    pub fn put_out(&mut self, commands: &mut Commands) {
        if let Some(lit) = self.lit.take() {
            for entity in lit.anchors.into_iter().chain(lit.points) {
                commands.entity(entity).despawn();
            }
            commands.queue(viewer_fx::fx::clear_apart);
        }
    }

    /// Takes everything down.
    pub fn clear(&mut self, commands: &mut Commands) {
        self.put_out(commands);
        for entity in self.entities.drain(..) {
            commands.entity(entity).despawn();
        }
        *self = Stage::default();
    }

    fn set_up(&mut self, commands: &mut Commands, image: Handle<Image>) -> Entity {
        let layer = RenderLayers::layer(LAYER);
        let camera = commands
            .spawn((
                Camera3d::default(),
                Camera {
                    order: -5,
                    clear_color: ClearColorConfig::Custom(Color::NONE),
                    ..default()
                },
                RenderTarget::Image(ImageRenderTarget {
                    handle: image,
                    scale_factor: 1.0,
                }),
                Projection::Perspective(lens(LEAST_TALL)),
                Transform::from_translation(STAGE + Vec3::Z * FAR),
                layer.clone(),
                Msaa::Sample4,
                Tonemapping::KhronosPbrNeutral,
                portrait::preview_ambient(),
            ))
            .id();
        let light = commands
            .spawn((
                DirectionalLight {
                    illuminance: portrait::PREVIEW_KEY_LUX,
                    shadow_maps_enabled: false,
                    // Marks it as a preview's for the character shaders.
                    shadow_depth_bias: portrait::PREVIEW_LIGHT_MARK,
                    ..default()
                },
                Transform::from_translation(LIGHT_FROM).looking_at(Vec3::ZERO, Vec3::Y),
                layer.clone(),
            ))
            .id();
        let root = commands
            .spawn((
                Transform::from_translation(STAGE),
                Visibility::Visible,
                layer,
            ))
            .id();
        let holder = commands
            .spawn((Transform::default(), Visibility::Inherited, ChildOf(root)))
            .id();
        // The holder goes with the root.
        self.entities = vec![camera, light, root];
        self.root = Some(root);
        self.holder = Some(holder);
        camera
    }

    /// Brings the stage to what is wanted, with `blades` lit on it, or with
    /// none. `size` is the picture's, in pixels.
    pub fn update(
        &mut self,
        commands: &mut Commands,
        wanted: Wanted,
        blades: Option<Blades>,
        size: UVec2,
        catalog: &Arc<Catalog>,
        stores: &mut Stores,
    ) {
        let size = size.clamp(UVec2::splat(64), UVec2::splat(4096));
        let size = steady_size(self.size, size);
        // The frame after the image was made, once the renderer has it.
        if self.picture.is_none()
            && let Some(image) = &self.image
        {
            let picture = PreviewPicture::new(image.clone());
            self.picture = Some(stores.pictures.add(picture));
        }
        if self.image.is_none() || self.size != size {
            let image = portrait::blank_sized(&mut stores.images, size.x, size.y);
            if let Some(camera) = self.entities.first() {
                commands
                    .entity(*camera)
                    .insert(RenderTarget::Image(ImageRenderTarget {
                        handle: image.clone(),
                        scale_factor: 1.0,
                    }));
            } else {
                self.set_up(commands, image.clone());
            }
            self.image = Some(image);
            self.picture = None;
            self.size = size;
        }

        if let Subject::Worn(saber) = &wanted.subject {
            // It is read already. What was being made is no longer wanted.
            self.making = None;
            if self.shown.as_ref().map(|s| &s.subject) != Some(&wanted.subject) {
                self.put_worn(commands, saber);
            }
            self.shown = Some(wanted.clone());
        }
        // One set of parts is made at a time. The newest wish is next.
        let ready = match &mut self.making {
            Some((_, task)) => block_on(poll_once(task)),
            None => None,
        };
        if let Some(done) = ready
            && let Some((made, _)) = self.making.take()
        {
            let put = match &made.subject {
                Subject::Built(show) => {
                    done.and_then(|()| self.put(commands, show, catalog, stores))
                }
                Subject::Worn(_) => Ok(()),
            };
            match put {
                Ok(()) => {
                    self.problem = None;
                    self.failed = None;
                    self.shown = Some(made);
                }
                Err(e) => {
                    warn!("saber workbench: {e}");
                    self.problem = Some(e);
                    self.failed = Some(made);
                }
            }
        }
        if self.shown.as_ref() == Some(&wanted) {
            // Back from a hilt that could not be shown to the one that is.
            self.problem = None;
            self.failed = None;
        }
        if self.making.is_none()
            && self.shown.as_ref() != Some(&wanted)
            && self.failed.as_ref() != Some(&wanted)
            && let Subject::Built(show) = &wanted.subject
        {
            let parts: Vec<Piece> = show.pieces.iter().map(|p| p.piece.clone()).collect();
            let catalog = catalog.clone();
            let task = AsyncComputeTaskPool::get()
                .spawn(async move { custom_saber::prepare(&parts, &catalog) });
            self.making = Some((wanted.clone(), task));
        }
        // The blades of a saber that is not up yet wait for it.
        let up = self
            .shown
            .as_ref()
            .is_some_and(|s| s.subject == wanted.subject);
        match blades {
            None => self.put_out(commands),
            Some(blades) if up => self.light(commands, blades, stores),
            Some(_) => {}
        }
        self.aim(commands);
    }

    /// Has these blades lit on the stage. The ones that are lit already only
    /// move, unless they are to look different.
    fn light(&mut self, commands: &mut Commands, blades: Blades, stores: &mut Stores) {
        let (Some(holder), Some(camera)) = (self.holder, self.entities.first().copied()) else {
            return;
        };
        let apart = DrawnApart {
            layers: RenderLayers::layer(LAYER),
            camera,
        };
        let looks = |b: &Blades| -> Vec<_> { b.blades.iter().map(|(fx, _)| fx.clone()).collect() };
        let names = |b: &Blades| -> Vec<_> { b.points.iter().map(|(n, _)| n.clone()).collect() };
        // A blade that is only turned on grows out of the hilt. One that
        // changes its look stays out.
        let at_once = self.lit.is_some();
        if let Some(lit) = &mut self.lit
            && looks(&lit.blades) == looks(&blades)
            && names(&lit.blades) == names(&blades)
        {
            if lit.blades != blades {
                for ((_, at), entity) in blades.blades.iter().zip(&lit.anchors) {
                    commands.entity(*entity).insert(*at);
                }
                for ((_, at), entity) in blades.points.iter().zip(&lit.points) {
                    commands.entity(*entity).insert(*at);
                }
                lit.blades = blades;
            }
            if let Some(at_once) = lit.waiting
                && let Some(install) = &stores.install
            {
                for entity in &lit.anchors {
                    if let Ok(mut anchor) = stores.anchors.get_mut(*entity) {
                        custom_saber::light_apart(
                            commands,
                            &install.0,
                            *entity,
                            &mut anchor,
                            &apart,
                            at_once,
                        );
                    }
                }
                lit.waiting = None;
            }
            return;
        }
        self.put_out(commands);
        let (anchors, points) = custom_saber::place_apart(commands, holder, &blades, &apart);
        self.lit = Some(Lit {
            blades,
            anchors,
            points,
            waiting: Some(at_once),
        });
    }

    /// Takes the hilt off the stage, the built one's parts or the equipped
    /// one's pieces.
    fn take_off(&mut self, commands: &mut Commands) {
        let parts = self.parts.drain(..).map(|(_, entity)| entity);
        for entity in parts.chain(self.worn.drain(..)) {
            commands.entity(entity).despawn();
        }
    }

    /// Puts the equipped saber's hilt on the stage.
    fn put_worn(&mut self, commands: &mut Commands, saber: &WornSaber) {
        self.take_off(commands);
        self.problem = None;
        self.failed = None;
        let (Some(holder), Some(camera)) = (self.holder, self.entities.first().copied()) else {
            return;
        };
        // The mark lets the glow of an effect be painted on the hilt.
        let apart = DrawnApart {
            layers: RenderLayers::layer(LAYER),
            camera,
        };
        for piece in &saber.pieces {
            // Only the model's finest level.
            let (Some(mesh), true) = (&piece.mesh, piece.lod.is_none_or(|(level, _)| level == 0))
            else {
                continue;
            };
            let mut entity = commands.spawn((
                Mesh3d(mesh.clone()),
                MeshMaterial3d(piece.material.clone()),
                piece.transform,
                apart.layers.clone(),
                apart.clone(),
                ChildOf(holder),
            ));
            viewer_bodies::insert_character_shader(
                &mut entity,
                piece.shader.clone(),
                piece.palette.clone(),
                piece.is_eye,
            );
            self.worn.push(entity.id());
        }
    }

    /// Puts the prepared parts of a built hilt on the stage. The ones already
    /// there are moved.
    fn put(
        &mut self,
        commands: &mut Commands,
        show: &Show,
        catalog: &Catalog,
        stores: &mut Stores,
    ) -> Result<(), String> {
        let root = self.root.ok_or("there is no stage")?;
        let layer = RenderLayers::layer(LAYER);
        let mut old = std::mem::take(&mut self.parts);
        let mut new = Vec::new();
        for shown in &show.pieces {
            match old.iter().position(|(piece, _)| *piece == shown.piece) {
                Some(i) => self.parts.push(old.swap_remove(i)),
                None => new.push((&shown.piece, Transform::IDENTITY)),
            }
        }
        let made = custom_saber::pieces(
            &new,
            catalog,
            &mut stores.meshes,
            &mut stores.materials,
            &mut stores.images,
        );
        let made = match made {
            Ok(made) => made,
            Err(e) => {
                self.parts.append(&mut old);
                return Err(e);
            }
        };
        for ((piece, _), drawn) in new.iter().zip(made) {
            let (Some(mesh), Some(shader)) = (drawn.mesh, drawn.shader) else {
                continue;
            };
            let CharacterShader::UberHueable {
                hue1,
                hue2,
                gloss_map,
                palette_mask,
                uses_fur,
            } = shader
            else {
                continue;
            };
            let entity = commands
                .spawn((
                    Mesh3d(mesh),
                    MeshMaterial3d(drawn.material),
                    Transform::default(),
                    UberHueableMesh {
                        hue1,
                        hue2,
                        gloss_map,
                        palette_mask,
                        uses_fur,
                    },
                    layer.clone(),
                    ChildOf(root),
                ))
                .id();
            self.parts.push(((*piece).clone(), entity));
        }
        for (_, entity) in old {
            commands.entity(entity).despawn();
        }
        for entity in self.worn.drain(..) {
            commands.entity(entity).despawn();
        }
        Ok(())
    }

    /// Places the hilt, its parts and the camera's edges for how the player
    /// has turned it.
    fn aim(&self, commands: &mut Commands) {
        let (Some(wanted), Some(root), Some(holder), Some(camera)) =
            (&self.shown, self.root, self.holder, self.entities.first())
        else {
            return;
        };
        let aspect = self.size.x as f32 / self.size.y.max(1) as f32;
        let (middle, tall) = framing(wanted, aspect, 1.0 - self.zoom * 0.9);
        commands.entity(*camera).insert(Projection::Perspective(
            // The next picture may have another shape than the camera's last.
            PerspectiveProjection {
                aspect_ratio: aspect,
                ..lens(tall)
            },
        ));
        // A quarter turn lays the hilt down: up the hilt is left, and the
        // hilt's own right is up.
        let lying = Quat::from_rotation_z(std::f32::consts::FRAC_PI_2);
        let turn = if wanted.apart {
            lying
        } else {
            Quat::from_rotation_y(self.yaw) * Quat::from_rotation_z(-LEAN.to_radians()) * lying
        };
        commands
            .entity(root)
            .insert(Transform::from_translation(STAGE).with_rotation(turn));
        let roll = Quat::from_rotation_y(self.roll);
        commands.entity(holder).insert(Transform {
            translation: Vec3::Y * -middle,
            rotation: roll,
            scale: Vec3::ONE,
        });
        let Subject::Built(show) = &wanted.subject else {
            return;
        };
        let mut left: Vec<&(Piece, Entity)> = self.parts.iter().collect();
        for shown in &show.pieces {
            let Some(i) = left.iter().position(|(piece, _)| *piece == shown.piece) else {
                continue;
            };
            let (piece, entity) = left.swap_remove(i);
            let over = if piece.turned {
                Quat::from_rotation_z(std::f32::consts::PI)
            } else {
                Quat::IDENTITY
            };
            commands.entity(*entity).insert(Transform {
                translation: Vec3::new(shown.lift, shown.height - middle, 0.0),
                rotation: roll * over,
                scale: Vec3::splat(shown.size),
            });
        }
    }
}

#[cfg(test)]
impl Stage {
    /// Every entity of the blades on the stage.
    pub fn blade_entities(&self) -> Vec<Entity> {
        let lit = self.lit.iter();
        lit.flat_map(|l| l.anchors.iter().chain(&l.points).copied())
            .collect()
    }
}
