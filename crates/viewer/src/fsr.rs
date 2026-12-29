//! AMD FidelityFX Super Resolution 1.0 (FSR 1.0) upscaling for a 3D camera.
//!
//! A camera with [`Fsr1Upscale`] draws its main pass (the depth prepass, the
//! opaque pass and the transparent pass) at `scale` times the window's width
//! and height. The pass's picture fills the top left corner of the camera's
//! full-size textures, as Bevy's `MainPassResolutionOverride` arranges. FSR
//! 1.0's edge-adaptive upscaler (EASU) then stretches that corner to the
//! full size, before tonemapping, SMAA and the rest of the post-processing.
//! The sharpening half of FSR 1.0 (RCAS) is Bevy's own
//! `ContrastAdaptiveSharpening`, which the caller adds beside this component.
//!
//! DLSS follows the same path inside Bevy: it also sets
//! `MainPassResolutionOverride` and upscales in the early post-processing
//! step. A camera carries either this component or DLSS, never both.
//!
//! EASU is a WGSL port of `FsrEasuF` from AMD's `ffx_fsr1.h` (MIT licence).

use std::sync::atomic::{AtomicBool, Ordering};

use bevy::asset::{embedded_asset, load_embedded_asset};
use bevy::camera::MainPassResolutionOverride;
use bevy::core_pipeline::FullscreenShader;
use bevy::core_pipeline::prepass::MotionVectorPrepass;
use bevy::core_pipeline::prepass::background_motion_vectors::{
    BackgroundMotionVectorsBindGroup, BackgroundMotionVectorsPipelineId,
};
use bevy::core_pipeline::schedule::{Core3d, Core3dSystems};
use bevy::prelude::*;
use bevy::render::render_resource::binding_types::{texture_2d, uniform_buffer};
use bevy::render::render_resource::{
    BindGroup, BindGroupEntries, BindGroupLayoutDescriptor, BindGroupLayoutEntries, BufferId,
    CachedRenderPipelineId, ColorTargetState, ColorWrites, FragmentState, Operations,
    PipelineCache, RenderPassColorAttachment, RenderPassDescriptor, RenderPipelineDescriptor,
    ShaderStages, SpecializedRenderPipeline, SpecializedRenderPipelines, TextureFormat,
    TextureSampleType, TextureViewId,
};
use bevy::render::renderer::{RenderContext, ViewQuery};
use bevy::render::sync_world::RenderEntity;
use bevy::render::view::{
    ExtractedView, ViewTarget, ViewUniform, ViewUniformOffset, ViewUniforms, prepare_view_targets,
};
use bevy::render::{Extract, ExtractSchedule, Render, RenderApp, RenderStartup, RenderSystems};
use bevy::shader::Shader;

/// Upscales this 3D camera's main pass with FSR 1.0.
#[derive(Component, Clone, Copy, Debug, PartialEq)]
pub struct Fsr1Upscale {
    /// The share of the camera's width and height the main pass is drawn
    /// at, above 0 and below 1. A value of 1 or more turns the upscale off.
    pub scale: f32,
}

/// Whether this computer can run DLSS. The program sets it once the
/// renderer has started, and the Upscaler option's tooltip reads it.
static DLSS_AVAILABLE: AtomicBool = AtomicBool::new(false);

/// Records whether this computer can run DLSS.
pub fn set_dlss_available(available: bool) {
    DLSS_AVAILABLE.store(available, Ordering::Relaxed);
}

/// True when this computer can run DLSS.
pub fn dlss_available() -> bool {
    DLSS_AVAILABLE.load(Ordering::Relaxed)
}

/// The main pass size for a camera `full` pixels in size drawn at `scale`.
/// Each side is rounded to the nearest pixel and kept between 1 and the
/// full size.
pub fn render_size(full: UVec2, scale: f32) -> UVec2 {
    let scale = if scale.is_finite() {
        scale.clamp(0.0, 1.0)
    } else {
        1.0
    };
    let side = |n: u32| ((n as f32 * scale).round() as u32).clamp(1, n.max(1));
    UVec2::new(side(full.x), side(full.y))
}

