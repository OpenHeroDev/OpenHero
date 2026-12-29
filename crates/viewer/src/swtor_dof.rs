//! The game's depth of field for conversations and the character screens.
//!
//! A camera with [`SwtorDepthOfField`] and a depth prepass gets two to four
//! fullscreen passes after the anti-aliasing and before the bloom. The first
//! makes a picture of half the size, and the next two make smaller and softer
//! ones from it. The last pass mixes the sharp picture and the blurred ones by
//! how far each pixel is out of focus. A smaller picture is left out while the
//! strongest blur is too weak for the last pass to read it (`level_shares`).
//! The shader says what each pass costs and where it goes beyond the game.
//!
//! The passes run after the upscaler, so the picture has the full size while
//! the depth has the size of the main pass. The shader maps one to the other.
//! A camera without the component has no passes, no textures and no uniform.

use bevy::anti_alias::contrast_adaptive_sharpening::cas;
use bevy::asset::{embedded_asset, load_embedded_asset};
use bevy::core_pipeline::FullscreenShader;
use bevy::core_pipeline::prepass::{DepthPrepass, ViewPrepassTextures};
use bevy::core_pipeline::schedule::{Core3d, Core3dSystems};
use bevy::core_pipeline::tonemapping::tonemapping;
use bevy::image::ToExtents;
use bevy::prelude::*;
use bevy::render::camera::ExtractedCamera;
use bevy::render::render_resource::binding_types::{
    sampler, texture_2d, texture_depth_2d, uniform_buffer,
};
use bevy::render::render_resource::{
    AddressMode, BindGroup, BindGroupEntries, BindGroupLayoutDescriptor, BindGroupLayoutEntries,
    BufferId, CachedRenderPipelineId, ColorTargetState, ColorWrites, DynamicUniformBuffer,
    FilterMode, FragmentState, LoadOp, Operations, PipelineCache, RenderPassColorAttachment,
    RenderPassDescriptor, RenderPipeline, RenderPipelineDescriptor, Sampler, SamplerBindingType,
    SamplerDescriptor, ShaderStages, ShaderType, SpecializedRenderPipeline,
    SpecializedRenderPipelines, StoreOp, TextureDescriptor, TextureDimension, TextureFormat,
    TextureSampleType, TextureUsages, TextureView, TextureViewId,
};
use bevy::render::renderer::{RenderContext, RenderDevice, RenderQueue, ViewQuery};
use bevy::render::sync_world::RenderEntity;
use bevy::render::texture::{CachedTexture, TextureCache};
use bevy::render::view::{ExtractedView, ViewTarget, ViewUniform, ViewUniformOffset, ViewUniforms};
use bevy::render::{Extract, ExtractSchedule, Render, RenderApp, RenderStartup, RenderSystems};
use bevy::shader::Shader;
use swtor_prep::camera::Focus;

/// Blurs what this 3D camera sees outside its focus. It needs a
/// `DepthPrepass` and `Msaa::Off`, and does nothing without them.
#[derive(Component, Clone, Copy, Debug, PartialEq)]
pub struct SwtorDepthOfField(pub Focus);

/// The shortest range the shader divides by, in units of ten metres. The
/// game divides by a range of 0, which blurs everything on that side of the
/// focus fully. This range does the same from a tenth of a millimetre on.
const SHORTEST_RANGE: f32 = 1e-5;

/// The numbers the shader reads: the sharp depth, 1 / the range beyond it,
/// 1 / the range in front of it, and the strongest blur.
fn shader_ranges(focus: &Focus) -> Vec4 {
    Vec4::new(
        focus.depth,
        1.0 / focus.far.max(SHORTEST_RANGE),
        1.0 / focus.near.max(SHORTEST_RANGE),
        focus.blur,
    )
}

