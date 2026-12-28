//! The game's screen-space ambient occlusion for the main camera.
//!
//! A camera with [`SwtorSsao`] and a depth prepass gets four fullscreen
//! passes between the prepass and the main pass. The first compares the depth
//! around each pixel at half size with 32 taps and a noise that never moves.
//! The next two smooth it, sideways and then up and down. The last one
//! stretches it with bilinear filtering over the part of the screen that the
//! main pass draws, which is smaller than the window while an upscaler runs.
//!
//! The materials read the result from Bevy's own ambient occlusion binding,
//! so Bevy has to believe that its ambient occlusion is on for this view.
//! Bevy's own passes never run, because they need a normal prepass and their
//! noise is made for temporal anti-aliasing. The steps in the render world
//! are these.
//!
//! 1. `extract_ssao` marks the view and adds Bevy's setting to it, so that
//!    the materials are built with the ambient occlusion binding.
//! 2. `hide_from_bevy` takes the setting off again before Bevy's own
//!    ambient occlusion systems look for it.
//! 3. `bind_ssao` builds the view's bind group once more with the picture
//!    of this module in the binding.
//!
//! Bevy keeps some fields of the component that carries the binding private.
//! `request_carrier` therefore has Bevy fill one for a 32 pixel camera that
//! draws nothing, once, and `keep_carrier` stores it.

use bevy::asset::{embedded_asset, load_embedded_asset};
use bevy::camera::{CameraOutputMode, ClearColorConfig, MainPassResolutionOverride, MsaaWriteback};
use bevy::core_pipeline::FullscreenShader;
use bevy::core_pipeline::prepass::{DepthPrepass, NormalPrepass, ViewPrepassTextures};
use bevy::core_pipeline::schedule::{Core3d, Core3dSystems};
use bevy::ecs::query::QueryState;
use bevy::ecs::schedule::ScheduleLabel;
use bevy::image::ToExtents;
use bevy::pbr::{
    ScreenSpaceAmbientOcclusion, ScreenSpaceAmbientOcclusionResources,
    prepare_mesh_view_bind_groups,
};
use bevy::prelude::*;
use bevy::render::camera::ExtractedCamera;
use bevy::render::render_resource::binding_types::{
    sampler, texture_2d, texture_depth_2d, uniform_buffer,
};
use bevy::render::render_resource::{
    AddressMode, BindGroup, BindGroupEntries, BindGroupLayoutDescriptor, BindGroupLayoutEntries,
    BufferId, CachedRenderPipelineId, ColorTargetState, ColorWrites, FilterMode, FragmentState,
    LoadOp, Operations, PipelineCache, RenderPassColorAttachment, RenderPassDescriptor,
    RenderPipeline, RenderPipelineDescriptor, Sampler, SamplerBindingType, SamplerDescriptor,
    ShaderStages, StoreOp, TextureDescriptor, TextureDimension, TextureFormat, TextureSampleType,
    TextureUsages, TextureView, TextureViewId,
};
use bevy::render::renderer::{RenderContext, RenderDevice, ViewQuery};
use bevy::render::sync_world::RenderEntity;
use bevy::render::texture::{CachedTexture, TextureCache};
use bevy::render::view::{ViewUniform, ViewUniformOffset, ViewUniforms};
use bevy::render::{Extract, ExtractSchedule, Render, RenderApp, RenderStartup, RenderSystems};

/// Gives this 3D camera the game's ambient occlusion. It needs a
/// `DepthPrepass` and `Msaa::Off`, and does nothing without them. Only one
/// camera at a time can have it.
#[derive(Component, Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SwtorSsao;

/// The size of the occlusion picture for a main pass of `full` pixels. It is
/// half the size, and larger windows get less than half: beyond 1920 by 1080
/// the size is halfway between the half and 960 by 540.
pub fn occlusion_size(full: UVec2) -> UVec2 {
    let half = full / 2;
    let size = if full.x > 1920 || full.y > 1080 {
        (half + UVec2::new(960, 540)) / 2
    } else {
        half
    };
    size.max(UVec2::ONE)
}

/// Registers the ambient occlusion passes.
pub struct SwtorSsaoPlugin;

