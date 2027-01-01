use crate::backend::RenderTargetMode;
use crate::blend::BlendType;
use crate::blend::TrivialBlend;
use crate::buffer_pool::TexturePool;
use crate::mesh::{DrawType, Mesh, as_mesh};
use crate::surface::Surface;
use crate::surface::buffers::{ChunkBufferBuilder, ChunkBuffers, DrawOffsets, DrawVertices};
use crate::surface::chunk::{Chunk, ChunkBlendMode, DrawCommand};
use crate::surface::mask::{MaskMode, MaskState};
use crate::surface::region::{ContentBounds, Region, content_bounds, is_outside};
use crate::surface::target::{CommandTarget, PoolOrArcTexture};
use crate::{Descriptors, PosUvVertex, as_texture};
use ruffle_render::backend::ShapeHandle;
use ruffle_render::bitmap::{BitmapHandle, PixelRegion, PixelSnapping};
use ruffle_render::commands::{Command, CommandHandler, CommandList, RenderBlendMode};
use ruffle_render::lines::{emulate_line, emulate_line_rect};
use ruffle_render::matrix::Matrix;
use ruffle_render::transform::Transform;
use std::mem;
use swf::{BlendMode, Color, ColorTransform, Twips};
use wgpu::Backend;
use wgpu_profiler::Scope;

#[derive(Copy, Clone)]
pub enum LayerRef<'a> {
    None,
    Current,
    Parent(&'a CommandTarget),
}

/// Streams blend and draw chunks directly to `target`, releasing temporary
/// pooled textures as soon as each blend or alpha mask finishes.
#[expect(clippy::too_many_arguments)]
pub fn execute_blends<'a, 'encoder, 'global: 'encoder>(
    surface: &'a Surface,
    target: &'a CommandTarget,
    render_mask_state: &'a mut MaskState,
    commands: &CommandList,
    descriptors: &'encoder Descriptors,
    staging_belt: &'encoder mut wgpu::util::StagingBelt,
    chunk_buffers: &'encoder mut ChunkBuffers,
    draw_encoder: &'encoder mut Scope<'global, wgpu::CommandEncoder>,
    meshes: &'encoder Vec<Mesh>,
    nearest_layer: LayerRef<'a>,
    texture_pool: &'encoder mut TexturePool,
) {
    WgpuCommandHandler::new(
        surface,
        target,
        render_mask_state,
        descriptors,
        staging_belt,
        chunk_buffers,
        draw_encoder,
        meshes,
        nearest_layer,
        texture_pool,
    )
    .execute_blends(commands);
}

/// OpenHero patch: places a square of one pixel over `region` of the stage.
fn region_matrix(region: Region) -> Matrix {
    Matrix::create_box(
        region.width as f32,
        region.height as f32,
        Twips::from_pixels_i32(region.x as i32),
        Twips::from_pixels_i32(region.y as i32),
    )
}

struct WgpuCommandHandler<'a, 'encoder, 'global: 'encoder> {
    surface: &'a Surface,
    target: &'a CommandTarget,
    render_mask_state: &'a mut MaskState,
    descriptors: &'encoder Descriptors,
    nearest_layer: LayerRef<'a>,
    meshes: &'encoder Vec<Mesh>,
    staging_belt: &'encoder mut wgpu::util::StagingBelt,
    chunk_buffers: &'encoder mut ChunkBuffers,
    draw_encoder: &'encoder mut Scope<'global, wgpu::CommandEncoder>,
    texture_pool: &'encoder mut TexturePool,
    emulate_lines: bool,

    current: Vec<DrawCommand>,
    chunk_buffer_builder: ChunkBufferBuilder,
    needs_stencil: bool,
    mask_state: MaskState,

    /// OpenHero patch: the color of the pictures in the last command of
    /// `current`, when it can take more of them. See `render_flat_picture`.
    pictures: Option<ColorTransform>,
}