/// Registers the FSR 1.0 upscale pass.
pub struct Fsr1Plugin;

impl Plugin for Fsr1Plugin {
    fn build(&self, app: &mut App) {
        embedded_asset!(app, "fsr_easu.wgsl");
        let Some(render_app) = app.get_sub_app_mut(RenderApp) else {
            return;
        };
        render_app
            .init_resource::<SpecializedRenderPipelines<EasuPipeline>>()
            .add_systems(RenderStartup, init_easu_pipeline)
            .add_systems(ExtractSchedule, extract_fsr)
            .add_systems(
                Render,
                (
                    prepare_fsr_resolution
                        .in_set(RenderSystems::PrepareViews)
                        .before(prepare_view_targets),
                    drop_stale_background_motion_vectors.in_set(RenderSystems::PrepareViews),
                    report_upscaling.in_set(RenderSystems::Prepare),
                    prepare_easu_pipelines.in_set(RenderSystems::Prepare),
                ),
            )
            .add_systems(Core3d, fsr_easu.in_set(Core3dSystems::EarlyPostProcess));
    }
}

/// Marks a render-world view whose `MainPassResolutionOverride` this module
/// set, so the override is removed again only from views FSR owns.
#[derive(Component)]
struct FsrOwnsResolution;

/// Copies [`Fsr1Upscale`] to the render world. A camera that lost it, or
/// whose scale reached 1, also loses the main pass override FSR set.
///
/// The override is removed here, during extraction, so that a camera
/// switching from FSR to DLSS keeps the override DLSS sets later in the
/// same frame.
fn extract_fsr(
    mut commands: Commands,
    cameras: Extract<Query<(RenderEntity, &Camera, Option<&Fsr1Upscale>), With<Camera3d>>>,
    owned: Query<(Has<Fsr1Upscale>, Has<FsrOwnsResolution>)>,
) {
    for (entity, camera, fsr) in &cameras {
        let (has_fsr, owns) = owned.get(entity).unwrap_or((false, false));
        let Ok(mut render) = commands.get_entity(entity) else {
            continue;
        };
        match fsr.filter(|f| camera.is_active && f.scale < 1.0) {
            Some(fsr) => {
                render.insert(*fsr);
            }
            None => {
                if has_fsr {
                    render.remove::<Fsr1Upscale>();
                }
                if owns {
                    render.remove::<(FsrOwnsResolution, MainPassResolutionOverride)>();
                }
            }
        }
    }
}

/// Sets each FSR view's main pass size from its viewport and scale.
///
/// A view keeps its full size until the upscale pipeline has compiled.
/// Without the upscale, the smaller picture would show in the top left
/// corner of the window.
fn prepare_fsr_resolution(
    mut commands: Commands,
    pipeline_cache: Res<PipelineCache>,
    views: Query<(
        Entity,
        &ExtractedView,
        &Fsr1Upscale,
        Option<&ViewEasuPipeline>,
        Option<&MainPassResolutionOverride>,
        Has<FsrOwnsResolution>,
    )>,
) {
    for (entity, view, fsr, pipeline, current, owns) in &views {
        if !pipeline.is_some_and(|p| pipeline_cache.get_render_pipeline(p.0).is_some()) {
            if owns {
                commands
                    .entity(entity)
                    .remove::<(FsrOwnsResolution, MainPassResolutionOverride)>();
            }
            continue;
        }
        let full = view.viewport.zw();
        if full.x == 0 || full.y == 0 {
            continue;
        }
        let size = render_size(full, fsr.scale);
        if current.map(|c| c.0) != Some(size) {
            commands
                .entity(entity)
                .insert((MainPassResolutionOverride(size), FsrOwnsResolution));
        }
    }
}

