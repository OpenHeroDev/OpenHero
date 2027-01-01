//! SWTOR 3-tier `BloomBlurPass` + `BloomComposite` + `ColorCube` 3D LUT + LMS
//! Daltonization merged post-processing pass.
//!
//! Replaces Bevy's default HDR `Bloom` and the standalone `ColorCube` pass with
//! a single `Core3d` pipeline:
//! - Tier 1 (1/4 res): Karis-averaged extract of each pixel's bloom amount
//! - Tier 2 (1/8 res): the game's 7-tap blur of tier 1
//! - Tier 3 (1/16 res): the game's 7-tap blur of tier 2
//! - Spread: the game's 7 taps over tier 2 and its 12 wide taps over tier 3.
//!   The game takes these taps for every pixel of the screen. Their offsets are
//!   whole texels of tier 2, so taking them at 1/8 res gives the same picture
//!   for less work.
//! - Composite: full-res combine of the scene and the tiers, merged with 3D
//!   `ColorCube` LUT grading and LMS Daltonization.

use std::collections::HashMap;

use bevy::asset::{embedded_asset, load_embedded_asset};
use bevy::core_pipeline::FullscreenShader;
use bevy::core_pipeline::schedule::{Core3d, Core3dSystems};
use bevy::prelude::*;
use bevy::render::extract_component::{ExtractComponent, ExtractComponentPlugin};
use bevy::render::render_asset::RenderAssets;
use bevy::render::render_resource::binding_types::{
    sampler, texture_2d, texture_3d, uniform_buffer,
};
use bevy::render::render_resource::{
    AddressMode, BindGroup, BindGroupEntries, BindGroupLayoutDescriptor, BindGroupLayoutEntries,
    BufferId, CachedRenderPipelineId, ColorTargetState, ColorWrites, DynamicUniformBuffer,
    Extent3d, FilterMode, FragmentState, LoadOp, Operations, PipelineCache,
    RenderPassColorAttachment, RenderPassDescriptor, RenderPipelineDescriptor, Sampler,
    SamplerBindingType, SamplerDescriptor, ShaderStages, ShaderType, SpecializedRenderPipeline,
    SpecializedRenderPipelines, StoreOp, TextureDataOrder, TextureDescriptor, TextureDimension,
    TextureFormat, TextureSampleType, TextureUsages, TextureView, TextureViewDescriptor,
    TextureViewId,
};
use bevy::render::renderer::{RenderContext, RenderDevice, RenderQueue, ViewQuery};
use bevy::render::texture::{GpuImage, TextureCache};
use bevy::render::view::{ExtractedView, ViewTarget};
use bevy::render::{Render, RenderApp, RenderStartup, RenderSystems};
use bevy::shader::Shader;
use bevy::ui_render::render_pass::ui_pass;

use crate::colorcube::{
    ColorCube, ColorCubeParams, ColorCubePass, identity_cube, lut_trace, no_grade,
};

/// Per-camera SWTOR 3-tier bloom settings, updated smoothly per room by
/// `viewer_lighting::update_room_lighting`.
#[derive(Component, Clone, Copy, Debug, ExtractComponent)]
pub struct SwtorBloomParams {
    /// The room's `bloom_intensity` (0 disables the pass). The composite
    /// multiplies it by [`TIER_WEIGHTS`].
    pub intensity: f32,
    /// How much of the colour above 1 blooms. The game has no such colour.
    pub hdr_share: f32,
}

/// The game's weights of the three bloom tiers, from the finest to the
/// coarsest.
pub const TIER_WEIGHTS: [f32; 3] = [0.2, 0.6, 0.7];

/// Colour above 1 used to be composited with tier weights of 0.4, 0.7 and 1.0
/// times the `bloom` tuning value. Their sum is 1.4 times that of
/// [`TIER_WEIGHTS`], and this factor keeps such colour as bright as it was.
const HDR_SHARE_PER_TUNED_BLOOM: f32 = 1.4;

