//! Holograms for holocall actors and props.
//!
//! The game draws a hologram in two steps, and this module does the same:
//!
//! 1. The actor is drawn with its own lit materials into a picture of its own.
//!    [`HologramActor`] moves the actor's meshes from the world's layers to
//!    [`HOLOGRAM_RENDER_LAYER`], which only a second camera at the place of the
//!    main one sees. The materials stay as they are.
//! 2. A pass over the finished frame (`hologram_post.wgsl`) colours that
//!    picture, adds the scan lines and the edge, and lays it over the scene.
//!
//! The camera, its light and the pass exist only while there is a hologram.

use bevy::asset::{RenderAssetUsages, embedded_asset, load_embedded_asset};
use bevy::camera::visibility::{RenderLayers, VisibilitySystems};
use bevy::camera::{CameraUpdateSystems, ClearColorConfig, ImageRenderTarget, RenderTarget};
use bevy::core_pipeline::FullscreenShader;
use bevy::core_pipeline::prepass::{DepthPrepass, ViewPrepassTextures};
use bevy::core_pipeline::schedule::{Core3d, Core3dSystems};
use bevy::core_pipeline::tonemapping::Tonemapping;
use bevy::light::NotShadowCaster;
use bevy::prelude::*;
use bevy::render::extract_component::{ExtractComponent, ExtractComponentPlugin};
use bevy::render::render_asset::RenderAssets;
use bevy::render::render_resource::binding_types::{
    sampler, texture_2d, texture_depth_2d, uniform_buffer,
};
use bevy::render::render_resource::{
    AddressMode, BindGroupEntries, BindGroupLayoutDescriptor, BindGroupLayoutEntries,
    CachedRenderPipelineId, ColorTargetState, ColorWrites, Extent3d, FilterMode, FragmentState,
    LoadOp, Operations, PipelineCache, RenderPassColorAttachment, RenderPassDescriptor,
    RenderPipelineDescriptor, Sampler, SamplerBindingType, SamplerDescriptor, ShaderStages,
    ShaderType, SpecializedRenderPipeline, SpecializedRenderPipelines, StoreOp, TextureDimension,
    TextureFormat, TextureSampleType, TextureUsages, UniformBuffer,
};
use bevy::render::renderer::{RenderContext, RenderDevice, RenderQueue, ViewQuery};
use bevy::render::texture::GpuImage;
use bevy::render::view::{ExtractedView, ViewTarget, ViewUniform, ViewUniformOffset, ViewUniforms};
use bevy::render::{Render, RenderApp, RenderStartup, RenderSystems};
use bevy::shader::Shader;
use bevy::transform::TransformSystems;

use crate::MainCamera;
use crate::swtor_bloom::SwtorBloomParams;

/// The layer that only the hologram camera and its light see.
pub const HOLOGRAM_RENDER_LAYER: usize = 12;

/// The layers the main camera sees. A hologram leaves both.
const WORLD_LAYERS: [usize; 2] = [0, 2];

/// The colours of every hologram, as the game's encoded values.
#[derive(Resource, Debug, Clone)]
pub struct HologramSettings {
    /// The colour ramp from its bright end to its dark end.
    pub projector_hues: [Vec4; 4],
    /// The colour of the band that runs down the picture.
    pub scanline_color: Vec4,
}

impl Default for HologramSettings {
    /// The game's default hologram colours.
    fn default() -> Self {
        Self {
            projector_hues: [
                Vec4::new(0.129412, 0.937255, 0.976471, 1.0),
                Vec4::new(0.203922, 0.627451, 0.792157, 1.0),
                Vec4::new(0.168627, 0.27451, 0.486275, 1.0),
                Vec4::new(0.011765, 0.023529, 0.047059, 1.0),
            ],
            scanline_color: Vec4::new(0.129412, 0.129412, 0.129412, 1.0),
        }
    }
}