impl Plugin for SwtorSsaoPlugin {
    fn build(&self, app: &mut App) {
        embedded_asset!(app, "swtor_ssao.wgsl");
        let Some(render_app) = app.get_sub_app_mut(RenderApp) else {
            return;
        };
        render_app
            .init_resource::<Carrier>()
            .add_systems(RenderStartup, init_ssao_pipelines)
            .add_systems(ExtractSchedule, extract_ssao)
            .add_systems(
                Render,
                (
                    (hide_from_bevy, request_carrier)
                        .chain()
                        .in_set(RenderSystems::PhaseSort),
                    prepare_ssao_targets.in_set(RenderSystems::PrepareResources),
                    keep_carrier
                        .in_set(RenderSystems::PrepareResourcesFlush)
                        .run_if(any_with_component::<CarrierCamera>),
                    bind_ssao
                        .in_set(RenderSystems::Prepare)
                        .after(RenderSystems::PrepareBindGroups)
                        .run_if(any_with_component::<SsaoTargets>),
                    drop_carrier_camera.in_set(RenderSystems::Cleanup),
                ),
            )
            .add_systems(
                Core3d,
                draw_ssao
                    .after(Core3dSystems::Prepass)
                    .before(Core3dSystems::MainPass),
            );
    }
}

/// The filled component of Bevy that carries a picture to the binding, and
/// how often it was asked for.
#[derive(Resource, Default)]
struct Carrier {
    kept: Option<ScreenSpaceAmbientOcclusionResources>,
    tries: u32,
}

/// After this many frames without an answer, ambient occlusion stays off.
/// Bevy gives none on a graphics card that cannot run its own passes.
const CARRIER_TRIES: u32 = 8;

/// The camera that draws nothing and that Bevy fills a carrier for.
#[derive(Component)]
struct CarrierCamera;

/// A render-world view that waits for the carrier.
#[derive(Component)]
struct SsaoWanted;

/// A render-world view that is drawn with ambient occlusion this frame.
#[derive(Component)]
struct SsaoView;

/// The pictures of one view. `a` and `b` have the occlusion size, and `full`
/// has the size of the camera's textures.
#[derive(Component)]
struct SsaoTargets {
    a: CachedTexture,
    b: CachedTexture,
    full: CachedTexture,
}

/// Marks the view of the camera with [`SwtorSsao`]. The mark, the shader
/// variant and the bound picture always belong to the same frame.
#[allow(clippy::type_complexity)]
fn extract_ssao(
    mut commands: Commands,
    cameras: Extract<
        Query<
            (
                RenderEntity,
                &Camera,
                &Msaa,
                Has<DepthPrepass>,
                Has<NormalPrepass>,
                Has<SwtorSsao>,
            ),
            With<Camera3d>,
        >,
    >,
    carrier: Res<Carrier>,
    marked: Query<(), Or<(With<SsaoView>, With<SsaoWanted>)>>,
) {
    let mut taken = false;
    for (entity, camera, msaa, depth, normal, asked) in &cameras {
        let drawn = |size: Option<UVec2>| size.is_some_and(|s| s.x > 0 && s.y > 0);
        let on = asked
            && !taken
            && camera.is_active
            && *msaa == Msaa::Off
            && depth
            && !normal
            && drawn(camera.physical_target_size())
            && drawn(camera.physical_viewport_size());
        let was_marked = marked.contains(entity);
        if !on && !was_marked {
            continue;
        }
        let Ok(mut render) = commands.get_entity(entity) else {
            continue;
        };
        if !on {
            render.remove::<(
                SsaoView,
                SsaoWanted,
                SsaoTargets,
                ScreenSpaceAmbientOcclusion,
            )>();
            continue;
        }
        taken = true;
        if carrier.kept.is_some() {
            // Bevy's setting brings a normal prepass along, which the view
            // does not draw.
            render
                .insert((SsaoView, ScreenSpaceAmbientOcclusion::default()))
                .remove::<(SsaoWanted, NormalPrepass)>();
        } else {
            render
                .insert(SsaoWanted)
                .remove::<(SsaoView, SsaoTargets)>();
        }
    }
}

/// Takes Bevy's setting off the view once the materials are chosen.
fn hide_from_bevy(
    mut commands: Commands,
    views: Query<Entity, (With<SsaoView>, With<ScreenSpaceAmbientOcclusion>)>,
) {
    for view in &views {
        commands
            .entity(view)
            .remove::<ScreenSpaceAmbientOcclusion>();
    }
}