impl SwtorBloomParams {
    /// The bloom of a room with this `bloom_intensity`. `scale` is the user's
    /// own multiplier. `tuned` is the tuning file's `bloom`, which sets how
    /// much colour above 1 blooms and turns the bloom off at 0. `tuned_max` is
    /// its `bloom_max`, which caps the room's intensity at
    /// `tuned_max / tuned`.
    pub fn for_room(bloom_intensity: f32, scale: f32, tuned: f32, tuned_max: f32) -> Self {
        if tuned <= 0.0 {
            return Self {
                intensity: 0.0,
                hdr_share: 0.0,
            };
        }
        Self {
            intensity: (bloom_intensity * scale).clamp(0.0, (tuned_max / tuned).max(0.0)),
            hdr_share: tuned * HDR_SHARE_PER_TUNED_BLOOM,
        }
    }
}

impl Default for SwtorBloomParams {
    fn default() -> Self {
        Self {
            intensity: 1.0,
            hdr_share: 0.196,
        }
    }
}

#[derive(Clone, Copy, Default, ShaderType)]
struct BloomPassUniform {
    step_and_strength: Vec4,
    layer_weights: Vec4,
    grade_params: Vec4,
    colorblind_mode: u32,
    _pad0: u32,
    _pad1: u32,
    _pad2: u32,
}

/// The Graphics page's post-processing switches, copied to the render world
/// every frame.
#[derive(
    Resource, Clone, Copy, Debug, PartialEq, bevy::render::extract_resource::ExtractResource,
)]
pub struct PostProcessSettings {
    /// When false, the bloom tiers are skipped on every camera.
    pub bloom: bool,
    /// Picture gamma (1.0 leaves the picture unchanged). It is applied only
    /// on cameras that carry [`SwtorBloomParams`], which is the main camera.
    pub gamma: f32,
}

impl Default for PostProcessSettings {
    fn default() -> Self {
        Self {
            bloom: true,
            gamma: 1.0,
        }
    }
}

/// Registers the merged 3-tier SWTOR bloom + ColorCube post-processing pass.
pub struct SwtorBloomPlugin;

impl Plugin for SwtorBloomPlugin {
    fn build(&self, app: &mut App) {
        embedded_asset!(app, "swtor_bloom.wgsl");
        app.init_resource::<PostProcessSettings>().add_plugins((
            ExtractComponentPlugin::<SwtorBloomParams>::default(),
            bevy::render::extract_resource::ExtractResourcePlugin::<PostProcessSettings>::default(),
        ));
        let Some(render_app) = app.get_sub_app_mut(RenderApp) else {
            return;
        };
        render_app
            .init_resource::<SpecializedRenderPipelines<SwtorBloomPipeline>>()
            .add_systems(RenderStartup, init_swtor_bloom_pipeline)
            .add_systems(
                Render,
                prepare_swtor_bloom_pipelines.in_set(RenderSystems::Prepare),
            )
            .add_systems(
                Core3d,
                apply_swtor_bloom
                    .in_set(ColorCubePass)
                    .after(Core3dSystems::PostProcess)
                    .before(ui_pass),
            );
    }
}