/// Marker placed on an actor root entity while hologram mode is active.
#[derive(Component, Default, Clone, Copy)]
pub struct HologramActor;

/// What a mesh had before its actor became a hologram.
#[derive(Component)]
pub(crate) struct SavedFromHologram {
    layers: Option<RenderLayers>,
    had_not_shadow_caster: bool,
}

/// The camera that draws the hologram's own picture.
#[derive(Component, Clone, Copy, ExtractComponent)]
struct HologramCapture;

/// The copy of the scene's main directional light that the hologram camera
/// sees. Without one, the character shaders leave out the room's light.
#[derive(Component)]
struct HologramLight;

/// The picture the hologram camera draws into.
#[derive(Resource)]
struct HologramTarget {
    image: Handle<Image>,
    size: UVec2,
}

/// Put on the main camera while there is a hologram. It makes the render world
/// lay the hologram over the camera's picture.
#[derive(Component, Clone, ExtractComponent)]
pub struct HologramComposite {
    capture: Handle<Image>,
    settings: HologramSettings,
    clock: f32,
    bloom: f32,
}

#[derive(Clone, Copy, Default, ShaderType)]
struct HologramUniform {
    hues: [Vec4; 4],
    scanline: Vec4,
    clock: f32,
    bloom: f32,
    has_scene_depth: u32,
    _pad: u32,
}

fn capture_image(size: UVec2) -> Image {
    let mut image = Image::new_fill(
        Extent3d {
            width: size.x.max(1),
            height: size.y.max(1),
            depth_or_array_layers: 1,
        },
        TextureDimension::D2,
        &[0, 0, 0, 0],
        TextureFormat::Rgba8UnormSrgb,
        RenderAssetUsages::RENDER_WORLD,
    );
    image.texture_descriptor.usage |=
        TextureUsages::RENDER_ATTACHMENT | TextureUsages::TEXTURE_BINDING;
    image
}

/// The layers of a hologram's mesh that has the layers `now`. Layers of the
/// portraits stay. `None` means the world does not show the mesh, and so it
/// stays as it is.
fn hologram_layers(now: Option<&RenderLayers>) -> Option<RenderLayers> {
    let now = now.cloned().unwrap_or_default();
    if !now.intersects(&RenderLayers::from_layers(&WORLD_LAYERS)) {
        return None;
    }
    Some(
        WORLD_LAYERS
            .into_iter()
            .fold(now, RenderLayers::without)
            .with(HOLOGRAM_RENDER_LAYER),
    )
}

/// The shader's clock. Both of its waves repeat after 4 pi seconds, and a
/// small number keeps the narrow jump of the picture exact.
fn hologram_clock(seconds: f64) -> f32 {
    (seconds % (4.0 * std::f64::consts::PI)) as f32
}

/// How much of a hologram's colour blooms in a room with this bloom intensity.
/// A weaker room gives a hologram more, so that it always glows. The material's
/// own bloom amount is taken as 1.
fn hologram_bloom(room_intensity: f32) -> f32 {
    if room_intensity <= 0.0 {
        return 0.0;
    }
    const MATERIAL: f32 = 0.45;
    MATERIAL * (0.85 / room_intensity.max(0.25) + 0.15)
}

/// Registers the systems that film holograms and the pass that shows them.
pub struct HologramPlugin;