/// The sizes of the three blurred pictures for a picture of `full` pixels, the
/// largest first. The first is half the size. The heights of the other two are
/// the game's, and they grow much slower than the window. The game makes them
/// at most twice as wide as they are high, which stretches the blur sideways
/// in a wider window, so they keep the window's shape here.
pub fn level_sizes(full: UVec2) -> [UVec2; 3] {
    let full = full.max(UVec2::ONE);
    let aspect = full.x as f32 / full.y as f32;
    let size = |height: u32| UVec2::new((height as f32 * aspect) as u32, height).max(UVec2::ONE);
    [
        (full + 1) / 2,
        size((full.y / 4 + 256) / 2),
        size((full.y / 7 + 128) / 2),
    ]
}

/// The amount of blur that shows the half-size picture alone.
const HALF_ALONE: f32 = 0.25;
/// The amount of blur that shows the first of the smaller pictures alone.
const FIRST_ALONE: f32 = 0.5;

/// How much of the sharp picture and of each blurred one a pixel shows that is
/// out of focus by `amount`. The shader's last pass does the same sum. It also
/// keeps the edge of a sharp thing in front of a blurred background sharper.
fn level_shares(amount: f32) -> [f32; 4] {
    if amount <= HALF_ALONE {
        let share = (amount / HALF_ALONE).max(0.0);
        [1.0 - share, share, 0.0, 0.0]
    } else if amount <= FIRST_ALONE {
        let share = (amount - HALF_ALONE) / (FIRST_ALONE - HALF_ALONE);
        [0.0, 1.0 - share, share, 0.0]
    } else {
        let share = ((amount - FIRST_ALONE) / (1.0 - FIRST_ALONE)).min(1.0);
        [0.0, 0.0, 1.0 - share, share]
    }
}

/// Whether the two smaller pictures are read while `blur` is the strongest
/// blur. The second is made from the first, so it never comes alone.
fn smaller_levels(blur: f32) -> [bool; 2] {
    let [_, _, first, second] = level_shares(blur);
    [first > 0.0 || second > 0.0, second > 0.0]
}

/// Registers the depth of field passes.
pub struct SwtorDofPlugin;

impl Plugin for SwtorDofPlugin {
    fn build(&self, app: &mut App) {
        embedded_asset!(app, "swtor_dof.wgsl");
        let Some(render_app) = app.get_sub_app_mut(RenderApp) else {
            return;
        };
        render_app
            .init_resource::<DofUniforms>()
            .init_resource::<SpecializedRenderPipelines<DofPipeline>>()
            .add_systems(RenderStartup, init_dof_pipeline)
            .add_systems(ExtractSchedule, extract_dof)
            .add_systems(
                Render,
                (
                    prepare_dof_pipelines.in_set(RenderSystems::Prepare),
                    (prepare_dof_uniforms, prepare_dof_levels)
                        .in_set(RenderSystems::PrepareResources),
                )
                    .run_if(any_with_component::<SwtorDepthOfField>),
            )
            .add_systems(
                Core3d,
                draw_dof
                    .in_set(Core3dSystems::PostProcess)
                    .after(tonemapping)
                    .after(cas),
            );
    }
}

#[derive(Clone, Copy, ShaderType)]
struct DofUniform {
    ranges: Vec4,
}

#[derive(Resource, Default)]
struct DofUniforms(DynamicUniformBuffer<DofUniform>);

/// Where the view's numbers lie in [`DofUniforms`].
#[derive(Component)]
struct DofOffset(u32);

/// The three blurred pictures of a view, the largest first.
#[derive(Component)]
struct DofLevels([CachedTexture; 3]);

#[derive(Component)]
struct ViewDofPipelines {
    half_level: CachedRenderPipelineId,
    first_level: CachedRenderPipelineId,
    second_level: CachedRenderPipelineId,
    composite: CachedRenderPipelineId,
}