#[derive(Resource)]
struct SwtorBloomPipeline {
    single_layout: BindGroupLayoutDescriptor,
    composite_layout: BindGroupLayoutDescriptor,
    sampler: Sampler,
    lut_sampler: Sampler,
    identity_lut_view: TextureView,
    fullscreen_shader: FullscreenShader,
    shader: Handle<Shader>,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum BloomPassKind {
    Extract,
    Blur,
    Spread,
    Composite,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct SwtorBloomPipelineKey {
    kind: BloomPassKind,
    target_format: TextureFormat,
}

impl SpecializedRenderPipeline for SwtorBloomPipeline {
    type Key = SwtorBloomPipelineKey;

    fn specialize(&self, key: Self::Key) -> RenderPipelineDescriptor {
        let (label, entry_point, layout) = match key.kind {
            BloomPassKind::Extract => (
                "swtor_bloom_extract_pipeline",
                "fs_extract",
                self.single_layout.clone(),
            ),
            BloomPassKind::Blur => (
                "swtor_bloom_blur_pipeline",
                "fs_blur",
                self.single_layout.clone(),
            ),
            BloomPassKind::Spread => (
                "swtor_bloom_spread_pipeline",
                "fs_spread",
                self.single_layout.clone(),
            ),
            BloomPassKind::Composite => (
                "swtor_bloom_composite_pipeline",
                "fs_composite",
                self.composite_layout.clone(),
            ),
        };
        RenderPipelineDescriptor {
            label: Some(label.into()),
            layout: vec![layout],
            vertex: self.fullscreen_shader.to_vertex_state(),
            fragment: Some(FragmentState {
                shader: self.shader.clone(),
                entry_point: Some(entry_point.into()),
                targets: vec![Some(ColorTargetState {
                    format: key.target_format,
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
struct ViewSwtorBloomPipelines {
    extract: CachedRenderPipelineId,
    blur: CachedRenderPipelineId,
    spread: CachedRenderPipelineId,
    composite: CachedRenderPipelineId,
}

fn init_swtor_bloom_pipeline(
    mut commands: Commands,
    render_device: Res<RenderDevice>,
    render_queue: Res<RenderQueue>,
    fullscreen_shader: Res<FullscreenShader>,
    asset_server: Res<AssetServer>,
) {
    let single_layout = BindGroupLayoutDescriptor::new(
        "swtor_bloom_single_layout",
        &BindGroupLayoutEntries::sequential(
            ShaderStages::FRAGMENT,
            (
                texture_2d(TextureSampleType::Float { filterable: true }),
                sampler(SamplerBindingType::Filtering),
                uniform_buffer::<BloomPassUniform>(true),
            ),
        ),
    );
    let composite_layout = BindGroupLayoutDescriptor::new(
        "swtor_bloom_composite_layout",
        &BindGroupLayoutEntries::sequential(
            ShaderStages::FRAGMENT,
            (
                texture_2d(TextureSampleType::Float { filterable: true }),
                sampler(SamplerBindingType::Filtering),
                uniform_buffer::<BloomPassUniform>(true),
                texture_2d(TextureSampleType::Float { filterable: true }),
                texture_2d(TextureSampleType::Float { filterable: true }),
                texture_2d(TextureSampleType::Float { filterable: true }),
                texture_3d(TextureSampleType::Float { filterable: true }),
                texture_3d(TextureSampleType::Float { filterable: true }),
                sampler(SamplerBindingType::Filtering),
            ),
        ),
    );
    let sampler = render_device.create_sampler(&SamplerDescriptor {
        address_mode_u: AddressMode::ClampToEdge,
        address_mode_v: AddressMode::ClampToEdge,
        mag_filter: FilterMode::Linear,
        min_filter: FilterMode::Linear,
        ..default()
    });
    let lut_sampler = render_device.create_sampler(&SamplerDescriptor {
        address_mode_u: AddressMode::ClampToEdge,
        address_mode_v: AddressMode::ClampToEdge,
        address_mode_w: AddressMode::ClampToEdge,
        mag_filter: FilterMode::Linear,
        min_filter: FilterMode::Linear,
        ..default()
    });
    let cube = identity_cube();
    let identity_tex = render_device.create_texture_with_data(
        &render_queue,
        &cube.texture_descriptor,
        TextureDataOrder::default(),
        cube.data.as_deref().unwrap_or(&[]),
    );
    let identity_lut_view = identity_tex.create_view(&TextureViewDescriptor::default());

    commands.insert_resource(SwtorBloomPipeline {
        single_layout,
        composite_layout,
        sampler,
        lut_sampler,
        identity_lut_view,
        fullscreen_shader: fullscreen_shader.clone(),
        shader: load_embedded_asset!(asset_server.as_ref(), "swtor_bloom.wgsl"),
    });
}

fn prepare_swtor_bloom_pipelines(
    mut commands: Commands,
    pipeline_cache: Res<PipelineCache>,
    mut pipelines: ResMut<SpecializedRenderPipelines<SwtorBloomPipeline>>,
    bloom_pipeline: Res<SwtorBloomPipeline>,
    views: Query<
        (
            Entity,
            &ExtractedView,
            Option<&SwtorBloomParams>,
            Option<&ColorCube>,
            Option<&ColorCubeParams>,
        ),
        With<ViewTarget>,
    >,
) {
    let tier_format = TextureFormat::Rgba16Float;
    for (entity, view, params, cube, cube_params) in &views {
        if params.is_none() && cube.is_none() && cube_params.is_none() {
            commands.entity(entity).remove::<ViewSwtorBloomPipelines>();
            continue;
        }
        let extract = pipelines.specialize(
            &pipeline_cache,
            &bloom_pipeline,
            SwtorBloomPipelineKey {
                kind: BloomPassKind::Extract,
                target_format: tier_format,
            },
        );
        let blur = pipelines.specialize(
            &pipeline_cache,
            &bloom_pipeline,
            SwtorBloomPipelineKey {
                kind: BloomPassKind::Blur,
                target_format: tier_format,
            },
        );
        let spread = pipelines.specialize(
            &pipeline_cache,
            &bloom_pipeline,
            SwtorBloomPipelineKey {
                kind: BloomPassKind::Spread,
                target_format: tier_format,
            },
        );
        let composite = pipelines.specialize(
            &pipeline_cache,
            &bloom_pipeline,
            SwtorBloomPipelineKey {
                kind: BloomPassKind::Composite,
                target_format: view.target_format,
            },
        );
        commands.entity(entity).insert(ViewSwtorBloomPipelines {
            extract,
            blur,
            spread,
            composite,
        });
    }
}

fn tier_descriptor(label: &'static str, width: u32, height: u32) -> TextureDescriptor<'static> {
    TextureDescriptor {
        label: Some(label),
        size: Extent3d {
            width: width.max(1),
            height: height.max(1),
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: TextureDimension::D2,
        format: TextureFormat::Rgba16Float,
        usage: TextureUsages::RENDER_ATTACHMENT | TextureUsages::TEXTURE_BINDING,
        view_formats: &[],
    }
}

type CompositeBindKey = (
    TextureViewId,
    TextureViewId,
    TextureViewId,
    TextureViewId,
    TextureViewId,
    TextureViewId,
    Option<BufferId>,
);

#[derive(Default)]
struct ViewBloomCache {
    uniforms: DynamicUniformBuffer<BloomPassUniform>,
    single_bgs: HashMap<(TextureViewId, Option<BufferId>), BindGroup>,
    composite_bgs: [(Option<CompositeBindKey>, Option<BindGroup>); 2],
    composite_next: usize,
    last_buf: Option<BufferId>,
    last_size: (u32, u32),
}

impl ViewBloomCache {
    fn ensure_single_bg(
        &mut self,
        device: &RenderDevice,
        pipeline_cache: &PipelineCache,
        bloom_pipeline: &SwtorBloomPipeline,
        src_view: &TextureView,
        buf_id: Option<BufferId>,
        label: &'static str,
    ) -> &BindGroup {
        if self.last_buf != buf_id {
            self.single_bgs.clear();
            self.last_buf = buf_id;
        }
        let key = (src_view.id(), buf_id);
        let binding = self.uniforms.binding().expect("uniforms written");
        self.single_bgs.entry(key).or_insert_with(|| {
            device.create_bind_group(
                label,
                &pipeline_cache.get_bind_group_layout(&bloom_pipeline.single_layout),
                &BindGroupEntries::sequential((src_view, &bloom_pipeline.sampler, binding)),
            )
        })
    }

    #[allow(clippy::too_many_arguments)]
    fn ensure_composite_bg(
        &mut self,
        device: &RenderDevice,
        pipeline_cache: &PipelineCache,
        bloom_pipeline: &SwtorBloomPipeline,
        post_src: &TextureView,
        t1_view: &TextureView,
        t2_view: &TextureView,
        t3_view: &TextureView,
        lut_a: &TextureView,
        lut_b: &TextureView,
        buf_id: Option<BufferId>,
    ) -> &BindGroup {
        let key: CompositeBindKey = (
            post_src.id(),
            t1_view.id(),
            t2_view.id(),
            t3_view.id(),
            lut_a.id(),
            lut_b.id(),
            buf_id,
        );
        let slot = if let Some(idx) = self.composite_bgs.iter().position(|(k, _)| *k == Some(key)) {
            idx
        } else {
            let idx = self.composite_next;
            self.composite_next = (idx + 1) & 1;
            let binding = self.uniforms.binding().expect("uniforms written");
            let bg = device.create_bind_group(
                "swtor_bloom_composite_bg",
                &pipeline_cache.get_bind_group_layout(&bloom_pipeline.composite_layout),
                &BindGroupEntries::sequential((
                    post_src,
                    &bloom_pipeline.sampler,
                    binding,
                    t1_view,
                    t2_view,
                    t3_view,
                    lut_a,
                    lut_b,
                    &bloom_pipeline.lut_sampler,
                )),
            );
            self.composite_bgs[idx] = (Some(key), Some(bg));
            idx
        };
        self.composite_bgs[slot].1.as_ref().unwrap()
    }
}

fn draw_single_pass(
    ctx: &mut RenderContext,
    pipeline: &bevy::render::render_resource::RenderPipeline,
    dst_view: &TextureView,
    bg: &BindGroup,
    uniform_offset: u32,
    label: &'static str,
) {
    let mut pass = ctx
        .command_encoder()
        .begin_render_pass(&RenderPassDescriptor {
            label: Some(label),
            color_attachments: &[Some(RenderPassColorAttachment {
                view: dst_view,
                depth_slice: None,
                resolve_target: None,
                ops: Operations {
                    // Bevy 0.19.1 does not re-export `wgpu::LoadOpDontCare`;
                    // `LoadOp::Clear` still avoids reading prior tile memory.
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
    pass.set_bind_group(0, bg, &[uniform_offset]);
    pass.draw(0..3, 0..1);
}

#[allow(clippy::too_many_arguments)]
fn apply_swtor_bloom(
    view: ViewQuery<(
        Entity,
        &ViewTarget,
        &ViewSwtorBloomPipelines,
        Option<&SwtorBloomParams>,
        Option<&ColorCube>,
        Option<&ColorCubeParams>,
    )>,
    pipeline_cache: Res<PipelineCache>,
    bloom_pipeline: Res<SwtorBloomPipeline>,
    gpu_images: Res<RenderAssets<GpuImage>>,
    mut texture_cache: ResMut<TextureCache>,
    render_queue: Res<RenderQueue>,
    settings: Option<Res<PostProcessSettings>>,
    mut caches: Local<HashMap<Entity, ViewBloomCache>>,
    mut ctx: RenderContext,
) {
    let settings = settings.map(|s| *s).unwrap_or_default();
    let (entity, target, view_pipelines, bloom_params, cube, cube_params) = view.into_inner();

    let bloom_p = bloom_params.copied().unwrap_or(SwtorBloomParams {
        intensity: 0.0,
        ..default()
    });
    let bloom_active = settings.bloom && bloom_params.is_some() && bloom_p.intensity > 0.001;
    let gamma = if settings.gamma.is_finite() {
        settings.gamma.clamp(0.25, 4.0)
    } else {
        1.0
    };
    let gamma_active = bloom_params.is_some() && (gamma - 1.0).abs() > 0.001;

    let raw_grade_strength = cube_params.map_or(0.0, |p| p.strength).clamp(0.0, 1.0);
    let blend = cube_params.map_or(0.0, |p| p.blend).clamp(0.0, 1.0);
    let cb_mode = cube_params.map_or(0, |p| p.colorblind_mode);
    let cb_strength = cube_params
        .map_or(0.0, |p| p.colorblind_strength)
        .clamp(0.0, 1.0);
    let cb_active = cb_mode != 0 && cb_strength > 0.001;

    let luts = if let Some(cube) = cube
        && !no_grade()
        && raw_grade_strength > 0.001
    {
        match (gpu_images.get(&cube.lut_a), gpu_images.get(&cube.lut_b)) {
            (Some(a), Some(b)) => Some((&a.texture_view, &b.texture_view)),
            (Some(a), None) if blend <= 0.001 => Some((&a.texture_view, &a.texture_view)),
            (None, Some(b)) if blend >= 0.999 => Some((&b.texture_view, &b.texture_view)),
            _ => {
                if lut_trace() {
                    error!("colour grade skipped: a LUT image is not in the render assets");
                }
                None
            }
        }
    } else {
        None
    };

    let grade_active = luts.is_some();
    if !bloom_active && !grade_active && !cb_active && !gamma_active {
        return;
    }

    let Some(composite_pipeline) = pipeline_cache.get_render_pipeline(view_pipelines.composite)
    else {
        return;
    };

    let cache = caches.entry(entity).or_default();
    cache.uniforms.clear();

    let tier_pipelines = if bloom_active {
        let (Some(extract), Some(blur), Some(spread)) = (
            pipeline_cache.get_render_pipeline(view_pipelines.extract),
            pipeline_cache.get_render_pipeline(view_pipelines.blur),
            pipeline_cache.get_render_pipeline(view_pipelines.spread),
        ) else {
            return;
        };
        Some([extract, blur, spread])
    } else {
        None
    };

    let size = target.main_texture().size();
    if cache.last_size != (size.width, size.height) {
        cache.single_bgs.clear();
        cache.last_size = (size.width, size.height);
    }
    let w1 = (size.width / 4).max(1);
    let h1 = (size.height / 4).max(1);
    let w2 = (w1 / 2).max(1);
    let h2 = (h1 / 2).max(1);
    let w3 = (w2 / 2).max(1);
    let h3 = (h2 / 2).max(1);
    let inv1 = Vec2::new(1.0 / w1 as f32, 1.0 / h1 as f32);
    let inv2 = Vec2::new(1.0 / w2 as f32, 1.0 / h2 as f32);

    let offsets = if bloom_active {
        let off_extract = cache.uniforms.push(&BloomPassUniform {
            step_and_strength: Vec4::new(
                1.0 / size.width.max(1) as f32,
                1.0 / size.height.max(1) as f32,
                bloom_p.hdr_share,
                bloom_p.intensity,
            ),
            ..default()
        });
        let off_from_t1 = cache.uniforms.push(&BloomPassUniform {
            step_and_strength: Vec4::new(inv1.x, inv1.y, 0.0, 0.0),
            ..default()
        });
        let off_from_t2 = cache.uniforms.push(&BloomPassUniform {
            step_and_strength: Vec4::new(inv2.x, inv2.y, 0.0, 0.0),
            ..default()
        });
        Some([off_extract, off_from_t1, off_from_t2])
    } else {
        None
    };

    let effective_grade_strength = if grade_active {
        raw_grade_strength
    } else {
        0.0
    };
    let off_comp = cache.uniforms.push(&BloomPassUniform {
        step_and_strength: Vec4::new(
            inv1.x,
            inv1.y,
            bloom_p.hdr_share,
            if bloom_active { bloom_p.intensity } else { 0.0 },
        ),
        layer_weights: Vec4::new(TIER_WEIGHTS[0], TIER_WEIGHTS[1], TIER_WEIGHTS[2], 0.0),
        grade_params: Vec4::new(
            blend,
            effective_grade_strength,
            cb_strength,
            if gamma_active { gamma } else { 1.0 },
        ),
        colorblind_mode: cb_mode,
        ..default()
    });

    let device = ctx.render_device().clone();
    cache.uniforms.write_buffer(&device, &render_queue);
    if cache.uniforms.binding().is_none() {
        return;
    }
    let buf_id = cache.uniforms.buffer().map(|b| b.id());

    let post = target.post_process_write();

    let (lut_a_view, lut_b_view) = luts.unwrap_or((
        &bloom_pipeline.identity_lut_view,
        &bloom_pipeline.identity_lut_view,
    ));

    if let (Some([off_extract, off_from_t1, off_from_t2]), Some([extract, blur, spread])) =
        (offsets, tier_pipelines)
    {
        let t1 = texture_cache.get(&device, tier_descriptor("swtor_bloom_t1", w1, h1));
        let t2 = texture_cache.get(&device, tier_descriptor("swtor_bloom_t2", w2, h2));
        let t3 = texture_cache.get(&device, tier_descriptor("swtor_bloom_t3", w3, h3));
        // Both have the size of tier 2.
        let t2_soft = texture_cache.get(&device, tier_descriptor("swtor_bloom_t2_soft", w2, h2));
        let t3_wide = texture_cache.get(&device, tier_descriptor("swtor_bloom_t3_wide", w2, h2));

        for (label, pipeline, from, to, offset) in [
            (
                "swtor_bloom_extract",
                extract,
                post.source,
                &t1.default_view,
                off_extract,
            ),
            (
                "swtor_bloom_t2",
                blur,
                &t1.default_view,
                &t2.default_view,
                off_from_t1,
            ),
            (
                "swtor_bloom_t3",
                blur,
                &t2.default_view,
                &t3.default_view,
                off_from_t2,
            ),
            (
                "swtor_bloom_t2_soft",
                blur,
                &t2.default_view,
                &t2_soft.default_view,
                off_from_t2,
            ),
            (
                "swtor_bloom_t3_wide",
                spread,
                &t3.default_view,
                &t3_wide.default_view,
                off_from_t2,
            ),
        ] {
            let bg = cache.ensure_single_bg(
                &device,
                &pipeline_cache,
                &bloom_pipeline,
                from,
                buf_id,
                label,
            );
            draw_single_pass(&mut ctx, pipeline, to, bg, offset, label);
        }

        let comp_bg = cache.ensure_composite_bg(
            &device,
            &pipeline_cache,
            &bloom_pipeline,
            post.source,
            &t1.default_view,
            &t2_soft.default_view,
            &t3_wide.default_view,
            lut_a_view,
            lut_b_view,
            buf_id,
        );
        draw_single_pass(
            &mut ctx,
            composite_pipeline,
            post.destination,
            comp_bg,
            off_comp,
            "swtor_bloom_composite",
        );
    } else {
        let comp_bg = cache.ensure_composite_bg(
            &device,
            &pipeline_cache,
            &bloom_pipeline,
            post.source,
            post.source,
            post.source,
            post.source,
            lut_a_view,
            lut_b_view,
            buf_id,
        );
        draw_single_pass(
            &mut ctx,
            composite_pipeline,
            post.destination,
            comp_bg,
            off_comp,
            "swtor_bloom_composite",
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The weights and offsets of the taps in one function of the shader.
    fn taps(function: &str) -> Vec<(f32, f32)> {
        let source = include_str!("swtor_bloom.wgsl");
        let body = source.split(&format!("fn {function}(")).nth(1).unwrap();
        let body = body.split("\n}").next().unwrap();
        body.lines()
            .filter(|line| line.contains("textureSampleLevel("))
            .map(|line| {
                let weight = line.rsplit(".rgb * ").next().unwrap();
                let weight = weight.trim_end_matches(';').parse().unwrap();
                let x = line.split("vec2<f32>(").nth(1).map_or(0.0, |at| {
                    let x = at.split(',').next().unwrap().trim();
                    x.trim_start_matches("row * ").parse().unwrap()
                });
                (weight, x)
            })
            .collect()
    }

    #[test]
    fn the_blurs_keep_the_brightness_and_the_coarsest_tier_spreads_wide() {
        let blur = taps("fs_blur");
        assert_eq!(blur.len(), 7);
        assert!((blur.iter().map(|tap| tap.0).sum::<f32>() - 1.0).abs() < 1e-5);

        // The loop takes each of these six taps twice.
        let spread = taps("fs_spread");
        assert_eq!(spread.len(), 6);
        assert!((spread.iter().map(|tap| tap.0).sum::<f32>() * 2.0 - 1.0).abs() < 1e-4);
        assert_eq!(spread.iter().map(|tap| tap.1).fold(0.0, f32::max), 12.0);
    }

    #[test]
    fn a_rooms_bloom_is_the_games_and_the_tuning_only_caps_it() {
        let room = SwtorBloomParams::for_room(1.5, 1.0, 0.14, 0.45);
        assert_eq!(room.intensity, 1.5);
        assert!((room.hdr_share - 0.196).abs() < 1e-5);
        let bright = SwtorBloomParams::for_room(50.0, 1.0, 0.14, 0.45);
        assert!((bright.intensity - 0.45 / 0.14).abs() < 1e-4);
        assert_eq!(
            SwtorBloomParams::for_room(1.0, 1.0, 0.0, 0.45).intensity,
            0.0
        );
    }
}