impl Plugin for HologramPlugin {
    fn build(&self, app: &mut App) {
        embedded_asset!(app, "hologram_post.wgsl");
        let size = UVec2::splat(16);
        let image = app
            .world_mut()
            .resource_mut::<Assets<Image>>()
            .add(capture_image(size));
        app.init_resource::<HologramSettings>()
            .insert_resource(HologramTarget { image, size })
            .add_plugins((
                ExtractComponentPlugin::<HologramCapture>::default(),
                ExtractComponentPlugin::<HologramComposite>::default(),
            ))
            .add_systems(
                PostUpdate,
                (
                    (
                        restore_hologram_meshes,
                        mark_hologram_meshes,
                        film_holograms,
                    )
                        .chain()
                        .before(CameraUpdateSystems)
                        .before(TransformSystems::Propagate),
                    // The camera shake moves the main camera late, so its
                    // final place is copied.
                    follow_main_camera
                        .after(TransformSystems::Propagate)
                        .before(VisibilitySystems::UpdateFrusta),
                ),
            );

        let Some(render_app) = app.get_sub_app_mut(RenderApp) else {
            return;
        };
        render_app
            .init_resource::<SpecializedRenderPipelines<HologramPipeline>>()
            .add_systems(RenderStartup, init_hologram_pipeline)
            .add_systems(
                Render,
                prepare_hologram_pipelines.in_set(RenderSystems::Prepare),
            )
            .add_systems(
                Core3d,
                draw_hologram
                    .after(Core3dSystems::PostProcess)
                    .after(crate::force_ghost::ForceGhostPass)
                    .before(crate::colorcube::ColorCubePass),
            );
    }
}

/// A mesh that is part of a character or a prop. Effects have other materials
/// and stay as they are.
type SolidMaterial = Or<(
    With<MeshMaterial3d<StandardMaterial>>,
    With<MeshMaterial3d<crate::skin::SkinMaterial>>,
    With<MeshMaterial3d<crate::hair::HairMaterial>>,
    With<MeshMaterial3d<crate::eye::EyeMaterial>>,
    With<MeshMaterial3d<crate::garment::GarmentMaterial>>,
    With<MeshMaterial3d<crate::garment_scrolling::GarmentScrollingMaterial>>,
    With<MeshMaterial3d<crate::creature::CreatureMaterial>>,
    With<MeshMaterial3d<crate::uber::UberMaterial>>,
    With<MeshMaterial3d<crate::uber_hueable::UberHueableMaterial>>,
    With<MeshMaterial3d<crate::atlas_char::AtlasCharMaterial>>,
)>;

/// Moves the meshes of every hologram off the world's layers. It looks every
/// frame, because a character is dressed after it is spawned and can change
/// its clothes.
#[allow(clippy::type_complexity)]
fn mark_hologram_meshes(
    mut commands: Commands,
    actors: Query<Entity, With<HologramActor>>,
    children: Query<&Children>,
    meshes: Query<
        (
            Option<&RenderLayers>,
            Has<NotShadowCaster>,
            Option<&SavedFromHologram>,
        ),
        (With<Mesh3d>, SolidMaterial),
    >,
) {
    for root in &actors {
        for entity in std::iter::once(root).chain(children.iter_descendants(root)) {
            let Ok((layers, not_shadow_caster, saved)) = meshes.get(entity) else {
                continue;
            };
            let Some(hologram) = hologram_layers(layers) else {
                continue;
            };
            commands.entity(entity).try_insert((
                hologram,
                NotShadowCaster,
                SavedFromHologram {
                    layers: layers.cloned(),
                    had_not_shadow_caster: saved
                        .map_or(not_shadow_caster, |saved| saved.had_not_shadow_caster),
                },
            ));
        }
    }
}

/// Puts the meshes of an actor that is no longer a hologram back.
pub(crate) fn restore_hologram_meshes(
    mut commands: Commands,
    mut removed: RemovedComponents<HologramActor>,
    actors: Query<(), With<HologramActor>>,
    children: Query<&Children>,
    saved: Query<&SavedFromHologram>,
) {
    for root in removed.read() {
        // It became a hologram again in the same frame.
        if actors.contains(root) {
            continue;
        }
        for entity in std::iter::once(root).chain(children.iter_descendants(root)) {
            let Ok(saved) = saved.get(entity) else {
                continue;
            };
            let mut mesh = commands.entity(entity);
            mesh.try_remove::<SavedFromHologram>();
            if !saved.had_not_shadow_caster {
                mesh.try_remove::<NotShadowCaster>();
            }
            match &saved.layers {
                Some(layers) => {
                    mesh.try_insert(layers.clone());
                }
                None => {
                    mesh.try_remove::<RenderLayers>();
                }
            }
        }
    }
}