impl<'a, 'encoder, 'global: 'encoder> WgpuCommandHandler<'a, 'encoder, 'global> {
    #[expect(clippy::too_many_arguments)]
    fn new(
        surface: &'a Surface,
        target: &'a CommandTarget,
        render_mask_state: &'a mut MaskState,
        descriptors: &'encoder Descriptors,
        staging_belt: &'encoder mut wgpu::util::StagingBelt,
        chunk_buffers: &'encoder mut ChunkBuffers,
        draw_encoder: &'encoder mut Scope<'global, wgpu::CommandEncoder>,
        meshes: &'encoder Vec<Mesh>,
        nearest_layer: LayerRef<'a>,
        texture_pool: &'encoder mut TexturePool,
    ) -> Self {
        let chunk_buffer_builder = ChunkBufferBuilder::new(chunk_buffers, &descriptors.limits);

        // DirectX does support drawing lines, but it's very inconsistent.
        // With MSAA, lines have 1.4px thickness, which makes them too thick.
        // Without MSAA, lines have 1px thickness, but their placement is sometimes off.
        let emulate_lines = descriptors.backend == Backend::Dx12;

        Self {
            surface,
            target,
            render_mask_state,
            descriptors,
            nearest_layer,
            meshes,
            staging_belt,
            chunk_buffers,
            draw_encoder,
            texture_pool,
            emulate_lines,

            current: vec![],
            chunk_buffer_builder,
            needs_stencil: false,
            mask_state: MaskState::empty(),
            pictures: None,
        }
    }

    fn flush_current(&mut self) {
        // OpenHero patch: a target of many chunks is only resolved when it is
        // read. `Surface::draw_commands_in` makes sure of that at the end.
        self.flush(!self.surface.uses_regions());
    }

    fn flush(&mut self, resolve: bool) {
        if self.current.is_empty() {
            return;
        }
        let chunk = Chunk::Draw {
            chunk: mem::take(&mut self.current),
            needs_stencil: self.needs_stencil,
            chunk_buffer_builder: mem::replace(
                &mut self.chunk_buffer_builder,
                ChunkBufferBuilder::new(self.chunk_buffers, &self.descriptors.limits),
            ),
        };
        self.needs_stencil = self.mask_state.count > 0;
        self.surface.execute_chunk(
            self.target,
            chunk,
            self.render_mask_state,
            self.descriptors,
            self.staging_belt,
            self.chunk_buffers,
            self.draw_encoder,
            self.nearest_layer,
            self.texture_pool,
            resolve,
        );
    }

    /// OpenHero patch: a layer's surface, for a stage as large as this one's.
    fn layer_surface(&self) -> Surface {
        let stage = self.surface.size();
        let mut surface = Surface::new(
            self.descriptors,
            self.surface.quality(),
            stage.width,
            stage.height,
            wgpu::TextureFormat::Rgba8Unorm,
        );
        surface.set_uses_regions(self.surface.uses_regions());
        surface
    }

    /// OpenHero patch: the part of the stage a layer has to cover, or `None`
    /// when it would change nothing in this target.
    fn layer_region(&self, content: impl FnOnce() -> ContentBounds) -> Option<Region> {
        let within = self.target.region();
        if self.surface.uses_regions() {
            content().region(within)
        } else {
            Some(within)
        }
    }

    /// Streams every command to `self.target`, flushing blends immediately so
    /// temporary textures return to `self.texture_pool` right away.
    fn execute_blends(&mut self, commands: &CommandList) {
        self.execute_command_list(commands);
        self.flush(true);
    }

    fn execute_command_list(&mut self, commands: &CommandList) {
        for command in &commands.commands {
            // OpenHero patch: what lies outside the target is not submitted.
            if self.surface.uses_regions() && is_outside(command, self.target.region()) {
                continue;
            }
            match command {
                Command::RenderBitmap {
                    bitmap,
                    transform,
                    smoothing,
                    pixel_snapping,
                    region,
                } => self.render_bitmap(
                    bitmap.clone(),
                    transform.clone(),
                    *smoothing,
                    *pixel_snapping,
                    *region,
                ),
                Command::RenderShape { shape, transform } => {
                    self.render_shape(shape.clone(), transform.clone())
                }
                Command::RenderStage3D { bitmap, transform } => {
                    self.render_stage3d(bitmap.clone(), transform.clone())
                }
                Command::DrawRect { color, matrix } => self.draw_rect(*color, *matrix),
                Command::DrawLine { color, matrix } => self.draw_line(*color, *matrix),
                Command::DrawLineRect { color, matrix } => self.draw_line_rect(*color, *matrix),
                Command::PushMask => self.push_mask(),
                Command::ActivateMask => self.activate_mask(),
                Command::DeactivateMask => self.deactivate_mask(),
                Command::PopMask => self.pop_mask(),
                Command::Blend(commands, blend_mode) => self.blend_ref(commands, blend_mode),
                Command::RenderAlphaMask {
                    maskee_commands,
                    mask_commands,
                } => self.render_alpha_mask_ref(maskee_commands, mask_commands),
            }
        }
    }

    fn blend_ref(&mut self, commands: &CommandList, blend_mode: &RenderBlendMode) {
        let target_layer = if let RenderBlendMode::Builtin(BlendMode::Layer) = blend_mode {
            LayerRef::Current
        } else {
            match self.nearest_layer {
                LayerRef::Current => LayerRef::Parent(self.target),
                layer => layer,
            }
        };
        let blend_type = BlendType::from(blend_mode.clone());
        // We currently do not support shader blends in masks. In order not to
        // break other parts of the scene, we just fall back to a normal blend.
        //
        // TODO Add support for shader blends in masks.
        let is_shader_blend_in_mask =
            self.mask_state.count > 0 && matches!(blend_type, BlendType::Shader(_));
        let blend_type = if is_shader_blend_in_mask {
            BlendType::Trivial(TrivialBlend::Normal)
        } else {
            blend_type
        };

        let clear_color = blend_type.default_color();
        let region = self.layer_region(|| {
            // A PixelBender shader may change any pixel, and so may a layer
            // that does not start out transparent.
            if matches!(blend_type, BlendType::Shader(_)) || clear_color != wgpu::Color::TRANSPARENT
            {
                ContentBounds::Unknown
            } else {
                content_bounds(commands)
            }
        });
        let Some(region) = region else {
            return;
        };
        let surface = self.layer_surface();

        if matches!(blend_type, BlendType::Complex(_) | BlendType::Shader(_))
            || matches!(target_layer, LayerRef::Parent(_))
        {
            self.flush_current();
        }

        let sub_target = surface.draw_commands_in(
            region,
            RenderTargetMode::FreshWithColor(clear_color),
            self.descriptors,
            self.meshes,
            commands,
            self.staging_belt,
            self.chunk_buffers,
            self.draw_encoder,
            target_layer,
            self.texture_pool,
        );
        sub_target.ensure_cleared(self.draw_encoder);

        match blend_type {
            BlendType::Trivial(blend_mode) => {
                let transform = Transform {
                    matrix: region_matrix(region),
                    tz: 0.0,
                    color_transform: Default::default(),
                    perspective_projection: None,
                };
                let texture = sub_target.take_color_texture();
                let bind_group = self
                    .descriptors
                    .device
                    .create_bind_group(&wgpu::BindGroupDescriptor {
                        layout: &self.descriptors.bind_layouts.bitmap,
                        entries: &[
                            wgpu::BindGroupEntry {
                                binding: 0,
                                resource: wgpu::BindingResource::TextureView(texture.view()),
                            },
                            wgpu::BindGroupEntry {
                                binding: 1,
                                resource: wgpu::BindingResource::Sampler(
                                    self.descriptors.bitmap_samplers.get_sampler(false, false),
                                ),
                            },
                        ],
                        label: None,
                    });
                self.add_to_current(
                    &transform,
                    &mut None,
                    DrawVertices::PosUvQuad,
                    |draw_offsets| DrawCommand::RenderTexture {
                        _texture: Some(texture),
                        binds: bind_group,
                        draw_offsets,
                        blend_mode,
                        render_stage3d: false,
                    },
                );
                self.flush_current();
            }
            blend_type => {
                self.flush_current();
                let chunk_blend_mode = match blend_type {
                    BlendType::Complex(complex) => ChunkBlendMode::Complex(complex),
                    BlendType::Shader(shader) => ChunkBlendMode::Shader(shader),
                    _ => unreachable!(),
                };
                let chunk = Chunk::Blend {
                    texture: sub_target.take_color_texture(),
                    region,
                    blend_mode: chunk_blend_mode,
                    needs_stencil: self.mask_state.count > 0,
                };
                self.surface.execute_chunk(
                    self.target,
                    chunk,
                    self.render_mask_state,
                    self.descriptors,
                    self.staging_belt,
                    self.chunk_buffers,
                    self.draw_encoder,
                    self.nearest_layer,
                    self.texture_pool,
                    !self.surface.uses_regions(),
                );
                self.needs_stencil = self.mask_state.count > 0;
            }
        }
    }

    /// OpenHero patch: draws a part of a texture that is neither turned nor
    /// resized, such as a letter. Those that follow each other with the same
    /// texture and color share one draw call. `uv` and the square at `x`, `y`
    /// are given as left, right, top and bottom.
    fn render_flat_picture(
        &mut self,
        texture: &crate::Texture,
        binds: &wgpu::BindGroup,
        color: &ColorTransform,
        [left, right, top, bottom]: [f32; 4],
        [u0, u1, v0, v1]: [f32; 4],
    ) {
        let vertices = &[
            PosUvVertex::new(left, top, u0, v0, 1.0),
            PosUvVertex::new(right, top, u1, v0, 1.0),
            PosUvVertex::new(right, bottom, u1, v1, 1.0),
            PosUvVertex::new(left, bottom, u0, v1, 1.0),
        ];
        let vertices = bytemuck::cast_slice(vertices);
        if self.pictures.as_ref() == Some(color)
            && let Some(DrawCommand::RenderTexture {
                binds: last,
                draw_offsets,
                ..
            }) = self.current.last_mut()
            && last == binds
            && (self.chunk_buffer_builder).add_quad(&self.descriptors.quad, draw_offsets, vertices)
        {
            return;
        }
        self.add_to_current(
            &Transform {
                color_transform: *color,
                ..Default::default()
            },
            &mut None,
            DrawVertices::FirstOfQuads(vertices),
            |draw_offsets| DrawCommand::RenderTexture {
                _texture: Some(PoolOrArcTexture::Manual((
                    texture.texture.clone(),
                    texture.view.clone(),
                ))),
                binds: binds.clone(),
                draw_offsets,
                blend_mode: TrivialBlend::Normal,
                render_stage3d: false,
            },
        );
        self.pictures = Some(*color);
    }

    fn push_command(&mut self, command: DrawCommand) {
        self.pictures = None;
        if let Some(existing) = self.current.last_mut()
            && existing.try_merge(&command)
        {
            return;
        }
        self.current.push(command);
    }

    fn add_to_current(
        &mut self,
        transform: &Transform,
        instance: &mut Option<u32>,
        vertices: DrawVertices,
        command_builder: impl FnOnce(DrawOffsets) -> DrawCommand,
    ) {
        let result = match *instance {
            Some(existing) => Ok(existing),
            None => self.chunk_buffer_builder.add_transform(transform),
        };
        let result = match result {
            Ok(new_instance) => {
                *instance = Some(new_instance);
                self.chunk_buffer_builder
                    .add_draw(&self.descriptors.quad, new_instance, vertices)
            }
            Err(e) => Err((e, vertices)),
        };

        match result {
            Ok(offsets) => {
                self.push_command(command_builder(offsets));
            }
            Err((_, vertices)) => {
                self.flush_current();
                // The transform may already have been written to the old builder, but it's not valid
                // in the new one - so we must write it again.
                let new_instance = self
                    .chunk_buffer_builder
                    .add_transform(transform)
                    .expect("Buffer must be able to fit a new transform, it was just emptied");
                *instance = Some(new_instance);
                let offsets = self
                    .chunk_buffer_builder
                    .add_draw(&self.descriptors.quad, new_instance, vertices)
                    .expect("Buffer must be able to fit a new thing, it was just emptied");
                self.push_command(command_builder(offsets));
            }
        }
    }
}