/// Adds the camera that Bevy fills a carrier for, while a view waits.
fn request_carrier(
    mut commands: Commands,
    mut carrier: ResMut<Carrier>,
    waiting: Query<(), With<SsaoWanted>>,
) {
    if waiting.is_empty() || carrier.kept.is_some() || carrier.tries > CARRIER_TRIES {
        return;
    }
    carrier.tries += 1;
    if carrier.tries > CARRIER_TRIES {
        warn!("ambient occlusion stays off because this graphics card does not support it");
        return;
    }
    let size = Some(UVec2::splat(32));
    commands.spawn((
        CarrierCamera,
        ExtractedCamera {
            target: None,
            physical_viewport_size: size,
            physical_target_size: size,
            viewport: None,
            schedule: Core3d.intern(),
            order: 0,
            output_mode: CameraOutputMode::Skip,
            msaa_writeback: MsaaWriteback::Off,
            clear_color: ClearColorConfig::None,
            sorted_camera_index_for_target: 0,
            exposure: 1.0,
            hdr: false,
            compositing_space: None,
        },
        ScreenSpaceAmbientOcclusion::default(),
    ));
}

/// Stores the carrier that Bevy filled.
fn keep_carrier(
    world: &mut World,
    cameras: &mut QueryState<
        Entity,
        (
            With<CarrierCamera>,
            With<ScreenSpaceAmbientOcclusionResources>,
        ),
    >,
) {
    let Some(camera) = cameras.iter(world).next() else {
        return;
    };
    let filled = world
        .entity_mut(camera)
        .take::<ScreenSpaceAmbientOcclusionResources>();
    world.resource_mut::<Carrier>().kept = filled;
}

/// Removes the camera at the end of the frame, when no system of Bevy has a
/// command for it left.
fn drop_carrier_camera(mut commands: Commands, cameras: Query<Entity, With<CarrierCamera>>) {
    for camera in &cameras {
        commands.entity(camera).despawn();
    }
}

/// Fetches the pictures of the view for this frame.
fn prepare_ssao_targets(
    mut commands: Commands,
    mut cache: ResMut<TextureCache>,
    device: Res<RenderDevice>,
    views: Query<
        (
            Entity,
            &ExtractedCamera,
            Option<&MainPassResolutionOverride>,
        ),
        With<SsaoView>,
    >,
) {
    for (entity, camera, resolution) in &views {
        let (Some(target), Some(viewport)) =
            (camera.physical_target_size, camera.physical_viewport_size)
        else {
            continue;
        };
        let half = occlusion_size(resolution.map_or(viewport, |r| r.0));
        let mut picture = |label, size: UVec2| {
            cache.get(
                &device,
                TextureDescriptor {
                    label: Some(label),
                    size: size.to_extents(),
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: TextureDimension::D2,
                    format: TextureFormat::R8Unorm,
                    usage: TextureUsages::RENDER_ATTACHMENT | TextureUsages::TEXTURE_BINDING,
                    view_formats: &[],
                },
            )
        };
        let targets = SsaoTargets {
            a: picture("swtor_ssao_a", half),
            b: picture("swtor_ssao_b", half),
            full: picture("swtor_ssao_full", target),
        };
        commands.entity(entity).insert(targets);
    }
}