/// Spawns the hologram camera and its light with the first hologram, keeps them
/// like the main ones, and removes them after the last.
#[allow(clippy::too_many_arguments, clippy::type_complexity)]
fn film_holograms(
    mut commands: Commands,
    actors: Query<(), With<HologramActor>>,
    main: Query<
        (
            Entity,
            &Camera,
            &Projection,
            &Transform,
            Option<&AmbientLight>,
            Option<&SwtorBloomParams>,
            Has<HologramComposite>,
        ),
        With<MainCamera>,
    >,
    mut capture: Query<(Entity, &mut Projection), (With<HologramCapture>, Without<MainCamera>)>,
    suns: Query<(&DirectionalLight, &Transform, Option<&RenderLayers>), Without<HologramLight>>,
    mut light: Query<
        (Entity, &mut DirectionalLight, &mut Transform),
        (With<HologramLight>, Without<MainCamera>),
    >,
    mut target: ResMut<HologramTarget>,
    mut images: ResMut<Assets<Image>>,
    settings: Res<HologramSettings>,
    time: Res<Time>,
) {
    let Ok((camera, view, projection, place, ambient, bloom, composited)) = main.single() else {
        return;
    };
    if actors.is_empty() {
        for (entity, _) in &capture {
            commands.entity(entity).despawn();
        }
        for (entity, ..) in &light {
            commands.entity(entity).despawn();
        }
        if composited {
            commands.entity(camera).remove::<HologramComposite>();
        }
        return;
    }

    if let Some(size) = view.physical_viewport_size()
        && size.x > 0
        && size.y > 0
        && size != target.size
        && let Some(mut image) = images.get_mut(&target.image)
    {
        *image = capture_image(size);
        target.size = size;
    }

    let filming = if let Ok((entity, mut own)) = capture.single_mut() {
        *own = projection.clone();
        entity
    } else {
        commands
            .spawn((
                HologramCapture,
                Camera3d::default(),
                Camera {
                    order: -8,
                    clear_color: ClearColorConfig::Custom(Color::NONE),
                    ..default()
                },
                RenderTarget::Image(ImageRenderTarget {
                    handle: target.image.clone(),
                    scale_factor: 1.0,
                }),
                projection.clone(),
                *place,
                RenderLayers::layer(HOLOGRAM_RENDER_LAYER),
                DepthPrepass,
                Msaa::Off,
                Tonemapping::None,
            ))
            .id()
    };
    if let Some(ambient) = ambient {
        commands.entity(filming).insert(ambient.clone());
    }

    // The light the character shaders choose in the main view: one with
    // shadows first, then the brightest.
    let world = RenderLayers::from_layers(&WORLD_LAYERS);
    let sun = suns
        .iter()
        .filter(|(sun, _, layers)| {
            sun.illuminance > 0.0 && layers.is_none_or(|layers| layers.intersects(&world))
        })
        .max_by(|(a, ..), (b, ..)| {
            a.shadow_maps_enabled
                .cmp(&b.shadow_maps_enabled)
                .then(a.illuminance.total_cmp(&b.illuminance))
        });
    if let Some((sun, turn, _)) = sun {
        // A second view with shadows would need shadow maps of its own.
        let own = DirectionalLight {
            shadow_maps_enabled: false,
            ..*sun
        };
        if let Ok((_, mut light, mut at)) = light.single_mut() {
            *light = own;
            *at = *turn;
        } else {
            commands.spawn((
                HologramLight,
                own,
                *turn,
                RenderLayers::layer(HOLOGRAM_RENDER_LAYER),
            ));
        }
    }

    commands.entity(camera).insert(HologramComposite {
        capture: target.image.clone(),
        settings: settings.clone(),
        clock: hologram_clock(time.elapsed_secs_f64()),
        bloom: hologram_bloom(bloom.map_or(0.0, |bloom| bloom.intensity)),
    });
}

