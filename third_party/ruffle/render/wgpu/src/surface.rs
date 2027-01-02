pub mod buffers;
mod chunk;
mod commands;
pub mod damage;
pub mod mask;
pub mod region;
pub mod target;

use crate::backend::RenderTargetMode;
use crate::blend::ComplexBlend;
use crate::buffer_pool::TexturePool;
use crate::filters::FilterSource;
use crate::mesh::Mesh;
use crate::pixel_bender::{ShaderMode, run_pixelbender_shader_impl};
use crate::surface::buffers::ChunkBuffers;
pub use crate::surface::commands::LayerRef;
use crate::surface::commands::execute_blends;
use crate::utils::supported_sample_count;
use crate::{Descriptors, Pipelines};
use chunk::{Chunk, CommandRenderer};
use ruffle_render::commands::CommandList;
use ruffle_render::pixel_bender_support::{ImageInputTexture, PixelBenderShaderArgument};
use ruffle_render::quality::StageQuality;
use std::sync::Arc;
use target::CommandTarget;
use tracing::instrument;
use wgpu_profiler::Scope;

use crate::surface::mask::MaskState;
use crate::surface::region::{Region, needs_whole_stage};
use chunk::ChunkBlendMode;

#[derive(Debug)]
pub struct Surface {
    size: wgpu::Extent3d,
    quality: StageQuality,
    sample_count: u32,
    pipelines: Arc<Pipelines>,
    format: wgpu::TextureFormat,
    add_keeps_alpha: bool,
    damage_rect: Option<[u32; 4]>,
    /// OpenHero patch: whether targets may cover only the part of the stage that
    /// is drawn. See `surface/region.rs`.
    uses_regions: bool,
}

impl Surface {
    pub fn new(
        descriptors: &Descriptors,
        quality: StageQuality,
        width: u32,
        height: u32,
        frame_buffer_format: wgpu::TextureFormat,
    ) -> Self {
        let size = wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        };