impl CommandHandler for WgpuCommandHandler<'_, '_, '_> {
    fn blend(&mut self, commands: CommandList, blend_mode: RenderBlendMode) {
        self.blend_ref(&commands, &blend_mode);
    }

    fn render_bitmap(
        &mut self,
        bitmap: BitmapHandle,
        mut transform: Transform,
        smoothing: bool,
        pixel_snapping: PixelSnapping,
        region: PixelRegion,
    ) {
        let texture = as_texture(&bitmap);

        pixel_snapping.apply(&mut transform.matrix);
        let matrix = transform.matrix;
        let is_flat = (matrix.a, matrix.b, matrix.c, matrix.d) == (1.0, 0.0, 0.0, 1.0)
            && transform.tz == 0.0
            && transform.perspective_projection.is_none();
        transform.matrix *= Matrix::scale(region.width() as f32, region.height() as f32);

        let binds = texture.bind_group(
            false,
            smoothing,
            &self.descriptors.device,
            &self.descriptors.bind_layouts.bitmap,
            bitmap.clone(),
            &self.descriptors.bitmap_samplers,
        );

        let command_builder = |draw_offsets| DrawCommand::RenderTexture {
            _texture: Some(PoolOrArcTexture::Manual((
                texture.texture.clone(),
                texture.view.clone(),
            ))),
            binds: binds.bind_group.clone(),
            draw_offsets,
            blend_mode: TrivialBlend::Normal,
            render_stage3d: false,
        };

        let texture_width = texture.texture.width();
        let texture_height = texture.texture.height();

        if region.x_min == 0
            && region.y_min == 0
            && region.width() == texture_width
            && region.height() == texture_height
        {
            // Special case "full texture" so that we can merge subsequent draw calls
            self.add_to_current(
                &transform,
                &mut None,
                DrawVertices::PosUvQuad,
                command_builder,
            );
        } else {
            let (u0, u1, v0, v1) = (
                region.x_min as f32 / texture_width as f32,
                region.x_max as f32 / texture_width as f32,
                region.y_min as f32 / texture_height as f32,
                region.y_max as f32 / texture_height as f32,
            );
            if is_flat {
                let (x, y) = (matrix.tx.to_pixels() as f32, matrix.ty.to_pixels() as f32);
                let (right, bottom) = (x + region.width() as f32, y + region.height() as f32);
                self.render_flat_picture(
                    texture,
                    &binds.bind_group,
                    &transform.color_transform,
                    [x, right, y, bottom],
                    [u0, u1, v0, v1],
                );
                return;
            }
            let vertices = &[
                PosUvVertex::new(0.0, 0.0, u0, v0, 1.0),
                PosUvVertex::new(1.0, 0.0, u1, v0, 1.0),
                PosUvVertex::new(1.0, 1.0, u1, v1, 1.0),
                PosUvVertex::new(0.0, 1.0, u0, v1, 1.0),
            ];
            self.add_to_current(
                &transform,
                &mut None,
                DrawVertices::CustomPosUvQuad(bytemuck::cast_slice(vertices)),
                command_builder,
            );
        };
    }

    fn render_stage3d(&mut self, bitmap: BitmapHandle, mut transform: Transform) {
        {
            let texture = as_texture(&bitmap);
            transform.matrix *= Matrix::scale(
                texture.texture.width() as f32,
                texture.texture.height() as f32,
            );
        }
        let texture = as_texture(&bitmap);

        let binds = texture.bind_group(
            false,
            false,
            &self.descriptors.device,
            &self.descriptors.bind_layouts.bitmap,
            bitmap.clone(),
            &self.descriptors.bitmap_samplers,
        );
        self.add_to_current(
            &transform,
            &mut None,
            DrawVertices::PosUvQuad,
            |draw_offsets| DrawCommand::RenderTexture {
                _texture: Some(PoolOrArcTexture::Manual((
                    texture.texture.clone(),
                    texture.view.clone(),
                ))),
                draw_offsets,
                blend_mode: TrivialBlend::Normal,
                render_stage3d: true,
                binds: binds.bind_group.clone(),
            },
        );
    }

    fn render_shape(&mut self, shape: ShapeHandle, transform: Transform) {
        let mesh = as_mesh(&shape);
        let mut instance = None;
        for draw in &mesh.draws {
            let indices = if self.mask_state.mode != MaskMode::DrawMaskStencil
                && self.mask_state.mode != MaskMode::ClearMaskStencil
            {
                draw.indices.clone()
            } else {
                // Omit strokes when drawing a mask stencil.
                draw.mask_indices.clone()
            };
            if indices.is_empty() {
                continue;
            }

            let vertices = DrawVertices::CustomBuffers {
                vertex_buffer: mesh.vertex_buffer.clone(),
                vertex_range: draw.vertices.clone(),
                index_buffer: mesh.index_buffer.clone(),
                indices,
            };
            match &draw.draw_type {
                DrawType::Color => {
                    self.add_to_current(&transform, &mut instance, vertices, |draw_offsets| {
                        DrawCommand::DrawColor { draw_offsets }
                    });
                }
                DrawType::Gradient { bind_group } => {
                    self.add_to_current(&transform, &mut instance, vertices, |draw_offsets| {
                        DrawCommand::RenderGradient {
                            bind_group: bind_group.clone(),
                            draw_offsets,
                        }
                    });
                }
                DrawType::Bitmap { binds } => {
                    self.add_to_current(&transform, &mut instance, vertices, |draw_offsets| {
                        DrawCommand::RenderTexture {
                            _texture: None,
                            binds: binds.bind_group.clone(),
                            blend_mode: TrivialBlend::Normal,
                            render_stage3d: false,
                            draw_offsets,
                        }
                    });
                }
            }
        }
    }

    fn draw_rect(&mut self, color: Color, matrix: Matrix) {
        self.add_to_current(
            &Transform {
                matrix,
                tz: 0.0,
                color_transform: ColorTransform::multiply_from(color),
                perspective_projection: None,
            },
            &mut None,
            DrawVertices::PosColorQuad,
            |draw_offsets| DrawCommand::DrawColor { draw_offsets },
        );
    }

    fn draw_line(&mut self, color: Color, mut matrix: Matrix) {
        if self.emulate_lines {
            let mut cl = CommandList::new();
            emulate_line(&mut cl, color, matrix);
            cl.execute(self);
        } else {
            matrix.tx += Twips::HALF_PX;
            matrix.ty += Twips::HALF_PX;
            self.add_to_current(
                &Transform {
                    matrix,
                    tz: 0.0,
                    color_transform: ColorTransform::multiply_from(color),
                    perspective_projection: None,
                },
                &mut None,
                DrawVertices::Line,
                |draw_offsets| DrawCommand::DrawLine { draw_offsets },
            );
        }
    }

    fn draw_line_rect(&mut self, color: Color, mut matrix: Matrix) {
        if self.emulate_lines {
            let mut cl = CommandList::new();
            emulate_line_rect(&mut cl, color, matrix);
            cl.execute(self);
        } else {
            matrix.tx += Twips::HALF_PX;
            matrix.ty += Twips::HALF_PX;
            self.add_to_current(
                &Transform {
                    matrix,
                    tz: 0.0,
                    color_transform: ColorTransform::multiply_from(color),
                    perspective_projection: None,
                },
                &mut None,
                DrawVertices::RectLine,
                |draw_offsets| DrawCommand::DrawLine { draw_offsets },
            );
        }
    }

    fn push_mask(&mut self) {
        self.needs_stencil = true;
        self.mask_state.push_mask();
        self.push_command(DrawCommand::SetMask(self.mask_state));
    }

    fn activate_mask(&mut self) {
        self.needs_stencil = true;
        self.mask_state.activate_mask();
        self.push_command(DrawCommand::SetMask(self.mask_state));
    }

    fn deactivate_mask(&mut self) {
        self.needs_stencil = true;
        self.mask_state.deactivate_mask();
        self.push_command(DrawCommand::SetMask(self.mask_state));
    }

    fn pop_mask(&mut self) {
        self.needs_stencil = true;
        self.mask_state.pop_mask();
        self.push_command(DrawCommand::SetMask(self.mask_state));
    }

    fn render_alpha_mask(&mut self, maskee_commands: CommandList, mask_commands: CommandList) {
        self.render_alpha_mask_ref(&maskee_commands, &mask_commands);
    }
}