#[allow(clippy::type_complexity)]
fn follow_main_camera(
    main: Query<&GlobalTransform, With<MainCamera>>,
    mut capture: Query<
        (&mut Transform, &mut GlobalTransform),
        (With<HologramCapture>, Without<MainCamera>),
    >,
) {
    let Ok(main) = main.single() else { return };
    for (mut own, mut global) in &mut capture {
        *own = main.compute_transform();
        *global = *main;
    }
}

#[derive(Resource)]
struct HologramPipeline {
    layout: BindGroupLayoutDescriptor,
    sampler: Sampler,
    fullscreen_shader: FullscreenShader,
    shader: Handle<Shader>,
}

impl SpecializedRenderPipeline for HologramPipeline {
    type Key = TextureFormat;

    fn specialize(&self, format: Self::Key) -> RenderPipelineDescriptor {
        RenderPipelineDescriptor {
            label: Some("openhero_hologram_pipeline".into()),
            layout: vec![self.layout.clone()],
            vertex: self.fullscreen_shader.to_vertex_state(),
            fragment: Some(FragmentState {
                shader: self.shader.clone(),
                entry_point: Some("fs_main".into()),
                targets: vec![Some(ColorTargetState {
                    format,
                    blend: None,
                    write_mask: ColorWrites::ALL,
                })],
                ..default()
            }),
            ..default()
        }
    }
}

#[derive(Component)]
struct ViewHologramPipeline(CachedRenderPipelineId);

fn init_hologram_pipeline(
    mut commands: Commands,
    device: Res<RenderDevice>,
    fullscreen_shader: Res<FullscreenShader>,
    asset_server: Res<AssetServer>,
) {
    let picture = || texture_2d(TextureSampleType::Float { filterable: true });
    let layout = BindGroupLayoutDescriptor::new(
        "openhero_hologram_layout",
        &BindGroupLayoutEntries::with_indices(
            ShaderStages::FRAGMENT,
            (
                (0, picture()),
                (1, picture()),
                (2, sampler(SamplerBindingType::Filtering)),
                (3, texture_depth_2d()),
                (4, texture_depth_2d()),
                (5, uniform_buffer::<ViewUniform>(true)),
                (6, uniform_buffer::<HologramUniform>(false)),
            ),
        ),
    );
    let sampler = device.create_sampler(&SamplerDescriptor {
        label: Some("openhero_hologram_sampler"),
        address_mode_u: AddressMode::ClampToEdge,
        address_mode_v: AddressMode::ClampToEdge,
        mag_filter: FilterMode::Linear,
        min_filter: FilterMode::Linear,
        ..default()
    });
    commands.insert_resource(HologramPipeline {
        layout,
        sampler,
        fullscreen_shader: fullscreen_shader.clone(),
        shader: load_embedded_asset!(asset_server.as_ref(), "hologram_post.wgsl"),
    });
}

fn prepare_hologram_pipelines(
    mut commands: Commands,
    pipeline_cache: Res<PipelineCache>,
    pipeline: Res<HologramPipeline>,
    mut pipelines: ResMut<SpecializedRenderPipelines<HologramPipeline>>,
    views: Query<(Entity, &ExtractedView), With<HologramComposite>>,
) {
    for (entity, view) in &views {
        let id = pipelines.specialize(&pipeline_cache, &pipeline, view.target_format);
        commands.entity(entity).insert(ViewHologramPipeline(id));
    }
}