/// Builds the view's bind group again with this module's picture in Bevy's
/// ambient occlusion binding. Bevy built it without one just before, because
/// its own ambient occlusion systems must not see the carrier on the view.
fn bind_ssao(
    world: &mut World,
    views: &mut QueryState<(Entity, &'static SsaoTargets), With<SsaoView>>,
) {
    let Some((view, picture)) = views
        .iter(world)
        .next()
        .map(|(entity, targets)| (entity, targets.full.clone()))
    else {
        return;
    };
    let Some(mut carrier) = world.resource_mut::<Carrier>().kept.take() else {
        return;
    };
    carrier.screen_space_ambient_occlusion_texture = picture;
    world.entity_mut(view).insert(carrier);
    if let Err(err) = world.run_system_cached(prepare_mesh_view_bind_groups) {
        error!("ambient occlusion could not be bound: {err}");
    }
    let carrier = world
        .entity_mut(view)
        .take::<ScreenSpaceAmbientOcclusionResources>();
    world.resource_mut::<Carrier>().kept = carrier;
}

#[derive(Resource)]
struct SsaoPipelines {
    depth_layout: BindGroupLayoutDescriptor,
    source_layout: BindGroupLayoutDescriptor,
    sampler: Sampler,
    occlusion: CachedRenderPipelineId,
    blur_x: CachedRenderPipelineId,
    blur_y: CachedRenderPipelineId,
    resolve: CachedRenderPipelineId,
}

fn init_ssao_pipelines(
    mut commands: Commands,
    device: Res<RenderDevice>,
    pipeline_cache: Res<PipelineCache>,
    fullscreen_shader: Res<FullscreenShader>,
    asset_server: Res<AssetServer>,
) {
    let depth_layout = BindGroupLayoutDescriptor::new(
        "swtor_ssao_depth_layout",
        &BindGroupLayoutEntries::with_indices(
            ShaderStages::FRAGMENT,
            (
                (0, texture_depth_2d()),
                (1, uniform_buffer::<ViewUniform>(true)),
            ),
        ),
    );
    let source_layout = BindGroupLayoutDescriptor::new(
        "swtor_ssao_source_layout",
        &BindGroupLayoutEntries::with_indices(
            ShaderStages::FRAGMENT,
            (
                (2, texture_2d(TextureSampleType::Float { filterable: true })),
                (3, sampler(SamplerBindingType::Filtering)),
            ),
        ),
    );
    let linear = device.create_sampler(&SamplerDescriptor {
        label: Some("swtor_ssao_sampler"),
        address_mode_u: AddressMode::ClampToEdge,
        address_mode_v: AddressMode::ClampToEdge,
        mag_filter: FilterMode::Linear,
        min_filter: FilterMode::Linear,
        ..default()
    });
    let shader = load_embedded_asset!(asset_server.as_ref(), "swtor_ssao.wgsl");
    let pipeline = |entry: &'static str, layout: &BindGroupLayoutDescriptor| {
        pipeline_cache.queue_render_pipeline(RenderPipelineDescriptor {
            label: Some(format!("swtor_ssao_{entry}").into()),
            layout: vec![layout.clone()],
            vertex: fullscreen_shader.to_vertex_state(),
            fragment: Some(FragmentState {
                shader: shader.clone(),
                entry_point: Some(entry.into()),
                targets: vec![Some(ColorTargetState {
                    format: TextureFormat::R8Unorm,
                    blend: None,
                    write_mask: ColorWrites::ALL,
                })],
                ..default()
            }),
            ..default()
        })
    };
    let pipelines = SsaoPipelines {
        occlusion: pipeline("occlusion", &depth_layout),
        blur_x: pipeline("blur_x", &source_layout),
        blur_y: pipeline("blur_y", &source_layout),
        resolve: pipeline("resolve", &source_layout),
        depth_layout,
        source_layout,
        sampler: linear,
    };
    commands.insert_resource(pipelines);
    // A carrier belongs to the graphics device that made it.
    commands.insert_resource(Carrier::default());
}

/// The bind groups of the last frame and what they were made from.
struct SsaoBindGroups {
    key: (BufferId, TextureViewId, TextureViewId, TextureViewId),
    depth: BindGroup,
    from_a: BindGroup,
    from_b: BindGroup,
}

/// The passes that read a picture have no uniform to offset.
const NO_OFFSETS: &[u32] = &[];

