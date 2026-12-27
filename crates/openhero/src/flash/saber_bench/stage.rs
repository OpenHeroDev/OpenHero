//! The hilt on the workbench in 3D: its own camera and light on a layer of
//! their own, drawn to a picture that the window shows.
//!
//! The hilt lies across the picture with its blade to the left. Its parts are
//! read and painted on a worker, and the last hilt stays up until they are
//! ready.

use bevy::camera::visibility::RenderLayers;
use bevy::camera::{ImageRenderTarget, RenderTarget, ScalingMode};
use bevy::core_pipeline::tonemapping::Tonemapping;
use bevy::prelude::*;
use bevy::tasks::{AsyncComputeTaskPool, Task, block_on, poll_once};
use saber_parts::bench::{LIFT, Show, Tab};
use saber_parts::catalog::Catalog;
use saber_parts::design::Piece;
use std::sync::Arc;
use viewer::materials::CharacterShader;
use viewer::uber_hueable::UberHueableMesh;
use viewer_bodies::custom_saber;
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
const BLADE_RADIUS: f32 = 0.011;
/// How far a blade's round lower end is inside the emitter.
const BLADE_SUNK: f32 = 0.018;
/// The glow around a blade's white middle is this many shells, each wider and
/// fainter than the last.
const SHELLS: usize = 14;

/// How wide a shell is, against the blade, and how bright.
fn shell(i: usize) -> (f32, f32) {
    let out = (i + 1) as f32 / SHELLS as f32;
    (1.08 + 2.2 * out * out, 0.34 * (1.0 - out).powi(2) + 0.006)
}

/// How much shorter a shell is than the blade, so that the lower ends of all
/// of them meet: the glow must not reach back over the hilt.
fn shorter(wide: f32) -> f32 {
    BLADE_RADIUS * (wide - 1.0)
}

/// What the stage is to show.
#[derive(Clone, PartialEq)]
pub(super) struct Wanted {
    pub show: Show,
    pub tab: Tab,
    /// The blade while it is lit.
    pub blade: Option<Glow>,
}

/// A lit blade's colour, and whether its middle is black.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub(super) struct Glow {
    pub colour: [f32; 3],
    pub dark: bool,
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
    blade: Vec<Entity>,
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
pub(crate) struct Stores<'w> {
    pub meshes: ResMut<'w, Assets<Mesh>>,
    pub materials: ResMut<'w, Assets<StandardMaterial>>,
    pub images: ResMut<'w, Assets<Image>>,
    pub pictures: ResMut<'w, Assets<PreviewPicture>>,
}

/// The picture's middle along the hilt, and its height, in metres.
fn framing(wanted: &Wanted, aspect: f32, zoom: f32) -> (f32, f32) {
    let (mut low, mut high) = (wanted.show.low, wanted.show.high);
    if wanted.tab == Tab::Blade {
        for (at, up) in &wanted.show.blades {
            if *up {
                high = high.max(at + BLADE_LENGTH);
            } else {
                low = low.min(at - BLADE_LENGTH);
            }
        }
    }
    let tall = (high - low) / FILL / aspect.max(0.1);
    let tall = if wanted.tab == Tab::Parts {
        tall.max(LEAST_TALL_PARTS)
    } else {
        tall.max(LEAST_TALL) * zoom
    };
    ((low + high) / 2.0, tall)
}