/// Lays the hologram over the view. Until its picture and its shader are ready,
/// the frame stays as it is.
#[allow(clippy::too_many_arguments, clippy::type_complexity)]
fn draw_hologram(
    view: ViewQuery<(
        &ViewTarget,
        &HologramComposite,
        &ViewHologramPipeline,
        &ViewUniformOffset,
        Option<&ViewPrepassTextures>,
    )>,
    captures: Query<&ViewPrepassTextures, With<HologramCapture>>,
    pipeline: Res<HologramPipeline>,
    pipeline_cache: Res<PipelineCache>,
    images: Res<RenderAssets<GpuImage>>,
    view_uniforms: Res<ViewUniforms>,
    queue: Res<RenderQueue>,
    mut uniform: Local<UniformBuffer<HologramUniform>>,
    mut ctx: RenderContext,
) {
    let (target, composite, id, view_offset, prepass) = view.into_inner();
    let (Some(render_pipeline), Some(capture), Some(capture_depth), Some(view_binding)) = (
        pipeline_cache.get_render_pipeline(id.0),
        images.get(&composite.capture),
        captures
            .iter()
            .next()
            .and_then(ViewPrepassTextures::depth_view),
        view_uniforms.uniforms.binding(),
    ) else {
        return;
    };
    let scene_depth = prepass.and_then(ViewPrepassTextures::depth_view);
    uniform.set(HologramUniform {
        hues: composite.settings.projector_hues,
        scanline: composite.settings.scanline_color,
        clock: composite.clock,
        bloom: composite.bloom,
        has_scene_depth: u32::from(scene_depth.is_some()),
        _pad: 0,
    });
    let device = ctx.render_device().clone();
    uniform.write_buffer(&device, &queue);
    let Some(uniform_binding) = uniform.binding() else {
        return;
    };

    let post = target.post_process_write();
    let bind_group = device.create_bind_group(
        "openhero_hologram_bind_group",
        &pipeline_cache.get_bind_group_layout(&pipeline.layout),
        &BindGroupEntries::with_indices((
            (0, post.source),
            (1, &capture.texture_view),
            (2, &pipeline.sampler),
            (3, capture_depth),
            // The shader does not read this one without the scene's depth.
            (4, scene_depth.unwrap_or(capture_depth)),
            (5, view_binding),
            (6, uniform_binding),
        )),
    );
    let mut pass = ctx
        .command_encoder()
        .begin_render_pass(&RenderPassDescriptor {
            label: Some("openhero_hologram_pass"),
            color_attachments: &[Some(RenderPassColorAttachment {
                view: post.destination,
                depth_slice: None,
                resolve_target: None,
                ops: Operations {
                    load: LoadOp::Clear(Default::default()),
                    store: StoreOp::Store,
                },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
    pass.set_pipeline(render_pipeline);
    pass.set_bind_group(0, &bind_group, &[view_offset.offset]);
    pass.draw(0..3, 0..1);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::skin::SkinMaterial;

    fn layers_of(app: &App, entity: Entity) -> Option<RenderLayers> {
        app.world().get::<RenderLayers>(entity).cloned()
    }

    #[test]
    fn a_hologram_leaves_the_world_and_keeps_its_portrait_layers() {
        assert_eq!(
            hologram_layers(None),
            Some(RenderLayers::layer(HOLOGRAM_RENDER_LAYER))
        );
        assert_eq!(
            hologram_layers(Some(&RenderLayers::from_layers(&[0, 2, 5]))),
            Some(RenderLayers::from_layers(&[5, HOLOGRAM_RENDER_LAYER]))
        );
        // The outline of the mouse-over glow is not the actor.
        assert_eq!(hologram_layers(Some(&RenderLayers::layer(3))), None);
    }

    #[test]
    fn meshes_keep_their_material_and_get_their_layers_back() {
        let mut app = App::new();
        app.add_systems(
            Update,
            (restore_hologram_meshes, mark_hologram_meshes).chain(),
        );
        let root = app.world_mut().spawn(HologramActor).id();
        let skin = || {
            (
                Mesh3d::default(),
                MeshMaterial3d(Handle::<SkinMaterial>::default()),
                ChildOf(root),
            )
        };
        let seen = RenderLayers::from_layers(&[0, 2, 5]);
        let first = app.world_mut().spawn((skin(), seen.clone())).id();
        app.update();
        // A piece that is put on later joins the hologram too.
        let late = app.world_mut().spawn((skin(), NotShadowCaster)).id();
        let effect = app
            .world_mut()
            .spawn((Mesh3d::default(), ChildOf(root)))
            .id();
        app.update();

        let hologram = RenderLayers::layer(HOLOGRAM_RENDER_LAYER);
        assert_eq!(layers_of(&app, first), Some(hologram.clone().with(5)));
        assert_eq!(layers_of(&app, late), Some(hologram));
        assert_eq!(layers_of(&app, effect), None);
        for mesh in [first, late] {
            let mesh = app.world().entity(mesh);
            assert!(mesh.contains::<MeshMaterial3d<SkinMaterial>>());
            assert!(mesh.contains::<NotShadowCaster>());
        }

        app.world_mut().entity_mut(root).remove::<HologramActor>();
        app.update();
        assert_eq!(layers_of(&app, first), Some(seen));
        assert_eq!(layers_of(&app, late), None);
        assert!(!app.world().entity(first).contains::<NotShadowCaster>());
        assert!(app.world().entity(late).contains::<NotShadowCaster>());
    }

    #[test]
    fn the_camera_and_its_light_exist_only_with_a_hologram() {
        let mut app = App::new();
        let mut images = Assets::<Image>::default();
        let size = UVec2::splat(16);
        let image = images.add(capture_image(size));
        app.insert_resource(images)
            .insert_resource(HologramTarget { image, size })
            .init_resource::<HologramSettings>()
            .init_resource::<Time>()
            .add_systems(Update, film_holograms);
        let camera = app
            .world_mut()
            .spawn((MainCamera, Camera3d::default()))
            .id();
        for (illuminance, shadow_maps_enabled) in [(900.0, false), (500.0, true)] {
            app.world_mut().spawn((
                DirectionalLight {
                    illuminance,
                    shadow_maps_enabled,
                    ..default()
                },
                Transform::default(),
            ));
        }
        let counts = |app: &mut App| {
            let world = app.world_mut();
            (
                world
                    .query_filtered::<(), With<HologramCapture>>()
                    .iter(world)
                    .count(),
                world
                    .query_filtered::<(), With<HologramLight>>()
                    .iter(world)
                    .count(),
            )
        };
        app.update();
        assert_eq!(counts(&mut app), (0, 0));

        let actor = app.world_mut().spawn(HologramActor).id();
        app.update();
        app.update();
        assert_eq!(counts(&mut app), (1, 1));
        assert!(app.world().entity(camera).contains::<HologramComposite>());
        let world = app.world_mut();
        let light = world
            .query_filtered::<&DirectionalLight, With<HologramLight>>()
            .single(world)
            .unwrap();
        assert_eq!(light.illuminance, 500.0);
        assert!(!light.shadow_maps_enabled);

        app.world_mut().entity_mut(actor).despawn();
        app.update();
        assert_eq!(counts(&mut app), (0, 0));
        assert!(!app.world().entity(camera).contains::<HologramComposite>());
    }

    #[test]
    fn the_clock_wraps_where_both_waves_repeat() {
        let seconds = 3600.25;
        let clock = f64::from(hologram_clock(seconds));
        assert!((0.0..4.0 * std::f64::consts::PI).contains(&clock));
        for speed in [1.0, 2.5] {
            assert!(((seconds * speed).sin() - (clock * speed).sin()).abs() < 1e-4);
        }
    }

    #[test]
    fn a_hologram_blooms_more_in_a_room_with_little_bloom() {
        assert_eq!(hologram_bloom(0.0), 0.0);
        assert!((hologram_bloom(1.0) - 0.45).abs() < 1e-5);
        assert!((hologram_bloom(0.25) - 0.45 * 3.55).abs() < 1e-5);
        assert_eq!(hologram_bloom(0.1), hologram_bloom(0.25));
    }
}