/// Copies the component to the render world, and takes it off again with
/// everything that belongs to it.
#[allow(clippy::type_complexity)]
fn extract_dof(
    mut commands: Commands,
    cameras: Extract<
        Query<
            (
                RenderEntity,
                &Camera,
                &Msaa,
                Has<DepthPrepass>,
                Option<&SwtorDepthOfField>,
            ),
            With<Camera3d>,
        >,
    >,
    marked: Query<(), With<SwtorDepthOfField>>,
) {
    for (entity, camera, msaa, depth, focus) in &cameras {
        let drawn = |size: Option<UVec2>| size.is_some_and(|s| s.x > 0 && s.y > 0);
        let focus = focus.filter(|_| {
            camera.is_active
                && *msaa == Msaa::Off
                && depth
                && drawn(camera.physical_viewport_size())
        });
        if focus.is_none() && !marked.contains(entity) {
            continue;
        }
        let Ok(mut render) = commands.get_entity(entity) else {
            continue;
        };
        match focus {
            Some(focus) => {
                render.insert(*focus);
            }
            None => {
                render.remove::<(SwtorDepthOfField, DofOffset, DofLevels, ViewDofPipelines)>();
            }
        }
    }
}

fn prepare_dof_uniforms(
    mut commands: Commands,
    device: Res<RenderDevice>,
    queue: Res<RenderQueue>,
    mut uniforms: ResMut<DofUniforms>,
    views: Query<(Entity, &SwtorDepthOfField)>,
) {
    uniforms.0.clear();
    for (entity, focus) in &views {
        let offset = uniforms.0.push(&DofUniform {
            ranges: shader_ranges(&focus.0),
        });
        commands.entity(entity).insert(DofOffset(offset));
    }
    uniforms.0.write_buffer(&device, &queue);
}

/// The format of the blurred pictures. It holds bright values above 1 and,
/// in its alpha, the weight each colour is multiplied by.
const LEVEL_FORMAT: TextureFormat = TextureFormat::Rgba16Float;

fn prepare_dof_levels(
    mut commands: Commands,
    mut cache: ResMut<TextureCache>,
    device: Res<RenderDevice>,
    views: Query<(Entity, &ExtractedCamera), With<SwtorDepthOfField>>,
) {
    for (entity, camera) in &views {
        let Some(full) = camera.physical_viewport_size else {
            continue;
        };
        let [half, first, second] = level_sizes(full);
        let mut picture = |label, size: UVec2| {
            cache.get(
                &device,
                TextureDescriptor {
                    label: Some(label),
                    size: size.to_extents(),
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: TextureDimension::D2,
                    format: LEVEL_FORMAT,
                    usage: TextureUsages::RENDER_ATTACHMENT | TextureUsages::TEXTURE_BINDING,
                    view_formats: &[],
                },
            )
        };
        let levels = DofLevels([
            picture("swtor_dof_level_half", half),
            picture("swtor_dof_level_1", first),
            picture("swtor_dof_level_2", second),
        ]);
        commands.entity(entity).insert(levels);
    }
}

#[derive(Resource)]
struct DofPipeline {
    half_layout: BindGroupLayoutDescriptor,
    /// For both smaller levels, which read nothing but the level before them.
    level_layout: BindGroupLayoutDescriptor,
    composite_layout: BindGroupLayoutDescriptor,
    sampler: Sampler,
    fullscreen_shader: FullscreenShader,
    shader: Handle<Shader>,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum DofPass {
    HalfLevel,
    FirstLevel,
    SecondLevel,
    Composite(TextureFormat),
}

impl SpecializedRenderPipeline for DofPipeline {
    type Key = DofPass;