impl WgpuCommandHandler<'_, '_, '_> {
    fn render_alpha_mask_ref(&mut self, maskee_commands: &CommandList, mask_commands: &CommandList) {
        // OpenHero patch: only pixels that both layers color are drawn.
        let region = self.layer_region(|| {
            content_bounds(maskee_commands).intersection(content_bounds(mask_commands))
        });
        let Some(region) = region else {
            return;
        };
        let surface = self.layer_surface();

        let maskee = surface.draw_commands_in(
            region,
            RenderTargetMode::FreshWithColor(wgpu::Color::TRANSPARENT),
            self.descriptors,
            self.meshes,
            maskee_commands,
            self.staging_belt,
            self.chunk_buffers,
            self.draw_encoder,
            LayerRef::None,
            self.texture_pool,
        );
        maskee.ensure_cleared(self.draw_encoder);
        let matrix = region_matrix(region);
        let maskee = maskee.take_color_texture();

        let mask = surface.draw_commands_in(
            region,
            RenderTargetMode::FreshWithColor(wgpu::Color::TRANSPARENT),
            self.descriptors,
            self.meshes,
            mask_commands,
            self.staging_belt,
            self.chunk_buffers,
            self.draw_encoder,
            LayerRef::None,
            self.texture_pool,
        );
        mask.ensure_cleared(self.draw_encoder);
        let mask = mask.take_color_texture();

        let binds = self
            .descriptors
            .device
            .create_bind_group(&wgpu::BindGroupDescriptor {
                layout: &self.descriptors.bind_layouts.alpha_mask,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: wgpu::BindingResource::TextureView(maskee.view()),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::TextureView(mask.view()),
                    },
                    wgpu::BindGroupEntry {
                        binding: 2,
                        resource: wgpu::BindingResource::Sampler(
                            self.descriptors.bitmap_samplers.get_sampler(false, false),
                        ),
                    },
                ],
                label: None,
            });

        self.add_to_current(
            &Transform {
                matrix,
                tz: 0.0,
                color_transform: Default::default(),
                perspective_projection: None,
            },
            &mut None,
            DrawVertices::PosQuad,
            |draw_offsets| DrawCommand::RenderAlphaMask {
                maskee,
                mask,
                binds,
                draw_offsets,
            },
        );
        self.flush_current();
    }
}