/// Draws one fullscreen triangle into `target`, which starts out white.
fn draw_pass(
    ctx: &mut RenderContext,
    label: &'static str,
    target: &TextureView,
    draw: Option<(&RenderPipeline, &BindGroup, &[u32])>,
    viewport: Option<Vec4>,
) {
    let mut pass = ctx
        .command_encoder()
        .begin_render_pass(&RenderPassDescriptor {
            label: Some(label),
            color_attachments: &[Some(RenderPassColorAttachment {
                view: target,
                depth_slice: None,
                resolve_target: None,
                ops: Operations {
                    load: LoadOp::Clear(LinearRgba::WHITE.into()),
                    store: StoreOp::Store,
                },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
    let Some((pipeline, bind_group, offsets)) = draw else {
        return;
    };
    if let Some(v) = viewport {
        pass.set_viewport(v.x, v.y, v.z, v.w, 0.0, 1.0);
    }
    pass.set_pipeline(pipeline);
    pass.set_bind_group(0, bind_group, offsets);
    pass.draw(0..3, 0..1);
}

/// Makes the occlusion picture of the view. While the shaders are still being
/// built the picture is white, which means no occlusion.
#[allow(clippy::type_complexity)]
fn draw_ssao(
    view: ViewQuery<
        (
            &SsaoTargets,
            &ExtractedCamera,
            &ViewUniformOffset,
            Option<&ViewPrepassTextures>,
            Option<&MainPassResolutionOverride>,
        ),
        With<SsaoView>,
    >,
    pipelines: Res<SsaoPipelines>,
    pipeline_cache: Res<PipelineCache>,
    view_uniforms: Res<ViewUniforms>,
    mut ctx: RenderContext,
    mut cached: Local<Option<SsaoBindGroups>>,
) {
    let (targets, camera, view_offset, prepass, resolution) = view.into_inner();
    let ready = (
        pipeline_cache.get_render_pipeline(pipelines.occlusion),
        pipeline_cache.get_render_pipeline(pipelines.blur_x),
        pipeline_cache.get_render_pipeline(pipelines.blur_y),
        pipeline_cache.get_render_pipeline(pipelines.resolve),
    );
    let (
        (Some(occlusion), Some(blur_x), Some(blur_y), Some(resolve)),
        Some(depth),
        Some(view_buffer),
        Some(view_binding),
        Some(size),
    ) = (
        ready,
        prepass.and_then(ViewPrepassTextures::depth_view),
        view_uniforms.uniforms.buffer(),
        view_uniforms.uniforms.binding(),
        camera.physical_viewport_size,
    )
    else {
        draw_pass(
            &mut ctx,
            "swtor_ssao_white",
            &targets.full.default_view,
            None,
            None,
        );
        return;
    };

    let (a, b) = (&targets.a.default_view, &targets.b.default_view);
    let key = (view_buffer.id(), depth.id(), a.id(), b.id());
    if cached.as_ref().is_none_or(|c| c.key != key) {
        let device = ctx.render_device();
        let source_layout = pipeline_cache.get_bind_group_layout(&pipelines.source_layout);
        let from = |picture: &TextureView| {
            device.create_bind_group(
                "swtor_ssao_source",
                &source_layout,
                &BindGroupEntries::with_indices(((2, picture), (3, &pipelines.sampler))),
            )
        };
        *cached = Some(SsaoBindGroups {
            key,
            depth: device.create_bind_group(
                "swtor_ssao_depth",
                &pipeline_cache.get_bind_group_layout(&pipelines.depth_layout),
                &BindGroupEntries::with_indices(((0, depth), (1, view_binding))),
            ),
            from_a: from(a),
            from_b: from(b),
        });
    }
    let Some(groups) = cached.as_ref() else {
        return;
    };

    let origin = camera
        .viewport
        .as_ref()
        .map_or(UVec2::ZERO, |v| v.physical_position);
    let drawn = resolution.map_or(size, |r| r.0);
    let area = origin
        .as_vec2()
        .extend(drawn.x as f32)
        .extend(drawn.y as f32);
    let offsets = [view_offset.offset];
    draw_pass(
        &mut ctx,
        "swtor_ssao_occlusion",
        a,
        Some((occlusion, &groups.depth, &offsets[..])),
        None,
    );
    draw_pass(
        &mut ctx,
        "swtor_ssao_blur_x",
        b,
        Some((blur_x, &groups.from_a, NO_OFFSETS)),
        None,
    );
    draw_pass(
        &mut ctx,
        "swtor_ssao_blur_y",
        a,
        Some((blur_y, &groups.from_b, NO_OFFSETS)),
        None,
    );
    draw_pass(
        &mut ctx,
        "swtor_ssao_resolve",
        &targets.full.default_view,
        Some((resolve, &groups.from_a, NO_OFFSETS)),
        Some(area),
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_occlusion_picture_is_half_size_and_grows_slower_in_large_windows() {
        let size = |x, y| occlusion_size(UVec2::new(x, y));
        assert_eq!(size(1280, 720), UVec2::new(640, 360));
        assert_eq!(size(1920, 1080), UVec2::new(960, 540));
        assert_eq!(size(2560, 1440), UVec2::new(1120, 630));
        assert_eq!(size(3840, 2160), UVec2::new(1440, 810));
        // One side beyond the limit is enough.
        assert_eq!(size(1600, 1200), UVec2::new(880, 570));
        assert_eq!(size(1, 1), UVec2::ONE);
    }
}