    fn specialize(&self, pass: Self::Key) -> RenderPipelineDescriptor {
        let (entry, layout, format) = match pass {
            DofPass::HalfLevel => ("half_level", &self.half_layout, LEVEL_FORMAT),
            DofPass::FirstLevel => ("first_level", &self.level_layout, LEVEL_FORMAT),
            DofPass::SecondLevel => ("second_level", &self.level_layout, LEVEL_FORMAT),
            DofPass::Composite(format) => ("composite", &self.composite_layout, format),
        };
        RenderPipelineDescriptor {
            label: Some(format!("swtor_dof_{entry}").into()),
            layout: vec![layout.clone()],
            vertex: self.fullscreen_shader.to_vertex_state(),
            fragment: Some(FragmentState {
                shader: self.shader.clone(),
                entry_point: Some(entry.into()),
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

fn init_dof_pipeline(
    mut commands: Commands,
    device: Res<RenderDevice>,
    fullscreen_shader: Res<FullscreenShader>,
    asset_server: Res<AssetServer>,
) {
    let picture = || texture_2d(TextureSampleType::Float { filterable: true });
    let half_layout = BindGroupLayoutDescriptor::new(
        "swtor_dof_half_layout",
        &BindGroupLayoutEntries::with_indices(
            ShaderStages::FRAGMENT,
            (
                (0, texture_depth_2d()),
                (1, uniform_buffer::<ViewUniform>(true)),
                (2, uniform_buffer::<DofUniform>(true)),
                (3, sampler(SamplerBindingType::Filtering)),
                (4, picture()),
            ),
        ),
    );
    let level_layout = BindGroupLayoutDescriptor::new(
        "swtor_dof_level_layout",
        &BindGroupLayoutEntries::with_indices(
            ShaderStages::FRAGMENT,
            ((3, sampler(SamplerBindingType::Filtering)), (4, picture())),
        ),
    );
    let composite_layout = BindGroupLayoutDescriptor::new(
        "swtor_dof_composite_layout",
        &BindGroupLayoutEntries::with_indices(
            ShaderStages::FRAGMENT,
            (
                (0, texture_depth_2d()),
                (1, uniform_buffer::<ViewUniform>(true)),
                (2, uniform_buffer::<DofUniform>(true)),
                (3, sampler(SamplerBindingType::Filtering)),
                (4, picture()),
                (5, picture()),
                (6, picture()),
                (7, picture()),
            ),
        ),
    );
    let sampler = device.create_sampler(&SamplerDescriptor {
        label: Some("swtor_dof_sampler"),
        address_mode_u: AddressMode::ClampToEdge,
        address_mode_v: AddressMode::ClampToEdge,
        mag_filter: FilterMode::Linear,
        min_filter: FilterMode::Linear,
        ..default()
    });
    commands.insert_resource(DofPipeline {
        half_layout,
        level_layout,
        composite_layout,
        sampler,
        fullscreen_shader: fullscreen_shader.clone(),
        shader: load_embedded_asset!(asset_server.as_ref(), "swtor_dof.wgsl"),
    });
}

fn prepare_dof_pipelines(
    mut commands: Commands,
    pipeline_cache: Res<PipelineCache>,
    pipeline: Res<DofPipeline>,
    mut pipelines: ResMut<SpecializedRenderPipelines<DofPipeline>>,
    views: Query<(Entity, &ExtractedView), With<SwtorDepthOfField>>,
) {
    for (entity, view) in &views {
        let mut pass = |key| pipelines.specialize(&pipeline_cache, &pipeline, key);
        let ids = ViewDofPipelines {
            half_level: pass(DofPass::HalfLevel),
            first_level: pass(DofPass::FirstLevel),
            second_level: pass(DofPass::SecondLevel),
            composite: pass(DofPass::Composite(view.target_format)),
        };
        commands.entity(entity).insert(ids);
    }
}

/// What the bind groups of a frame were made from: both uniform buffers, the
/// depth, the sharp picture and the three blurred ones.
type DofKey = (
    BufferId,
    BufferId,
    TextureViewId,
    TextureViewId,
    TextureViewId,
    TextureViewId,
    TextureViewId,
);

struct DofBindGroups {
    key: DofKey,
    half_level: BindGroup,
    first_level: BindGroup,
    second_level: BindGroup,
    composite: BindGroup,
}

/// Draws one fullscreen triangle into `target`.
fn draw_pass(
    ctx: &mut RenderContext,
    label: &'static str,
    target: &TextureView,
    pipeline: &RenderPipeline,
    bind_group: &BindGroup,
    offsets: &[u32],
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
                    load: LoadOp::Clear(Default::default()),
                    store: StoreOp::Store,
                },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
    pass.set_pipeline(pipeline);
    pass.set_bind_group(0, bind_group, offsets);
    pass.draw(0..3, 0..1);
}

/// Draws the depth of field of the view. While a shader is still being built
/// or the depth is missing, the picture stays as it is.
#[allow(clippy::type_complexity, clippy::too_many_arguments)]
fn draw_dof(
    view: ViewQuery<(
        &ViewTarget,
        &SwtorDepthOfField,
        &DofLevels,
        &DofOffset,
        &ViewDofPipelines,
        &ViewUniformOffset,
        Option<&ViewPrepassTextures>,
    )>,
    pipeline: Res<DofPipeline>,
    pipeline_cache: Res<PipelineCache>,
    view_uniforms: Res<ViewUniforms>,
    uniforms: Res<DofUniforms>,
    mut ctx: RenderContext,
    // The main pass swaps between two pictures, so the last two sets of bind
    // groups are kept.
    mut cached: Local<[Option<DofBindGroups>; 2]>,
    mut oldest: Local<usize>,
) {
    let (target, focus, levels, offset, ids, view_offset, prepass) = view.into_inner();
    let (
        (Some(half_level), Some(first_level), Some(second_level), Some(composite)),
        Some(depth),
        (Some(view_buffer), Some(view_binding)),
        (Some(dof_buffer), Some(dof_binding)),
    ) = (
        (
            pipeline_cache.get_render_pipeline(ids.half_level),
            pipeline_cache.get_render_pipeline(ids.first_level),
            pipeline_cache.get_render_pipeline(ids.second_level),
            pipeline_cache.get_render_pipeline(ids.composite),
        ),
        prepass.and_then(ViewPrepassTextures::depth_view),
        (
            view_uniforms.uniforms.buffer(),
            view_uniforms.uniforms.binding(),
        ),
        (uniforms.0.buffer(), uniforms.0.binding()),
    )
    else {
        return;
    };

    let [half, first, second] = levels.0.each_ref().map(|level| &level.default_view);
    let post = target.post_process_write();
    let key: DofKey = (
        view_buffer.id(),
        dof_buffer.id(),
        depth.id(),
        post.source.id(),
        half.id(),
        first.id(),
        second.id(),
    );
    let slot = match cached
        .iter()
        .position(|c| c.as_ref().is_some_and(|c| c.key == key))
    {
        Some(slot) => slot,
        None => {
            let slot = *oldest;
            *oldest = 1 - slot;
            let device = ctx.render_device();
            cached[slot] = Some(DofBindGroups {
                key,
                half_level: device.create_bind_group(
                    "swtor_dof_half",
                    &pipeline_cache.get_bind_group_layout(&pipeline.half_layout),
                    &BindGroupEntries::with_indices((
                        (0, depth),
                        (1, view_binding.clone()),
                        (2, dof_binding.clone()),
                        (3, &pipeline.sampler),
                        (4, post.source),
                    )),
                ),
                first_level: device.create_bind_group(
                    "swtor_dof_first",
                    &pipeline_cache.get_bind_group_layout(&pipeline.level_layout),
                    &BindGroupEntries::with_indices(((3, &pipeline.sampler), (4, half))),
                ),
                second_level: device.create_bind_group(
                    "swtor_dof_second",
                    &pipeline_cache.get_bind_group_layout(&pipeline.level_layout),
                    &BindGroupEntries::with_indices(((3, &pipeline.sampler), (4, first))),
                ),
                composite: device.create_bind_group(
                    "swtor_dof_composite",
                    &pipeline_cache.get_bind_group_layout(&pipeline.composite_layout),
                    &BindGroupEntries::with_indices((
                        (0, depth),
                        (1, view_binding),
                        (2, dof_binding),
                        (3, &pipeline.sampler),
                        (4, post.source),
                        (5, half),
                        (6, first),
                        (7, second),
                    )),
                ),
            });
            slot
        }
    };
    let Some(groups) = cached[slot].as_ref() else {
        return;
    };

    let offsets = [view_offset.offset, offset.0];
    draw_pass(
        &mut ctx,
        "swtor_dof_level_half",
        half,
        half_level,
        &groups.half_level,
        &offsets,
    );
    let [draw_first, draw_second] = smaller_levels(focus.0.blur);
    if draw_first {
        draw_pass(
            &mut ctx,
            "swtor_dof_level_1",
            first,
            first_level,
            &groups.first_level,
            &[],
        );
    }
    if draw_second {
        draw_pass(
            &mut ctx,
            "swtor_dof_level_2",
            second,
            second_level,
            &groups.second_level,
            &[],
        );
    }
    draw_pass(
        &mut ctx,
        "swtor_dof_composite",
        post.destination,
        composite,
        &groups.composite,
        &offsets,
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_blurred_pictures_are_half_size_and_the_games_two_sizes() {
        assert_eq!(
            level_sizes(UVec2::new(1920, 1080)),
            [
                UVec2::new(960, 540),
                UVec2::new(467, 263),
                UVec2::new(250, 141)
            ]
        );
        // An odd size is rounded up, so the last pixels are covered.
        assert_eq!(level_sizes(UVec2::new(1367, 769))[0], UVec2::new(684, 385));
        // In a very wide window the pixels of the small pictures stay square.
        let [_, first, second] = level_sizes(UVec2::new(5120, 1440));
        assert_eq!(first, UVec2::new(1095, 308));
        assert_eq!(second, UVec2::new(590, 166));
        for level in level_sizes(UVec2::ZERO) {
            assert!(level.min_element() >= 1);
        }
    }

    #[test]
    fn the_blend_has_no_jump_and_always_adds_up() {
        for at in [0.0, HALF_ALONE, FIRST_ALONE, 1.0] {
            let (below, above) = (level_shares(at - 1e-4), level_shares(at + 1e-4));
            for (a, b) in below.into_iter().zip(above) {
                assert!((a - b).abs() < 2e-3, "at {at}: {below:?} and {above:?}");
            }
        }
        for i in 0..=100 {
            let shares = level_shares(i as f32 / 100.0);
            assert!((shares.iter().sum::<f32>() - 1.0).abs() < 1e-5);
            assert!(shares.iter().all(|s| (0.0..=1.0).contains(s)));
        }
        assert_eq!(level_shares(0.0), [1.0, 0.0, 0.0, 0.0]);
        assert_eq!(level_shares(HALF_ALONE), [0.0, 1.0, 0.0, 0.0]);
        assert_eq!(level_shares(FIRST_ALONE), [0.0, 0.0, 1.0, 0.0]);
    }

    #[test]
    fn a_level_is_drawn_whenever_the_blend_can_read_it() {
        assert_eq!(smaller_levels(Focus::BLUR_MIN), [false, false]);
        assert_eq!(smaller_levels(HALF_ALONE), [false, false]);
        assert_eq!(smaller_levels(0.35), [true, false]);
        assert_eq!(smaller_levels(FIRST_ALONE), [true, false]);
        assert_eq!(smaller_levels(Focus::BLUR_MAX), [true, true]);
        for strongest in 0..=100 {
            let [first, second] = smaller_levels(strongest as f32 / 100.0);
            for amount in 0..=strongest {
                let shares = level_shares(amount as f32 / 100.0);
                assert!(first || shares[2] == 0.0);
                assert!(second || shares[3] == 0.0);
            }
        }
    }

    #[test]
    fn the_shader_blends_at_the_same_amounts() {
        let shader = include_str!("swtor_dof.wgsl");
        for line in [
            format!("const HALF_ALONE: f32 = {HALF_ALONE};"),
            format!("const FIRST_ALONE: f32 = {FIRST_ALONE};"),
        ] {
            assert!(shader.contains(&line), "{line}");
        }
    }

    #[test]
    fn the_shader_gets_the_ranges_as_finite_shares() {
        let ranges = shader_ranges(&Focus::new(0.5, 2.0, 0.2, 0.35));
        assert_eq!(ranges, Vec4::new(0.2, 0.5, 2.0, 0.35));
        assert!(shader_ranges(&Focus::new(0.0, 0.0, 0.0, 0.0)).is_finite());
    }
}