impl Stage {
    pub fn turn(&mut self, tab: Tab, by: Vec2) {
        self.roll += by.y;
        // Taken apart, the hilt stays across the picture.
        if tab != Tab::Parts {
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
        let (from, to) = wanted.show.picked?;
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

    /// Takes everything down.
    pub fn clear(&mut self, commands: &mut Commands) {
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
                Projection::Orthographic(OrthographicProjection::default_3d()),
                Transform::from_xyz(0.0, 0.0, 4.0),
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
            .spawn((Transform::default(), Visibility::Visible, layer))
            .id();
        self.entities = vec![camera, light, root];
        self.root = Some(root);
        camera
    }

    /// Brings the stage to what is wanted. `size` is the picture's, in
    /// pixels.
    pub fn update(
        &mut self,
        commands: &mut Commands,
        wanted: Wanted,
        size: UVec2,
        catalog: &Arc<Catalog>,
        stores: &mut Stores,
    ) {
        let size = size.clamp(UVec2::splat(64), UVec2::splat(4096));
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

        // One set of parts is made at a time. The newest wish is next.
        let ready = match &mut self.making {
            Some((_, task)) => block_on(poll_once(task)),
            None => None,
        };
        if let Some(done) = ready
            && let Some((made, _)) = self.making.take()
        {
            match done.and_then(|()| self.put(commands, &made, catalog, stores)) {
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
        {
            let parts: Vec<Piece> = wanted.show.pieces.iter().map(|p| p.piece.clone()).collect();
            let catalog = catalog.clone();
            let task = AsyncComputeTaskPool::get()
                .spawn(async move { custom_saber::prepare(&parts, &catalog) });
            self.making = Some((wanted, task));
        }
        self.aim(commands);
    }

    /// Puts prepared parts on the stage. The ones already there are moved.
    fn put(
        &mut self,
        commands: &mut Commands,
        wanted: &Wanted,
        catalog: &Catalog,
        stores: &mut Stores,
    ) -> Result<(), String> {
        let root = self.root.ok_or("there is no stage")?;
        let layer = RenderLayers::layer(LAYER);
        let mut old = std::mem::take(&mut self.parts);
        let mut new = Vec::new();
        for shown in &wanted.show.pieces {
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
        for entity in self.blade.drain(..) {
            commands.entity(entity).despawn();
        }
        if let Some(Glow { colour, dark }) = wanted.blade {
            for _ in &wanted.show.blades {
                let mut rod = |wide: f32, colour: LinearRgba, alpha_mode: AlphaMode| {
                    let radius = BLADE_RADIUS * wide;
                    commands
                        .spawn((
                            Mesh3d(
                                stores
                                    .meshes
                                    .add(Capsule3d::new(radius, BLADE_LENGTH - shorter(wide))),
                            ),
                            MeshMaterial3d(stores.materials.add(StandardMaterial {
                                base_color: colour.into(),
                                unlit: true,
                                alpha_mode,
                                ..default()
                            })),
                            Transform::default(),
                            layer.clone(),
                            ChildOf(root),
                        ))
                        .id()
                };
                let [r, g, b] = colour;
                let pale = |c: f32| 0.75 + 0.25 * c;
                let core = if dark {
                    LinearRgba::BLACK
                } else {
                    LinearRgba::rgb(pale(r), pale(g), pale(b))
                };
                self.blade.push(rod(1.0, core, AlphaMode::Opaque));
                for (wide, bright) in (0..SHELLS).map(shell) {
                    let c = LinearRgba::rgb(r * bright, g * bright, b * bright);
                    self.blade.push(rod(wide, c, AlphaMode::Add));
                }
            }
        }
        Ok(())
    }

    /// Places the hilt, its parts and the camera's edges for how the player
    /// has turned it.
    fn aim(&self, commands: &mut Commands) {
        let (Some(wanted), Some(root), Some(camera)) =
            (&self.shown, self.root, self.entities.first())
        else {
            return;
        };
        let aspect = self.size.x as f32 / self.size.y.max(1) as f32;
        let (middle, tall) = framing(wanted, aspect, 1.0 - self.zoom * 0.9);
        let mut lens = OrthographicProjection::default_3d();
        lens.scaling_mode = ScalingMode::FixedVertical {
            viewport_height: tall,
        };
        commands
            .entity(*camera)
            .insert(Projection::Orthographic(lens));
        // A quarter turn lays the hilt down: up the hilt is left, and the
        // hilt's own right is up.
        let lying = Quat::from_rotation_z(std::f32::consts::FRAC_PI_2);
        let turn = if wanted.tab == Tab::Parts {
            lying
        } else {
            Quat::from_rotation_y(self.yaw) * Quat::from_rotation_z(-LEAN.to_radians()) * lying
        };
        commands.entity(root).insert(Transform::from_rotation(turn));
        let roll = Quat::from_rotation_y(self.roll);
        let mut left: Vec<&(Piece, Entity)> = self.parts.iter().collect();
        for shown in &wanted.show.pieces {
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
        let rods = self.blade.chunks(SHELLS + 1);
        for ((at, up), rods) in wanted.show.blades.iter().zip(rods) {
            let half = BLADE_LENGTH / 2.0 - BLADE_SUNK;
            let wide = std::iter::once(1.0).chain((0..SHELLS).map(|i| shell(i).0));
            for (rod, wide) in rods.iter().zip(wide) {
                let out = half + shorter(wide) / 2.0;
                let out = if *up { out } else { -out };
                commands
                    .entity(*rod)
                    .insert(Transform::from_xyz(0.0, at + out - middle, 0.0));
            }
        }
    }
}