/// Logs what each upscaled view draws whenever it changes: the upscaler,
/// the size the 3D world is drawn at, the window size it is upscaled to
/// and the factor between them. A view with `MainPassResolutionOverride`
/// but no [`Fsr1Upscale`] is drawn by DLSS, the only other user of the
/// override. A view upscaled by DLSS at full size is DLAA. Bevy creates the
/// DLSS override only once DLSS has started for the view, so the DLSS line
/// also confirms that DLSS is running.
fn report_upscaling(
    views: Query<(
        Entity,
        &ExtractedView,
        Option<&MainPassResolutionOverride>,
        Has<Fsr1Upscale>,
    )>,
    mut last: Local<std::collections::HashMap<Entity, (&'static str, UVec2, UVec2)>>,
) {
    let mut seen = Vec::new();
    for (entity, view, resolution, fsr) in &views {
        let Some(resolution) = resolution else {
            continue;
        };
        let full = view.viewport.zw();
        let drawn = resolution.0;
        let name = if fsr { "FSR 1.0" } else { "DLSS" };
        seen.push(entity);
        if last.get(&entity) == Some(&(name, drawn, full)) {
            continue;
        }
        last.insert(entity, (name, drawn, full));
        let factor = full.x as f32 / drawn.x.max(1) as f32;
        let share = 100.0 * drawn.x as f32 / full.x.max(1) as f32;
        if drawn == full {
            info!(
                "upscaler: {name} is drawing the 3D world at the full {}x{} without upscaling{}",
                full.x,
                full.y,
                if fsr { "" } else { " (DLAA)" }
            );
        } else {
            info!(
                "upscaler: {name} draws the 3D world at {}x{} ({share:.0}% of each side) and upscales it {factor:.2} times to {}x{}",
                drawn.x, drawn.y, full.x, full.y
            );
        }
    }
    let gone: Vec<Entity> = last.keys().copied().filter(|e| !seen.contains(e)).collect();
    for entity in gone {
        if let Some((name, _, full)) = last.remove(&entity) {
            info!(
                "upscaler: {name} is off, and the 3D world is drawn at the full {}x{}",
                full.x, full.y
            );
        }
    }
}

/// Works around a Bevy 0.19 bug that crashes the renderer when a camera
/// loses its motion vector prepass, as it does when DLSS is turned off.
///
/// Bevy adds the background motion vector pipeline to every view with the
/// prepass but never takes it away again. The prepass then has no motion
/// vector texture, yet still draws with that pipeline, and wgpu stops the
/// program with "Render pipeline targets are incompatible with render
/// pass". This removes the leftover pipeline and bind group from views
/// without the prepass, before the prepass is drawn.
fn drop_stale_background_motion_vectors(
    mut commands: Commands,
    views: Query<
        Entity,
        (
            Or<(
                With<BackgroundMotionVectorsPipelineId>,
                With<BackgroundMotionVectorsBindGroup>,
            )>,
            Without<MotionVectorPrepass>,
        ),
    >,
) {
    for entity in &views {
        commands.entity(entity).remove::<(
            BackgroundMotionVectorsPipelineId,
            BackgroundMotionVectorsBindGroup,
        )>();
    }
}

#[derive(Resource)]
struct EasuPipeline {
    layout: BindGroupLayoutDescriptor,
    fullscreen_shader: FullscreenShader,
    shader: Handle<Shader>,
}

fn init_easu_pipeline(
    mut commands: Commands,
    fullscreen_shader: Res<FullscreenShader>,
    asset_server: Res<AssetServer>,
) {
    let layout = BindGroupLayoutDescriptor::new(
        "fsr_easu_bind_group_layout",
        &BindGroupLayoutEntries::sequential(
            ShaderStages::FRAGMENT,
            (
                texture_2d(TextureSampleType::Float { filterable: true }),
                uniform_buffer::<ViewUniform>(true),
            ),
        ),
    );
    commands.insert_resource(EasuPipeline {
        layout,
        fullscreen_shader: fullscreen_shader.clone(),
        shader: load_embedded_asset!(asset_server.as_ref(), "fsr_easu.wgsl"),
    });
}

impl SpecializedRenderPipeline for EasuPipeline {
    type Key = TextureFormat;

    fn specialize(&self, format: Self::Key) -> RenderPipelineDescriptor {
        RenderPipelineDescriptor {
            label: Some("fsr_easu".into()),
            layout: vec![self.layout.clone()],
            vertex: self.fullscreen_shader.to_vertex_state(),
            fragment: Some(FragmentState {
                shader: self.shader.clone(),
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
struct ViewEasuPipeline(CachedRenderPipelineId);

fn prepare_easu_pipelines(
    mut commands: Commands,
    pipeline_cache: Res<PipelineCache>,
    pipeline: Res<EasuPipeline>,
    mut pipelines: ResMut<SpecializedRenderPipelines<EasuPipeline>>,
    views: Query<(Entity, &ExtractedView), With<Fsr1Upscale>>,
) {
    for (entity, view) in &views {
        let id = pipelines.specialize(&pipeline_cache, &pipeline, view.target_format);
        commands.entity(entity).insert(ViewEasuPipeline(id));
    }
}

/// Upscales the main pass's corner of the view's texture to the full size.
fn fsr_easu(
    view: ViewQuery<(
        &ViewTarget,
        &ViewEasuPipeline,
        &ViewUniformOffset,
        &MainPassResolutionOverride,
        &Fsr1Upscale,
    )>,
    easu: Res<EasuPipeline>,
    pipeline_cache: Res<PipelineCache>,
    view_uniforms: Res<ViewUniforms>,
    mut ctx: RenderContext,
    mut cached_bind_group: Local<Option<(BufferId, TextureViewId, BindGroup)>>,
) {
    let (target, pipeline, view_offset, _, _) = view.into_inner();
    let Some(pipeline) = pipeline_cache.get_render_pipeline(pipeline.0) else {
        return;
    };
    let Some(view_binding) = view_uniforms.uniforms.binding() else {
        return;
    };
    let Some(view_buffer) = view_uniforms.uniforms.buffer() else {
        return;
    };
    let view_buffer_id = view_buffer.id();

    let post = target.post_process_write();
    let bind_group = match &mut *cached_bind_group {
        Some((buffer, texture, group))
            if *buffer == view_buffer_id && *texture == post.source.id() =>
        {
            group
        }
        cached => {
            let group = ctx.render_device().create_bind_group(
                "fsr_easu_bind_group",
                &pipeline_cache.get_bind_group_layout(&easu.layout),
                &BindGroupEntries::sequential((post.source, view_binding)),
            );
            let (_, _, group) = cached.insert((view_buffer_id, post.source.id(), group));
            group
        }
    };

    let mut pass = ctx
        .command_encoder()
        .begin_render_pass(&RenderPassDescriptor {
            label: Some("fsr_easu"),
            color_attachments: &[Some(RenderPassColorAttachment {
                view: post.destination,
                depth_slice: None,
                resolve_target: None,
                ops: Operations::default(),
            })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
    pass.set_pipeline(pipeline);
    pass.set_bind_group(0, bind_group, &[view_offset.offset]);
    pass.draw(0..3, 0..1);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn render_size_rounds_and_stays_in_range() {
        let full = UVec2::new(1920, 1080);
        assert_eq!(render_size(full, 1.0 / 1.5), UVec2::new(1280, 720));
        assert_eq!(render_size(full, 0.5), UVec2::new(960, 540));
        assert_eq!(render_size(full, 1.0 / 3.0), UVec2::new(640, 360));
        assert_eq!(render_size(full, 2.0), full);
        assert_eq!(render_size(full, f32::NAN), full);
        assert_eq!(render_size(UVec2::new(1, 1), 0.01), UVec2::new(1, 1));
        assert_eq!(render_size(UVec2::ZERO, 0.5), UVec2::new(1, 1));
    }
}