        let sample_count = supported_sample_count(
            &descriptors.adapter,
            quality.sample_count(),
            frame_buffer_format,
        );
        let pipelines = descriptors.pipelines(sample_count, frame_buffer_format);
        Self {
            size,
            quality,
            sample_count,
            pipelines,
            format: frame_buffer_format,
            add_keeps_alpha: false,
            damage_rect: None,
            uses_regions: false,
        }
    }

    pub fn set_add_keeps_alpha(&mut self, keep: bool) {
        self.add_keeps_alpha = keep;
    }

    pub fn set_damage_rect(&mut self, rect: Option<[u32; 4]>) {
        self.damage_rect = rect;
    }

    /// OpenHero patch: lets the frame and its layers use targets smaller than
    /// the stage, and resolves the samples of a target only when it is read.
    pub fn set_uses_regions(&mut self, uses_regions: bool) {
        self.uses_regions = uses_regions;
    }

    pub fn uses_regions(&self) -> bool {
        self.uses_regions
    }

    /// The damage rect cut to the stage, or `None` when nothing is left of it.
    fn clamped_damage(&self) -> Option<[u32; 4]> {
        let [x, y, w, h] = self.damage_rect?;
        let x = x.min(self.size.width);
        let y = y.min(self.size.height);
        let w = w.min(self.size.width - x);
        let h = h.min(self.size.height - y);
        (w > 0 && h > 0).then_some([x, y, w, h])
    }

    /// OpenHero patch: the part of the stage a frame is drawn into. It is a
    /// little larger than the damage, because a GPU may drop a line whose
    /// middle lies outside the target although its edge reaches inside.
    fn frame_region(&self, commands: &CommandList) -> Region {
        let whole = Region::whole(self.size);
        match self.clamped_damage() {
            Some([x, y, w, h]) if self.uses_regions && !needs_whole_stage(commands) => {
                const MARGIN: f32 = 2.0;
                let bounds = [
                    x as f32 - MARGIN,
                    y as f32 - MARGIN,
                    (x + w) as f32 + MARGIN,
                    (y + h) as f32 + MARGIN,
                ];
                Region::covering(bounds, whole).unwrap_or(whole)
            }
            _ => whole,
        }
    }

    #[expect(clippy::too_many_arguments)]
    #[instrument(level = "debug", skip_all)]
    pub fn draw_commands_and_copy_to<'encoder, 'global: 'encoder>(
        &self,
        frame_view: &wgpu::TextureView,
        render_target_mode: RenderTargetMode,
        descriptors: &'global Descriptors,
        staging_belt: &'global mut wgpu::util::StagingBelt,
        chunk_buffers: &'global mut ChunkBuffers,
        draw_encoder: &'encoder mut Scope<'global, wgpu::CommandEncoder>,
        meshes: &'global Vec<Mesh>,
        commands: &CommandList,
        layer: LayerRef<'encoder>,
        texture_pool: &'global mut TexturePool,
    ) {
        let region = self.frame_region(commands);
        let target = self.draw_commands_in(
            region,
            render_target_mode,
            descriptors,
            meshes,
            commands,
            staging_belt,
            chunk_buffers,
            draw_encoder,
            layer,
            texture_pool,
        );

        let viewport = (region != Region::whole(self.size)).then_some([
            region.x,
            region.y,
            region.width,
            region.height,
        ]);

        let device = &descriptors.device;
        chunk_buffers.parts.make_room(device, draw_encoder, 1);
        crate::utils::run_copy_pipeline_with_scissor(
            descriptors,
            self.format,
            frame_view,
            target.color_view(),
            1,
            draw_encoder,
            self.clamped_damage(),
            viewport,
        );
    }

    #[expect(clippy::too_many_arguments)]
    #[instrument(level = "debug", skip_all)]
    pub fn draw_commands<'encoder, 'global: 'encoder>(
        &self,
        render_target_mode: RenderTargetMode,
        descriptors: &'encoder Descriptors,
        meshes: &'encoder Vec<Mesh>,
        commands: &CommandList,
        staging_belt: &'encoder mut wgpu::util::StagingBelt,
        chunk_buffers: &'encoder mut ChunkBuffers,
        draw_encoder: &'encoder mut Scope<'global, wgpu::CommandEncoder>,
        nearest_layer: LayerRef<'encoder>,
        texture_pool: &'encoder mut TexturePool,
    ) -> CommandTarget {
        self.draw_commands_in(
            Region::whole(self.size),
            render_target_mode,
            descriptors,
            meshes,
            commands,
            staging_belt,
            chunk_buffers,
            draw_encoder,
            nearest_layer,
            texture_pool,
        )
    }

    /// OpenHero patch: draws the commands into a target that covers only
    /// `region` of the stage. The commands keep their stage coordinates.
    #[expect(clippy::too_many_arguments)]
    pub fn draw_commands_in<'encoder, 'global: 'encoder>(
        &self,
        region: Region,
        render_target_mode: RenderTargetMode,
        descriptors: &'encoder Descriptors,
        meshes: &'encoder Vec<Mesh>,
        commands: &CommandList,
        staging_belt: &'encoder mut wgpu::util::StagingBelt,
        chunk_buffers: &'encoder mut ChunkBuffers,
        draw_encoder: &'encoder mut Scope<'global, wgpu::CommandEncoder>,
        nearest_layer: LayerRef<'encoder>,
        texture_pool: &'encoder mut TexturePool,
    ) -> CommandTarget {
        let device = &descriptors.device;
        if matches!(render_target_mode, RenderTargetMode::FreshWithTexture(_)) {
            chunk_buffers.parts.make_room(device, draw_encoder, 1);
        }
        let target = CommandTarget::new_for_region(
            descriptors,
            texture_pool,
            self.size,
            region,
            self.format,
            self.sample_count,
            render_target_mode,
            draw_encoder,
        );

        let mut mask_state = MaskState::empty();
        execute_blends(
            self,
            &target,
            &mut mask_state,
            commands,
            descriptors,
            staging_belt,
            chunk_buffers,
            draw_encoder,
            meshes,
            nearest_layer,
            texture_pool,
        );

        // If nothing happened, ensure it's cleared so we don't operate on garbage data
        chunk_buffers.parts.make_room(device, draw_encoder, 1);
        target.ensure_cleared(draw_encoder);
        target.resolve_if_stale(draw_encoder);

        target
    }

    /// OpenHero patch: `resolve` says whether the resolved texture of the target
    /// has to be up to date afterwards. Without it, the target does that itself
    /// before it is read.
    #[expect(clippy::too_many_arguments)]
    pub(crate) fn execute_chunk<'global>(
        &self,
        target: &CommandTarget,
        chunk: Chunk,
        mask_state: &mut MaskState,
        descriptors: &Descriptors,
        staging_belt: &mut wgpu::util::StagingBelt,
        chunk_buffers: &mut ChunkBuffers,
        draw_encoder: &mut Scope<'global, wgpu::CommandEncoder>,
        nearest_layer: LayerRef<'_>,
        texture_pool: &mut TexturePool,
        resolve: bool,
    ) {
        let color_attachments = || {
            if resolve {
                target.color_attachments()
            } else {
                target.unresolved_color_attachments()
            }
        };
        // A blend reads its parent, which may have to be cleared or resolved first.
        let passes = match chunk {
            Chunk::Draw { .. } => 1,
            Chunk::Blend { .. } => 2,
        };
        let device = &descriptors.device;
        chunk_buffers.parts.make_room(device, draw_encoder, passes);
        match chunk {
            Chunk::Draw {
                chunk,
                needs_stencil,
                chunk_buffer_builder,
            } => {
                chunk_buffer_builder.copy_to(
                    staging_belt,
                    &descriptors.device,
                    draw_encoder,
                    chunk_buffers,
                );
                let mut render_pass = draw_encoder.scoped_render_pass(
                    format!(
                        "Chunked draw calls {}",
                        if needs_stencil {
                            "(with stencil)"
                        } else {
                            "(Stencilless)"
                        }
                    ),
                    wgpu::RenderPassDescriptor {
                        color_attachments: &[color_attachments()],
                        depth_stencil_attachment: if needs_stencil {
                            target.stencil_attachment(descriptors, texture_pool)
                        } else {
                            None
                        },
                        ..Default::default()
                    },
                );
                render_pass.set_bind_group(0, target.globals().bind_group(), &[]);
                render_pass.set_bind_group(1, &chunk_buffers.bind_group, &[]);
                if let Some([x, y, w, h]) = self.clamped_damage() {
                    // OpenHero patch: the target may start inside the stage.
                    let region = target.region();
                    render_pass.set_scissor_rect(x - region.x, y - region.y, w, h);
                }
                let add_keeps_alpha = self.add_keeps_alpha
                    || crate::blend::SCALEFORM_ADD_KEEPS_ALPHA
                        .load(std::sync::atomic::Ordering::Relaxed);
                let mut renderer = CommandRenderer::new(
                    &self.pipelines,
                    chunk_buffers,
                    mask_state,
                    needs_stencil,
                    add_keeps_alpha,
                );

                for command in &chunk {
                    renderer.execute(&mut render_pass.scope(command.name()), command);
                }
            }
            Chunk::Blend {
                texture,
                region: _,
                blend_mode: ChunkBlendMode::Shader(shader),
                needs_stencil,
            } => {
                assert!(!needs_stencil, "Shader blend mode not implemented in masks");
                let parent_blend_buffer =
                    target.update_blend_buffer(descriptors, texture_pool, draw_encoder);
                run_pixelbender_shader_impl(
                    descriptors,
                    shader,
                    ShaderMode::Filter,
                    &[
                        PixelBenderShaderArgument::ImageInput {
                            index: 0,
                            channels: 0xFF,
                            name: "background".to_string(),
                            texture: Some(ImageInputTexture::TextureRef(
                                parent_blend_buffer.texture(),
                            )),
                        },
                        PixelBenderShaderArgument::ImageInput {
                            index: 1,
                            channels: 0xff,
                            name: "foreground".to_string(),
                            texture: Some(ImageInputTexture::TextureRef(texture.texture())),
                        },
                    ],
                    parent_blend_buffer.texture(),
                    draw_encoder,
                    target.color_attachments(),
                    target.sample_count(),
                    &FilterSource::for_entire_texture(texture.texture()),
                )
                .expect("Failed to run PixelBender blend mode");
            }
            Chunk::Blend {
                texture,
                region,
                blend_mode: ChunkBlendMode::Complex(blend_mode),
                needs_stencil,
            } => {
                let parent = match blend_mode {
                    ComplexBlend::Alpha | ComplexBlend::Erase => match nearest_layer {
                        LayerRef::None => {
                            // An Alpha or Erase with no Layer above it should be ignored
                            return;
                        }
                        LayerRef::Current => target,
                        LayerRef::Parent(layer) => layer,
                    },
                    _ => target,
                };

                // OpenHero patch: a layer that covers a part of its parent only
                // needs that part. Every layer lies within all those around it,
                // so this holds for a parent further out as well.
                let part;
                let parent_blend_buffer = if parent.region() == region {
                    parent.update_blend_buffer(descriptors, texture_pool, draw_encoder)
                } else {
                    part = parent.copy_region(region, descriptors, texture_pool, draw_encoder);
                    &part
                };

                let blend_bind_group =
                    descriptors
                        .device
                        .create_bind_group(&wgpu::BindGroupDescriptor {
                            label: create_debug_label!(
                                "Complex blend binds {:?} {}",
                                blend_mode,
                                if needs_stencil {
                                    "(with stencil)"
                                } else {
                                    "(Stencilless)"
                                }
                            )
                            .as_deref(),
                            layout: &descriptors.bind_layouts.blend,
                            entries: &[
                                wgpu::BindGroupEntry {
                                    binding: 0,
                                    resource: wgpu::BindingResource::TextureView(
                                        parent_blend_buffer.view(),
                                    ),
                                },
                                wgpu::BindGroupEntry {
                                    binding: 1,
                                    resource: wgpu::BindingResource::TextureView(texture.view()),
                                },
                                wgpu::BindGroupEntry {
                                    binding: 2,
                                    resource: wgpu::BindingResource::Sampler(
                                        descriptors.bitmap_samplers.get_sampler(false, false),
                                    ),
                                },
                            ],
                        });

                let mut render_pass =
                    draw_encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                        label: create_debug_label!(
                            "Complex blend {:?} {}",
                            blend_mode,
                            if needs_stencil {
                                "(with stencil)"
                            } else {
                                "(Stencilless)"
                            }
                        )
                        .as_deref(),
                        color_attachments: &[color_attachments()],
                        depth_stencil_attachment: if needs_stencil {
                            target.stencil_attachment(descriptors, texture_pool)
                        } else {
                            None
                        },
                        ..Default::default()
                    });
                render_pass.set_bind_group(0, target.globals().bind_group(), &[]);

                if needs_stencil {
                    mask_state.apply_stencil_reference(&mut render_pass);
                    render_pass.set_pipeline(
                        self.pipelines.complex_blends[blend_mode].pipeline_for(mask_state.mode),
                    );
                } else {
                    render_pass.set_pipeline(
                        self.pipelines.complex_blends[blend_mode].stencilless_pipeline(),
                    );
                }

                render_pass.set_bind_group(2, &blend_bind_group, &[]);

                // OpenHero patch: the shader fills the viewport with the layer.
                let within = target.region();
                if region != within {
                    render_pass.set_viewport(
                        (region.x - within.x) as f32,
                        (region.y - within.y) as f32,
                        region.width as f32,
                        region.height as f32,
                        0.0,
                        1.0,
                    );
                }

                render_pass.set_vertex_buffer(
                    0,
                    descriptors
                        .quad
                        .vertex_buffer
                        .slice(descriptors.quad.vertices_pos.clone()),
                );
                render_pass.set_index_buffer(
                    descriptors.quad.index_buffer.slice(..),
                    wgpu::IndexFormat::Uint32,
                );

                render_pass.draw_indexed(descriptors.quad.indices_quad.clone(), 0, 0..1);
            }
        }
    }

    pub fn quality(&self) -> StageQuality {
        self.quality
    }

    pub fn sample_count(&self) -> u32 {
        self.sample_count
    }

    pub fn size(&self) -> wgpu::Extent3d {
        self.size
    }
}
