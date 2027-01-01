use crate::buffer_builder::BufferBuilder;
use crate::buffer_pool::{BufferPool, TexturePool};
use crate::context3d::WgpuContext3D;
use crate::filters::FilterSource;
use crate::frame_parts::passes_of;
use crate::mesh::{BitmapRef, CommonGradient, Mesh, PendingDraw, as_mesh};
use crate::pixel_bender::{ShaderMode, run_pixelbender_shader_impl};
use crate::surface::buffers::ChunkBuffers;
pub use crate::surface::damage::{DrawnParts, MAX_PARTS};
use crate::surface::damage::{Run, common_runs};
use crate::surface::mask::{MaskMode, MaskState};
use crate::surface::region::{
    ContentBounds, drawn_bounds, has_layer_in_mask_shape, has_shader_blend, needs_whole_stage,
    regions_enabled,
};
use crate::surface::{LayerRef, Surface};
use crate::target::{MaybeOwnedBuffer, TextureTarget};
use crate::target::{RenderTargetFrame, TextureBufferInfo};
use crate::utils::{BufferDimensions, run_copy_pipeline};
use crate::{
    Descriptors, Error, QueueSyncHandle, RenderTarget, SwapChainTarget, Texture, as_texture,
    format_list, get_backend_names,
};
use image::imageops::FilterType;
use ruffle_render::backend::{
    BitmapCacheEntry, Context3D, Context3DProfile, PixelBenderOutput, PixelBenderTarget,
};
use ruffle_render::backend::{RenderBackend, ShapeHandle, ViewportDimensions};
use ruffle_render::bitmap::{
    Bitmap, BitmapFormat, BitmapHandle, BitmapSource, PixelRegion, RgbaBufRead, SyncHandle,
};
use ruffle_render::commands::{Command, CommandList};
use ruffle_render::error::Error as BitmapError;
use ruffle_render::filters::Filter;
use ruffle_render::pixel_bender::{PixelBenderShader, PixelBenderShaderHandle};
use ruffle_render::pixel_bender_support::PixelBenderShaderArgument;
use ruffle_render::quality::StageQuality;
use ruffle_render::shape_utils::DistilledShape;
use ruffle_render::tessellator::ShapeTessellator;
use std::any::Any;
use std::borrow::Cow;
use std::cell::Cell;
use std::num::NonZeroU32;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use swf::Color;
use tracing::instrument;
use wgpu::SubmissionIndex;
use wgpu_profiler::{GpuProfiler, GpuProfilerSettings};

/// Creates a wgpu instance with Ruffle's required configuration.
///
/// This disables indirect call validation because wgpu's validation runs a compute
/// shader that uses `array<u32>`, which requires the `DYNAMIC_ARRAY_SIZE` feature.
/// However, wgpu runs this shader without first checking if the device supports
/// that feature, causing device creation to fail on GPUs that lack it.
/// Since Ruffle doesn't use indirect draws, disabling this validation has no
/// functional impact.
///
/// See <https://github.com/gfx-rs/wgpu/issues/8799>
pub fn create_wgpu_instance(
    backends: wgpu::Backends,
    backend_options: wgpu::BackendOptions,
    display: Option<Box<dyn wgpu::wgt::WgpuHasDisplayHandle>>,
) -> wgpu::Instance {
    let descriptor = match display {
        Some(display) => wgpu::InstanceDescriptor::new_with_display_handle(display),
        None => wgpu::InstanceDescriptor::new_without_display_handle(),
    };
    wgpu::Instance::new(wgpu::InstanceDescriptor {
        backends,
        flags: wgpu::InstanceFlags::default()
            .difference(wgpu::InstanceFlags::VALIDATION_INDIRECT_CALL)
            .with_env(),
        backend_options,
        ..descriptor
    })
}

/// OpenHero patch: how much of the picture a frame drew. See
/// `WgpuRenderBackend::take_drawn_frame`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DrawnFrame {
    Full,
    /// Only these rectangles.
    Part(DrawnParts),
}

/// OpenHero patch: why a frame drew the whole picture. See
/// `WgpuRenderBackend::take_full_reason`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum FullReason {
    /// There was no picture yet. A target that does not keep its picture
    /// between frames always answers this.
    NoPicture,
    /// The host asked for it, for example because it wrote into a texture.
    HostRequest,
    /// The size, the quality or another way of drawing changed.
    Settings,
    /// The last frame could not get its output.
    LostOutput,
    /// The background color changed.
    Background,
    /// The host gave a rectangle that lies off the stage, or it gave one while
    /// the frame also uses a texture that was written.
    GivenRect,
    /// The frame has a PixelBender shader blend.
    ShaderBlend,
    /// It cannot be told where a changed command draws. This is so for Stage3D
    /// and for a transform with depth.
    UnknownBounds,
    /// A blend layer or alpha mask changed that is part of a mask's shape.
    LayerInMaskShape,
    /// The changed commands leave the masks in another state than before.
    MaskOrder,
    /// The rectangles that hold the changes add up to three quarters of the
    /// stage or more.
    MostOfStage,
    /// More textures were written than are remembered.
    ManyTextures,
    /// `set_full_redraw` is on, which also turns off the finer rules.
    OldRules,
}

/// OpenHero patch: what a new frame has to draw.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Damage {
    /// The picture would come out the same.
    Nothing,
    /// Only these rectangles.
    Part(DrawnParts),
    Full(FullReason),
}

/// OpenHero patch: how many written textures are remembered between two frames.
/// With more of them the next frame is drawn in full.
const MAX_WRITTEN_TEXTURES: usize = 256;

/// OpenHero patch: the texture memory cached and filtered pictures may take up
/// within one frame, in bytes.
const OFFSCREEN_POOL_BUDGET: u64 = 256 * 1024 * 1024;

/// OpenHero patch: the longest a frame waits for that memory to come free.
const OFFSCREEN_WAIT_LIMIT: std::time::Duration = std::time::Duration::from_secs(1);

/// OpenHero patch: the bytes per stage pixel that the frame's texture pool may
/// hold in sizes the last frame did not use. It is enough for the textures of
/// one frame of the whole stage with 8 samples a pixel, so drawing a small part
/// does not throw those away.
const IDLE_POOL_BYTES_PER_PIXEL: u64 = 48;

/// OpenHero patch: the least that budget comes to, for a small stage.
const IDLE_POOL_MIN_BUDGET: u64 = 64 * 1024 * 1024;

pub struct WgpuRenderBackend<T: RenderTarget> {
    pub(crate) descriptors: Arc<Descriptors>,
    target: T,
    surface: Surface,
    meshes: Vec<Mesh>,
    shape_tessellator: ShapeTessellator,
    // This is currently unused - we just store it to report in
    // `get_viewport_dimensions`
    viewport_scale_factor: f64,
    texture_pool: TexturePool,
    offscreen_texture_pool: TexturePool,
    /// OpenHero patch: how much `offscreen_texture_pool` may hold within one
    /// frame before it is emptied. See `trim_offscreen_pool`.
    offscreen_pool_budget: u64,
    /// The most `offscreen_texture_pool` has held at once.
    offscreen_pool_peak: u64,
    pub(crate) offscreen_buffer_pool: Arc<BufferPool<wgpu::Buffer, BufferDimensions>>,
    active_frame: ActiveFrame,
    profiler: GpuProfiler,
    /// Per-backend Scaleform additive-blend alpha preservation (FA-41).
    scaleform_add_keeps_alpha: bool,
    /// Optional per-frame scissor damage rect `[x, y, w, h]` in physical pixels (RP-02).
    damage_rect: Option<[u32; 4]>,
    /// OpenHero patch: what the target holds now, or `None` when the next
    /// frame has to be drawn whatever it is. Anything that changes how commands
    /// are drawn clears it (`drop_drawn_frame`).
    drawn_frame: Option<(Color, CommandList)>,
    /// OpenHero patch: why `drawn_frame` is `None`.
    dropped_for: FullReason,
    /// OpenHero patch: the textures that were written since `drawn_frame` was
    /// drawn or found unchanged. See `note_written`.
    written_textures: Vec<BitmapRef>,
    /// OpenHero patch: why the last drawn frame was a full one, until it is
    /// taken.
    full_reason: Option<FullReason>,
    /// OpenHero patch: whether the last `submit_frame` drew.
    frame_was_drawn: bool,
    /// OpenHero patch: what the last drawn frame covered, until it is taken.
    drawn_part: Option<DrawnFrame>,
    /// OpenHero patch: where the next drawn frame notes when the GPU began and
    /// finished it. See `time_next_frame`.
    frame_timer: Option<wgpu::QuerySet>,
    /// OpenHero patch: whether a frame may use targets smaller than the stage.
    /// See `set_full_redraw`.
    uses_regions: bool,
}

impl WgpuRenderBackend<SwapChainTarget> {
    #[cfg(target_family = "wasm")]
    pub async fn for_canvas(
        canvas: web_sys::HtmlCanvasElement,
        webgpu: bool,
    ) -> Result<Self, Error> {
        let backends = if webgpu {
            wgpu::Backends::BROWSER_WEBGPU
        } else {
            wgpu::Backends::GL
        };
        let instance = create_wgpu_instance(
            backends,
            wgpu::BackendOptions {
                gl: wgpu::GlBackendOptions {
                    // See <https://github.com/gfx-rs/wgpu/releases/tag/v25.0.0>
                    fence_behavior: wgpu::GlFenceBehavior::AutoFinish,
                    ..Default::default()
                },
                ..Default::default()
            },
            None,
        );
        let surface = instance.create_surface(wgpu::SurfaceTarget::Canvas(canvas))?;
        let (adapter, device, queue) = request_adapter_and_device(
            backends,
            &instance,
            Some(&surface),
            wgpu::PowerPreference::HighPerformance,
        )
        .await?;
        let descriptors = Descriptors::new(instance, adapter, device, queue);
        let target =
            SwapChainTarget::new(surface, &descriptors.adapter, (1, 1), &descriptors.device);
        Self::new(Arc::new(descriptors), target)
    }

    /// # Safety
    ///  See [`wgpu::SurfaceTargetUnsafe`] variants for safety requirements.
    ///
    /// Since wgpu 29, a display handle is needed at instance creation time:
    /// pass one via `display`, or make sure the `window` target carries a raw
    /// display handle (note that `SurfaceTargetUnsafe::from_window` does not
    /// provide one). Prefer passing `display` - some backends (e.g. GL via
    /// EGL) select their platform when the instance is created, before the
    /// target's display handle is seen.
    #[cfg(not(target_family = "wasm"))]
    pub unsafe fn for_window_unsafe(
        window: wgpu::SurfaceTargetUnsafe,
        size: (u32, u32),
        backend: wgpu::Backends,
        power_preference: wgpu::PowerPreference,
        display: Option<Box<dyn wgpu::wgt::WgpuHasDisplayHandle>>,
    ) -> Result<Self, Error> {
        if wgpu::Backends::SECONDARY.contains(backend) {
            tracing::warn!(
                "{} graphics backend support may not be fully supported.",
                format_list(&get_backend_names(backend), "and")
            );
        }
        let instance = create_wgpu_instance(backend, wgpu::BackendOptions::default(), display);
        let surface = unsafe { instance.create_surface_unsafe(window)? };
        let (adapter, device, queue) = futures::executor::block_on(request_adapter_and_device(
            backend,
            &instance,
            Some(&surface),
            power_preference,
        ))?;
        let descriptors = Descriptors::new(instance, adapter, device, queue);
        let target = SwapChainTarget::new(surface, &descriptors.adapter, size, &descriptors.device);
        Self::new(Arc::new(descriptors), target)
    }

    /// # Safety
    ///  See [`wgpu::SurfaceTargetUnsafe`] variants for safety requirements.
    #[cfg(not(target_family = "wasm"))]
    pub unsafe fn recreate_surface_unsafe(
        &mut self,
        window: wgpu::SurfaceTargetUnsafe,
        size: (u32, u32),
    ) -> Result<(), Error> {
        let descriptors = &self.descriptors;
        let surface = unsafe { descriptors.wgpu_instance.create_surface_unsafe(window)? };
        self.target =
            SwapChainTarget::new(surface, &descriptors.adapter, size, &descriptors.device);
        Ok(())
    }
}

#[cfg(not(target_family = "wasm"))]
impl WgpuRenderBackend<crate::target::TextureTarget> {
    pub fn for_offscreen(
        size: (u32, u32),
        backend: wgpu::Backends,
        power_preference: wgpu::PowerPreference,
    ) -> Result<Self, Error> {
        if wgpu::Backends::SECONDARY.contains(backend) {
            tracing::warn!(
                "{} graphics backend support may not be fully supported.",
                format_list(&get_backend_names(backend), "and")
            );
        }
        let instance = create_wgpu_instance(backend, wgpu::BackendOptions::default(), None);
        let (adapter, device, queue) = futures::executor::block_on(request_adapter_and_device(
            backend,
            &instance,
            None,
            power_preference,
        ))?;
        let descriptors = Descriptors::new(instance, adapter, device, queue);
        let target = crate::target::TextureTarget::new(&descriptors.device, size)?;
        Self::new(Arc::new(descriptors), target)
    }

    pub fn capture_frame(&self) -> Option<image::RgbaImage> {
        use crate::utils::buffer_to_image;
        if let Some(buffer) = &self.target.buffer {
            let (buffer, dimensions) = buffer.buffer.inner();
            Some(buffer_to_image(
                &self.descriptors.device,
                buffer,
                dimensions,
                None,
                self.target.size,
            ))
        } else {
            None
        }
    }

    pub fn capture_frame_into(&self, out: &mut Vec<u8>, premultiplied: bool) -> Option<(u32, u32)> {
        use crate::utils::buffer_into_vec;
        let buffer = self.target.buffer.as_ref()?;
        let (buffer, dimensions) = buffer.buffer.inner();
        buffer_into_vec(
            &self.descriptors.device,
            buffer,
            dimensions,
            None,
            out,
            premultiplied,
        );
        Some((self.target.size.width, self.target.size.height))
    }
}

impl<T: RenderTarget> WgpuRenderBackend<T> {
    /// OpenHero patch: has the next frame that is drawn write the GPU's time
    /// to queries 0 and 1 of `timer`, as it begins and once it is finished. The
    /// marks go in with the frame's own commands, so what the CPU does to
    /// prepare it is not counted.
    pub fn time_next_frame(&mut self, timer: Option<wgpu::QuerySet>) {
        self.frame_timer = timer;
    }

    /// Whether the timer given last is still waiting for a frame.
    pub fn is_frame_timer_waiting(&self) -> bool {
        self.frame_timer.is_some()
    }

    /// OpenHero patch: with `full`, a frame and its blend layers are drawn into
    /// textures of the size of the stage, as Ruffle does. Otherwise they only
    /// cover what is drawn. The environment variable `OPENHERO_HUD_FULL_REDRAW`
    /// sets how a backend starts out. The picture is the same either way.
    ///
    /// With `full`, a written texture and a change inside a mask also make the
    /// next frame draw the whole picture.
    pub fn set_full_redraw(&mut self, full: bool) {
        self.uses_regions = !full;
        self.drop_drawn_frame(FullReason::Settings);
    }

    /// OpenHero patch: why the last drawn frame drew the whole picture, or
    /// `None` when it drew a part or the reason was already taken. Like
    /// `take_drawn_frame`, it only tells about the latest drawn frame.
    pub fn take_full_reason(&mut self) -> Option<FullReason> {
        self.full_reason.take()
    }

    /// OpenHero patch: has the next frame draw the whole picture.
    fn drop_drawn_frame(&mut self, reason: FullReason) {
        self.drawn_frame = None;
        self.dropped_for = reason;
        self.written_textures.clear();
    }

    /// OpenHero patch: remembers that the texture of `handle` gets new pixels,
    /// so that the next frame draws everything again that uses it. A host that
    /// writes into a texture itself calls this, and `Player::ask_for_frame`.
    pub fn note_written(&mut self, handle: &BitmapHandle) {
        // The next frame draws everything already.
        if self.drawn_frame.is_none() {
            return;
        }
        if !self.uses_regions {
            self.drop_drawn_frame(FullReason::OldRules);
        } else if self.written_textures.iter().any(|w| w.names(handle)) {
            // It is known already.
        } else if self.written_textures.len() < MAX_WRITTEN_TEXTURES {
            self.written_textures.push(BitmapRef::new(handle));
        } else {
            self.drop_drawn_frame(FullReason::ManyTextures);
        }
    }

    /// OpenHero patch: what has to be drawn so that the target shows
    /// `commands`. `given` is the rectangle the host gave for this frame.
    fn frame_damage(
        &self,
        clear: Color,
        commands: &CommandList,
        given: Option<[u32; 4]>,
    ) -> Damage {
        let Some((drawn_clear, drawn)) = &self.drawn_frame else {
            return Damage::Full(self.dropped_for);
        };
        if *drawn_clear != clear {
            return Damage::Full(FullReason::Background);
        }
        let (width, height) = (self.target.width(), self.target.height());
        let is_unchanged = || drawn.draws_the_same(commands);

        if !self.uses_regions {
            if is_unchanged() {
                return Damage::Nothing;
            }
            let part = match given {
                Some(rect) => clamp_damage_rect(rect, width, height),
                None => compute_damage_rect(drawn, commands, width, height),
            };
            return part.map_or(Damage::Full(FullReason::OldRules), |rect| {
                Damage::Part(DrawnParts::one(rect))
            });
        }

        if let Some(rect) = given {
            // The host speaks for the commands it changed. It does not know
            // which textures the movie wrote.
            let mut shown = Vec::new();
            if written_bounds(commands, &self.written_textures, &mut shown).is_err()
                || !shown.is_empty()
            {
                return Damage::Full(FullReason::GivenRect);
            }
            if is_unchanged() {
                return Damage::Nothing;
            }
            return clamp_damage_rect(rect, width, height)
                .map_or(Damage::Full(FullReason::GivenRect), |rect| {
                    Damage::Part(DrawnParts::one(rect))
                });
        }
        changed_area(drawn, commands, &self.written_textures, width, height)
    }

    /// OpenHero patch: how much of the picture was drawn since this was asked
    /// last, or `None` when no frame was drawn.
    pub fn take_drawn_frame(&mut self) -> Option<DrawnFrame> {
        self.drawn_part.take()
    }

    /// OpenHero patch: whether the frame and everything it is made of can be
    /// drawn with `count` samples a pixel. Every device has 1 and 4. Any other
    /// count needs a feature the device was made with, besides an adapter that
    /// knows it.
    pub fn supports_sample_count(&self, count: u32) -> bool {
        matches!(count, 1 | 4)
            || (self
                .descriptors
                .device
                .features()
                .contains(wgpu::Features::TEXTURE_ADAPTER_SPECIFIC_FORMAT_FEATURES)
                && [
                    self.target.format(),
                    wgpu::TextureFormat::Rgba8Unorm,
                    wgpu::TextureFormat::Stencil8,
                ]
                .into_iter()
                .all(|format| {
                    crate::utils::supported_sample_count(&self.descriptors.adapter, count, format)
                        == count
                }))
    }

    pub fn new(descriptors: Arc<Descriptors>, target: T) -> Result<Self, Error> {
        if target.width() > descriptors.limits.max_texture_dimension_2d
            || target.height() > descriptors.limits.max_texture_dimension_2d
        {
            return Err(format!(
                "Render target texture cannot be larger than {}px on either dimension (requested {} x {})",
                descriptors.limits.max_texture_dimension_2d,
                target.width(),
                target.height()
            )
                .into());
        }

        let surface = Surface::new(
            &descriptors,
            StageQuality::Low,
            target.width(),
            target.height(),
            target.format(),
        );

        let offscreen_buffer_pool = BufferPool::new(Box::new(
            |descriptors: &Descriptors, dimensions: &BufferDimensions| {
                descriptors.device.create_buffer(&wgpu::BufferDescriptor {
                    label: None,
                    size: dimensions.size(),
                    usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
                    mapped_at_creation: false,
                })
            },
        ));

        let active_frame = ActiveFrame::new(&descriptors);

        let profiler_settings = GpuProfilerSettings {
            enable_timer_queries: cfg!(feature = "profile-with-tracy"),
            enable_debug_groups: cfg!(feature = "render_debug_labels"),
            ..Default::default()
        };
        #[cfg(feature = "profile-with-tracy")]
        let profiler = GpuProfiler::new_with_tracy_client(
            profiler_settings,
            descriptors.backend,
            &descriptors.device,
            &descriptors.queue,
        )?;
        #[cfg(not(feature = "profile-with-tracy"))]
        let profiler = GpuProfiler::new(&descriptors.device, profiler_settings)?;

        Ok(Self {
            descriptors,
            target,
            surface,
            meshes: Vec::new(),
            shape_tessellator: ShapeTessellator::new(),
            viewport_scale_factor: 1.0,
            texture_pool: TexturePool::new(),
            offscreen_texture_pool: TexturePool::new(),
            offscreen_pool_budget: OFFSCREEN_POOL_BUDGET,
            offscreen_pool_peak: 0,
            offscreen_buffer_pool: Arc::new(offscreen_buffer_pool),
            active_frame,
            profiler,
            scaleform_add_keeps_alpha: false,
            damage_rect: None,
            drawn_frame: None,
            dropped_for: FullReason::NoPicture,
            written_textures: Vec::new(),
            full_reason: None,
            frame_was_drawn: false,
            drawn_part: None,
            frame_timer: None,
            uses_regions: regions_enabled(),
        })
    }

    pub fn set_scaleform_add_keeps_alpha(&mut self, keep_alpha: bool) {
        self.scaleform_add_keeps_alpha = keep_alpha;
        self.drop_drawn_frame(FullReason::Settings);
        self.surface.set_add_keeps_alpha(keep_alpha);
    }

    /// OpenHero patch: empties the offscreen texture pool once it holds more than
    /// its budget. The pool only reuses a texture of exactly the same size, and
    /// cached or filtered pictures each have their own size, so a frame that
    /// first draws a busy page would otherwise keep several textures for every
    /// one of them until it ended. The work so far is submitted and waited for,
    /// because the driver frees a texture only when the GPU is done with it.
    fn trim_offscreen_pool(&mut self) {
        let held = self.offscreen_texture_pool.held_bytes();
        self.offscreen_pool_peak = self.offscreen_pool_peak.max(held);
        if held <= self.offscreen_pool_budget {
            return;
        }
        self.active_frame.submit_direct(&self.descriptors);
        self.offscreen_texture_pool = TexturePool::new();
        self.wait_for_submitted_work();
    }

    /// OpenHero patch: waits until the GPU has done the work submitted so far,
    /// for at most `OFFSCREEN_WAIT_LIMIT`. It asks again and again instead of
    /// using `PollType::Wait`, which keeps every other thread from submitting
    /// until it returns: the game draws on the same device.
    fn wait_for_submitted_work(&self) {
        let done = Arc::new(AtomicBool::new(false));
        let told = done.clone();
        self.descriptors
            .queue
            .on_submitted_work_done(move || told.store(true, Ordering::Release));
        // A browser only runs the callback once this thread is idle.
        if cfg!(target_family = "wasm") {
            return;
        }
        let started = std::time::Instant::now();
        loop {
            if let Err(e) = self.descriptors.device.poll(wgpu::PollType::Poll) {
                tracing::warn!("Could not wait for the offscreen pictures: {e}");
                return;
            }
            if done.load(Ordering::Acquire) {
                return;
            }
            if started.elapsed() > OFFSCREEN_WAIT_LIMIT {
                tracing::warn!("The offscreen pictures are taking too long, going on");
                return;
            }
            std::thread::sleep(std::time::Duration::from_micros(500));
        }
    }

    pub fn scaleform_add_keeps_alpha(&self) -> bool {
        self.scaleform_add_keeps_alpha
    }

    fn register_shape_internal(
        &mut self,
        shape: DistilledShape,
        bitmap_source: &dyn BitmapSource,
        scale: f32,
    ) -> Mesh {
        let shape_id = shape.id;
        let bounds = [
            shape.shape_bounds.x_min.to_pixels() as f32,
            shape.shape_bounds.y_min.to_pixels() as f32,
            shape.shape_bounds.x_max.to_pixels() as f32,
            shape.shape_bounds.y_max.to_pixels() as f32,
        ];
        let lyon_mesh =
            self.shape_tessellator
                .tessellate_shape_with_scale(shape, bitmap_source, scale);
        // OpenHero patch: a stroke can reach outside the bounds the movie gives,
        // and a command is left out by these bounds. So they are taken from
        // what is really drawn.
        let bounds = lyon_mesh
            .draws
            .iter()
            .flat_map(|draw| &draw.vertices)
            .map(|vertex| [vertex.x, vertex.y, vertex.x, vertex.y])
            .reduce(|a, b| {
                [
                    a[0].min(b[0]),
                    a[1].min(b[1]),
                    a[2].max(b[2]),
                    a[3].max(b[3]),
                ]
            })
            .unwrap_or(bounds);

        let mut draws = Vec::with_capacity(lyon_mesh.draws.len());
        let mut uniform_buffer = BufferBuilder::new(
            &self.descriptors.limits,
            self.descriptors.limits.min_uniform_buffer_offset_alignment,
        );
        let mut vertex_buffer = BufferBuilder::new(&self.descriptors.limits, 0);
        let mut index_buffer = BufferBuilder::new(&self.descriptors.limits, 0);
        let mut indices_so_far = 0;
        let mut gradients = Vec::with_capacity(lyon_mesh.gradients.len());

        for gradient in lyon_mesh.gradients {
            gradients.push(CommonGradient::new(
                &self.descriptors,
                gradient,
                &mut uniform_buffer,
            ));
        }

        for draw in lyon_mesh.draws {
            let draw_id = draws.len();
            if let Some(draw) = PendingDraw::new(
                self,
                bitmap_source,
                draw,
                shape_id,
                draw_id,
                &mut vertex_buffer,
                &mut index_buffer,
                &mut indices_so_far,
            ) {
                draws.push(draw);
            }
        }

        let uniform_buffer = uniform_buffer.finish(
            &self.descriptors.device,
            create_debug_label!("Shape {} uniforms", shape_id),
            wgpu::BufferUsages::UNIFORM,
        );
        let vertex_buffer = vertex_buffer.finish(
            &self.descriptors.device,
            create_debug_label!("Shape {} vertices", shape_id),
            wgpu::BufferUsages::VERTEX,
        );
        let index_buffer = index_buffer.finish(
            &self.descriptors.device,
            create_debug_label!("Shape {} indices", shape_id),
            wgpu::BufferUsages::INDEX,
        );

        let draws = draws
            .into_iter()
            .map(|d| d.finish(&self.descriptors, &uniform_buffer, &gradients))
            .collect();

        Mesh {
            draws,
            vertex_buffer,
            index_buffer,
            bounds,
        }
    }

    fn clamp_bitmap(&self, bitmap: &mut Bitmap) -> bool {
        let max_size = self.descriptors.limits.max_texture_dimension_2d;
        if bitmap.width() > max_size || bitmap.height() > max_size {
            let image =
                image::RgbaImage::from_raw(bitmap.width(), bitmap.height(), bitmap.data().to_vec())
                    .expect("Width and height of bitmap must match bitmap data");

            let ratio = bitmap.width() as f32 / bitmap.height() as f32;
            let mut width = bitmap.width();
            let mut height = bitmap.height();
            if width > max_size {
                width = max_size;
                height = (max_size as f32 / ratio) as u32;
            }
            if height > max_size {
                height = max_size;
                width = (max_size as f32 * ratio) as u32;
            }
            let resized = image::imageops::resize(&image, width, height, FilterType::CatmullRom);
            *bitmap = Bitmap::new(width, height, BitmapFormat::Rgba, resized.into_raw());
            true
        } else {
            false
        }
    }

    pub fn descriptors(&self) -> &Arc<Descriptors> {
        &self.descriptors
    }

    pub fn target(&self) -> &T {
        &self.target
    }

    pub fn device(&self) -> &wgpu::Device {
        &self.descriptors.device
    }

    pub fn make_queue_sync_handle(
        &self,
        target: TextureTarget,
        index: Option<SubmissionIndex>,
        destination: BitmapHandle,
        copy_area: PixelRegion,
    ) -> Box<QueueSyncHandle> {
        match target.take_buffer() {
            None => Box::new(QueueSyncHandle::NotCopied {
                handle: destination,
                copy_area,
                descriptors: self.descriptors.clone(),
                pool: self.offscreen_buffer_pool.clone(),
            }),
            Some(TextureBufferInfo {
                buffer: MaybeOwnedBuffer::Borrowed(buffer, copy_dimensions),
                ..
            }) => Box::new(QueueSyncHandle::AlreadyCopied {
                index,
                buffer,
                copy_dimensions,
                descriptors: self.descriptors.clone(),
            }),
            Some(TextureBufferInfo {
                buffer: MaybeOwnedBuffer::Owned(..),
                ..
            }) => unreachable!("Buffer must be Borrowed as it was set to be Borrowed earlier"),
        }
    }
}

impl<T: RenderTarget + 'static> RenderBackend for WgpuRenderBackend<T> {
    fn set_viewport_dimensions(&mut self, dimensions: ViewportDimensions) {
        // Avoid panics from creating 0-sized framebuffers.
        // TODO: find a way to bubble an error when the size is too large
        let width = std::cmp::max(
            std::cmp::min(
                dimensions.width,
                self.descriptors.limits.max_texture_dimension_2d,
            ),
            1,
        );
        let height = std::cmp::max(
            std::cmp::min(
                dimensions.height,
                self.descriptors.limits.max_texture_dimension_2d,
            ),
            1,
        );
        self.target.resize(&self.descriptors.device, width, height);

        self.surface = Surface::new(
            &self.descriptors,
            self.surface.quality(),
            width,
            height,
            self.target.format(),
        );
        self.surface.set_add_keeps_alpha(self.scaleform_add_keeps_alpha);
        self.drop_drawn_frame(FullReason::Settings);

        self.viewport_scale_factor = dimensions.scale_factor;
        self.texture_pool = TexturePool::new();
    }

    fn create_context3d(
        &mut self,
        profile: Context3DProfile,
    ) -> Result<Box<dyn Context3D>, BitmapError> {
        Ok(Box::new(WgpuContext3D::new(
            self.descriptors.clone(),
            profile,
        )))
    }

    fn debug_info(&self) -> Cow<'static, str> {
        let mut result = vec![];
        result.push("Renderer: wgpu".to_string());

        let info = self.descriptors.adapter.get_info();
        result.push(format!("Adapter Backend: {:?}", info.backend));
        result.push(format!("Adapter Name: {:?}", info.name));
        result.push(format!("Adapter Device Type: {:?}", info.device_type));
        result.push(format!("Adapter Driver Name: {:?}", info.driver));
        result.push(format!("Adapter Driver Info: {:?}", info.driver_info));

        let enabled_features = self.descriptors.device.features();
        let available_features = self.descriptors.adapter.features() - enabled_features;
        let current_limits = &self.descriptors.limits;

        result.push(format!("Enabled features: {enabled_features:?}"));
        result.push(format!("Available features: {available_features:?}"));
        result.push(format!("Current limits: {current_limits:?}"));
        result.push(format!("Surface quality: {}", self.surface.quality()));
        result.push(format!("Surface samples: {}", self.surface.sample_count()));
        result.push(format!("Surface size: {:?}", self.surface.size()));

        Cow::Owned(result.join("\n"))
    }

    fn name(&self) -> &'static str {
        if cfg!(target_family = "wasm") {
            let info = self.descriptors.adapter.get_info();
            if info.backend == wgpu::Backend::BrowserWebGpu {
                "webgpu"
            } else {
                "wgpu-webgl"
            }
        } else {
            "wgpu"
        }
    }

    fn set_quality(&mut self, quality: StageQuality) {
        self.surface = Surface::new(
            &self.descriptors,
            quality,
            self.surface.size().width,
            self.surface.size().height,
            self.target.format(),
        );
        self.surface.set_add_keeps_alpha(self.scaleform_add_keeps_alpha);
        self.drop_drawn_frame(FullReason::Settings);
    }

    fn set_scaleform_add_keeps_alpha(&mut self, keep_alpha: bool) {
        self.scaleform_add_keeps_alpha = keep_alpha;
        self.drop_drawn_frame(FullReason::Settings);
        self.surface.set_add_keeps_alpha(keep_alpha);
    }

    fn set_damage_rect(&mut self, rect: Option<[u32; 4]>) {
        self.damage_rect = rect;
    }

    fn frame_was_drawn(&self) -> bool {
        self.frame_was_drawn
    }

    fn invalidate_frame(&mut self) {
        self.drop_drawn_frame(FullReason::HostRequest);
    }

    fn viewport_dimensions(&self) -> ViewportDimensions {
        ViewportDimensions {
            width: self.target.width(),
            height: self.target.height(),
            scale_factor: self.viewport_scale_factor,
        }
    }

    #[instrument(level = "debug", skip_all)]
    fn register_shape(
        &mut self,
        shape: DistilledShape,
        bitmap_source: &dyn BitmapSource,
    ) -> ShapeHandle {
        let mesh = self.register_shape_internal(shape, bitmap_source, 1.0);
        ShapeHandle(Arc::new(mesh))
    }

    #[instrument(level = "debug", skip_all)]
    fn register_shape_with_scale(
        &mut self,
        shape: DistilledShape,
        bitmap_source: &dyn BitmapSource,
        scale: f32,
    ) -> ShapeHandle {
        let mesh = self.register_shape_internal(shape, bitmap_source, scale);
        ShapeHandle(Arc::new(mesh))
    }

    #[instrument(level = "debug", skip_all)]
    fn submit_frame(
        &mut self,
        clear: Color,
        commands: CommandList,
        cache_entries: Vec<BitmapCacheEntry>,
    ) {
        // OpenHero patch: a movie marks its stage for drawing on every frame of
        // its timeline, although most frames of an interface change nothing.
        // The target keeps its picture between frames, so a frame that would
        // draw the same one again is left out. That is also the case when only
        // something off the stage changed, or a texture that is not shown.
        let target_w = self.target.width();
        let target_h = self.target.height();
        let given = self.damage_rect.take();
        // The cached and filtered pictures that come with the frame are written
        // below. Only the places that show them have to be drawn again.
        for entry in &cache_entries {
            self.note_written(&entry.handle);
        }
        let damage = match self.frame_damage(clear, &commands, given) {
            // The movie counts on these pictures being drawn now, even when
            // nothing on the stage shows them yet. One pixel stands in for a
            // frame.
            Damage::Nothing if !cache_entries.is_empty() => {
                Damage::Part(DrawnParts::one([0, 0, 1, 1]))
            }
            damage => damage,
        };
        let wrote_textures = !self.written_textures.is_empty();
        self.written_textures.clear();
        let (effective_damage, full_reason) = match damage {
            Damage::Nothing => {
                if wrote_textures {
                    // No frame follows that would submit this work and let go
                    // of its textures.
                    self.active_frame.submit_direct(&self.descriptors);
                    self.offscreen_texture_pool = TexturePool::new();
                }
                self.drawn_frame = Some((clear, commands));
                self.frame_was_drawn = false;
                return;
            }
            Damage::Part(parts) => (Some(parts), None),
            Damage::Full(reason) => (None, Some(reason)),
        };
        self.frame_was_drawn = true;

        let Some(frame_output) = self.target.get_next_texture() else {
            // Attempt to recreate the swap chain in this case.
            self.target.resize(
                &self.descriptors.device,
                self.target.width(),
                self.target.height(),
            );
            self.drop_drawn_frame(FullReason::LostOutput);
            self.frame_was_drawn = false;
            return;
        };

        self.drawn_part = Some(effective_damage.map_or(DrawnFrame::Full, DrawnFrame::Part));
        self.full_reason = full_reason;

        let frame_timer = self.frame_timer.take();
        if let Some(timer) = &frame_timer {
            self.active_frame.command_encoder.write_timestamp(timer, 0);
        }

        for entry in cache_entries {
            let texture = as_texture(&entry.handle);
            let surface = Surface::new(
                &self.descriptors,
                self.surface.quality(),
                texture.texture.width(),
                texture.texture.height(),
                wgpu::TextureFormat::Rgba8Unorm,
            );
            if entry.filters.is_empty() {
                surface.draw_commands(
                    RenderTargetMode::ExistingWithColor(
                        texture.texture.clone(),
                        wgpu::Color {
                            r: f64::from(entry.clear.r) / 255.0,
                            g: f64::from(entry.clear.g) / 255.0,
                            b: f64::from(entry.clear.b) / 255.0,
                            a: f64::from(entry.clear.a) / 255.0,
                        },
                    ),
                    &self.descriptors,
                    &self.meshes,
                    &entry.commands,
                    &mut self.active_frame.staging_belt,
                    &mut self.active_frame.chunk_buffers,
                    &mut self
                        .profiler
                        .scope("Draw to CAB", &mut self.active_frame.command_encoder),
                    LayerRef::None,
                    &mut self.offscreen_texture_pool,
                );
            } else {
                let mut scope = self
                    .profiler
                    .scope("Filters", &mut self.active_frame.command_encoder);
                // We're relying on there being no impotent filters here,
                // so that we can safely start by using the actual CAB texture.
                // It's guaranteed that at least one filter would have used it and moved the target to something else,
                // letting us safely copy back to it later.
                let mut target = surface.draw_commands(
                    RenderTargetMode::ExistingWithColor(
                        texture.texture.clone(),
                        wgpu::Color {
                            r: f64::from(entry.clear.r) / 255.0,
                            g: f64::from(entry.clear.g) / 255.0,
                            b: f64::from(entry.clear.b) / 255.0,
                            a: f64::from(entry.clear.a) / 255.0,
                        },
                    ),
                    &self.descriptors,
                    &self.meshes,
                    &entry.commands,
                    &mut self.active_frame.staging_belt,
                    &mut self.active_frame.chunk_buffers,
                    &mut scope.scope("Draw to CAB"),
                    LayerRef::None,
                    &mut self.offscreen_texture_pool,
                );
                for filter in entry.filters {
                    self.active_frame.chunk_buffers.parts.make_room(
                        &self.descriptors.device,
                        &mut scope,
                        passes_of(&filter),
                    );
                    target = self.descriptors.filters.apply(
                        &self.descriptors,
                        &mut scope.scope(filter.name()),
                        &mut self.offscreen_texture_pool,
                        &mut self.active_frame.staging_belt,
                        FilterSource::for_entire_texture(target.color_texture()),
                        filter,
                    );
                }
                self.active_frame.chunk_buffers.parts.make_room(
                    &self.descriptors.device,
                    &mut scope,
                    1,
                );
                run_copy_pipeline(
                    &self.descriptors,
                    texture.texture.format(),
                    &texture.texture.create_view(&Default::default()),
                    target.color_view(),
                    target.color_texture().sample_count(),
                    &mut scope.scope("Copy filtered to CAB"),
                );
            }
            // Periodically flush GPU work to prevent OOM when many cache entries
            // accumulate (e.g. when a large container's cacheAsBitmap is skipped
            // but its hundreds of children each have their own bitmap caches).
            self.active_frame.maybe_flush(&self.descriptors);
            self.trim_offscreen_pool();
        }

        self.surface
            .set_uses_regions(self.uses_regions && !has_layer_in_mask_shape(&commands));
        // Each rectangle is a frame of its own that leaves the rest of the
        // picture alone. It has its own target with its own samples and
        // stencil, and it is copied into the picture before the next one
        // begins.
        let rects: Vec<Option<[u32; 4]>> = match &effective_damage {
            Some(parts) => parts.as_slice().iter().copied().map(Some).collect(),
            None => vec![None],
        };
        for rect in rects {
            self.surface.set_damage_rect(rect);
            self.surface.draw_commands_and_copy_to(
                frame_output.view(),
                RenderTargetMode::FreshWithColor(wgpu::Color {
                    r: f64::from(clear.r) / 255.0,
                    g: f64::from(clear.g) / 255.0,
                    b: f64::from(clear.b) / 255.0,
                    a: f64::from(clear.a) / 255.0,
                }),
                &self.descriptors,
                &mut self.active_frame.staging_belt,
                &mut self.active_frame.chunk_buffers,
                &mut self
                    .profiler
                    .scope("Frame commands", &mut self.active_frame.command_encoder),
                &self.meshes,
                &commands,
                LayerRef::None,
                &mut self.texture_pool,
            );
        }
        // A swap chain hands out another texture each time.
        self.drawn_frame = T::KEEPS_PICTURE.then_some((clear, commands));
        self.dropped_for = FullReason::NoPicture;
        self.profiler
            .resolve_queries(&mut self.active_frame.command_encoder);
        if let Some(timer) = &frame_timer {
            self.active_frame.command_encoder.write_timestamp(timer, 1);
        }
        self.active_frame.staging_belt.finish();

        self.active_frame
            .submit_for_target(&self.descriptors, &self.target, frame_output);
        self.offscreen_texture_pool = TexturePool::new();
        if self.uses_regions {
            let pixels = u64::from(target_w) * u64::from(target_h);
            self.texture_pool
                .end_frame((pixels * IDLE_POOL_BYTES_PER_PIXEL).max(IDLE_POOL_MIN_BUDGET));
        }
        self.profiler
            .end_frame()
            .expect("Frame should end successfully");
        let timestamp_period = self.descriptors.queue.get_timestamp_period();
        self.profiler.process_finished_frame(timestamp_period);
    }

    #[instrument(level = "debug", skip_all)]
    fn register_bitmap(&mut self, bitmap: Bitmap<'_>) -> Result<BitmapHandle, BitmapError> {
        let mut bitmap = bitmap.to_rgba();

        self.clamp_bitmap(&mut bitmap);

        let extent = wgpu::Extent3d {
            width: bitmap.width(),
            height: bitmap.height(),
            depth_or_array_layers: 1,
        };

        let texture_label = create_debug_label!("Bitmap");
        let texture = self
            .descriptors
            .device
            .create_texture(&wgpu::TextureDescriptor {
                label: texture_label.as_deref(),
                size: extent,
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Rgba8Unorm,
                view_formats: &[wgpu::TextureFormat::Rgba8Unorm],
                usage: wgpu::TextureUsages::TEXTURE_BINDING
                    | wgpu::TextureUsages::COPY_DST
                    | wgpu::TextureUsages::RENDER_ATTACHMENT
                    | wgpu::TextureUsages::COPY_SRC,
            });

        self.descriptors.queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &texture,
                mip_level: 0,
                origin: Default::default(),
                aspect: wgpu::TextureAspect::All,
            },
            bitmap.data(),
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(4 * extent.width),
                rows_per_image: None,
            },
            extent,
        );

        let handle = BitmapHandle(Arc::new(Texture {
            view: texture.create_view(&Default::default()),
            texture,
            repeating_linear: Default::default(),
            repeating_nearest: Default::default(),
            clamped_linear: Default::default(),
            clamped_nearest: Default::default(),
            copy_count: Cell::new(0),
        }));

        Ok(handle)
    }

    #[instrument(level = "debug", skip_all)]
    fn update_texture(
        &mut self,
        handle: &BitmapHandle,
        bitmap: Bitmap<'_>,
        mut region: PixelRegion,
    ) -> Result<(), BitmapError> {
        if region.width() == 0 || region.height() == 0 {
            // Nothing to do. It's important to bail out now, as the
            // write_texture call panics when the source buffer is of zero size.
            return Ok(());
        }

        self.note_written(handle);
        let texture = as_texture(handle);

        let mut bitmap = bitmap.to_rgba();
        if self.clamp_bitmap(&mut bitmap) {
            // If we're updating a resized texture, just redo the whole thing.
            // We can't trivially map pixel regions as we use a filter to resize.
            region = PixelRegion::for_whole_size(bitmap.width(), bitmap.height());
        }

        let extent = wgpu::Extent3d {
            width: region.width(),
            height: region.height(),
            depth_or_array_layers: 1,
        };

        self.active_frame.submit_direct(&self.descriptors);
        self.descriptors.queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &texture.texture,
                mip_level: 0,
                origin: wgpu::Origin3d {
                    x: region.x_min,
                    y: region.y_min,
                    z: 0,
                },
                aspect: wgpu::TextureAspect::All,
            },
            &bitmap.data()[(region.y_min * texture.texture.width() * 4) as usize
                ..(region.y_max * texture.texture.width() * 4) as usize],
            wgpu::TexelCopyBufferLayout {
                offset: (region.x_min * 4) as wgpu::BufferAddress,
                bytes_per_row: Some(4 * texture.texture.width()),
                rows_per_image: None,
            },
            extent,
        );

        Ok(())
    }

    #[instrument(level = "debug", skip_all)]
    fn render_offscreen(
        &mut self,
        handle: BitmapHandle,
        commands: CommandList,
        quality: StageQuality,
        bounds: PixelRegion,
    ) -> Option<Box<dyn SyncHandle>> {
        self.note_written(&handle);
        let texture = as_texture(&handle);

        let extent = wgpu::Extent3d {
            width: texture.texture.width(),
            height: texture.texture.height(),
            depth_or_array_layers: 1,
        };

        let mut target = TextureTarget {
            size: extent,
            texture: texture.texture.clone(),
            format: wgpu::TextureFormat::Rgba8Unorm,
            buffer: None,
        };

        let frame_output = target
            .get_next_texture()
            .expect("TextureTargetFrame.get_next_texture is infallible");

        let surface = Surface::new(
            &self.descriptors,
            quality,
            texture.texture.width(),
            texture.texture.height(),
            wgpu::TextureFormat::Rgba8Unorm,
        );
        surface.draw_commands_and_copy_to(
            frame_output.view(),
            RenderTargetMode::FreshWithTexture(target.get_texture()),
            &self.descriptors,
            &mut self.active_frame.staging_belt,
            &mut self.active_frame.chunk_buffers,
            &mut self
                .profiler
                .scope("Offscreen commands", &mut self.active_frame.command_encoder),
            &self.meshes,
            &commands,
            LayerRef::Current,
            &mut self.offscreen_texture_pool,
        );

        self.active_frame.maybe_flush(&self.descriptors);
        self.trim_offscreen_pool();
        Some(self.make_queue_sync_handle(target, None, handle, bounds))
    }

    fn is_filter_supported(&self, filter: &Filter) -> bool {
        matches!(
            filter,
            Filter::BlurFilter(_)
                | Filter::GlowFilter(_)
                | Filter::DropShadowFilter(_)
                | Filter::ColorMatrixFilter(_)
                | Filter::ShaderFilter(_)
                | Filter::BevelFilter(_)
                | Filter::DisplacementMapFilter(_)
        )
    }

    fn is_offscreen_supported(&self) -> bool {
        true
    }

    fn apply_filter(
        &mut self,
        source: BitmapHandle,
        source_point: (u32, u32),
        source_size: (u32, u32),
        destination: BitmapHandle,
        dest_point: (i32, i32),
        filter: Filter,
    ) -> Option<Box<dyn SyncHandle>> {
        self.note_written(&destination);
        let source_texture = as_texture(&source);
        let dest_texture = as_texture(&destination);

        let copy_area = PixelRegion::for_whole_size(
            dest_texture.texture.width(),
            dest_texture.texture.height(),
        );

        let target = TextureTarget {
            size: wgpu::Extent3d {
                width: dest_texture.texture.width(),
                height: dest_texture.texture.height(),
                depth_or_array_layers: 1,
            },
            texture: dest_texture.texture.clone(),
            format: wgpu::TextureFormat::Rgba8Unorm,
            buffer: None,
        };

        self.active_frame.chunk_buffers.parts.make_room(
            &self.descriptors.device,
            &mut self.active_frame.command_encoder,
            passes_of(&filter),
        );
        let applied_filter = self.descriptors.filters.apply(
            &self.descriptors,
            &mut self.active_frame.command_encoder,
            &mut self.offscreen_texture_pool,
            &mut self.active_frame.staging_belt,
            FilterSource {
                texture: &source_texture.texture,
                point: source_point,
                size: source_size,
            },
            filter,
        );

        let (dest_x, dest_y) = dest_point;

        let src_offset_x = dest_x.min(0).unsigned_abs();
        let src_offset_y = dest_y.min(0).unsigned_abs();

        let final_dest_x = dest_x.max(0) as u32;
        let final_dest_y = dest_y.max(0) as u32;

        let available_width = applied_filter.width().saturating_sub(src_offset_x);
        let available_height = applied_filter.height().saturating_sub(src_offset_y);
        let dest_available_width = dest_texture.texture.width().saturating_sub(final_dest_x);
        let dest_available_height = dest_texture.texture.height().saturating_sub(final_dest_y);

        let copy_width = available_width.min(dest_available_width);
        let copy_height = available_height.min(dest_available_height);

        if copy_width == 0 || copy_height == 0 {
            return None;
        }

        self.active_frame.command_encoder.copy_texture_to_texture(
            wgpu::TexelCopyTextureInfo {
                texture: applied_filter.color_texture(),
                mip_level: 0,
                origin: wgpu::Origin3d {
                    x: src_offset_x,
                    y: src_offset_y,
                    z: 0,
                },
                aspect: Default::default(),
            },
            wgpu::TexelCopyTextureInfo {
                texture: &dest_texture.texture,
                mip_level: 0,
                origin: wgpu::Origin3d {
                    x: final_dest_x,
                    y: final_dest_y,
                    z: 0,
                },
                aspect: Default::default(),
            },
            wgpu::Extent3d {
                width: copy_width,
                height: copy_height,
                depth_or_array_layers: 1,
            },
        );

        self.active_frame.maybe_flush(&self.descriptors);
        self.trim_offscreen_pool();
        Some(self.make_queue_sync_handle(target, None, destination, copy_area))
    }

    fn compile_pixelbender_shader(
        &mut self,
        shader: PixelBenderShader,
    ) -> Result<PixelBenderShaderHandle, BitmapError> {
        self.compile_pixelbender_shader_impl(shader)
    }

    fn run_pixelbender_shader(
        &mut self,
        shader: PixelBenderShaderHandle,
        arguments: &[PixelBenderShaderArgument],
        target: &PixelBenderTarget,
    ) -> Result<PixelBenderOutput, BitmapError> {
        if let PixelBenderTarget::Bitmap(handle) = target {
            self.note_written(handle);
        }
        let output_channels = shader
            .0
            .parsed_shader()
            .output_channels()
            .expect("No output parameter");

        // Always render into an RGBA texture, unused channels are stripped on readback.
        let texture_format = wgpu::TextureFormat::Rgba32Float;

        let target_handle = match target {
            PixelBenderTarget::Bitmap(handle) => handle.clone(),
            PixelBenderTarget::Bytes { width, height } => {
                let extent = wgpu::Extent3d {
                    width: *width,
                    height: *height,
                    depth_or_array_layers: 1,
                };
                // FIXME - cache this texture somehow. We might also want to consider using
                // a compute shader
                let texture_label = create_debug_label!("Temporary pixelbender output texture");
                let texture = self
                    .descriptors
                    .device
                    .create_texture(&wgpu::TextureDescriptor {
                        label: texture_label.as_deref(),
                        size: extent,
                        mip_level_count: 1,
                        sample_count: 1,
                        dimension: wgpu::TextureDimension::D2,
                        format: texture_format,
                        view_formats: &[texture_format],
                        usage: wgpu::TextureUsages::TEXTURE_BINDING
                            | wgpu::TextureUsages::COPY_DST
                            | wgpu::TextureUsages::RENDER_ATTACHMENT
                            | wgpu::TextureUsages::COPY_SRC,
                    });
                BitmapHandle(Arc::new(Texture {
                    view: texture.create_view(&Default::default()),
                    texture,
                    repeating_linear: Default::default(),
                    repeating_nearest: Default::default(),
                    clamped_linear: Default::default(),
                    clamped_nearest: Default::default(),
                    copy_count: Cell::new(0),
                }))
            }
        };

        let target_texture = as_texture(&target_handle);

        let extent = wgpu::Extent3d {
            width: target_texture.texture.width(),
            height: target_texture.texture.height(),
            depth_or_array_layers: 1,
        };

        let copy_dimensions = BufferDimensions::new(
            target_texture.texture.width() as usize,
            target_texture.texture.height() as usize,
            target_texture.texture.format(),
        );
        let buffer_info = Some(TextureBufferInfo {
            buffer: MaybeOwnedBuffer::Borrowed(
                self.offscreen_buffer_pool
                    .take(&self.descriptors, copy_dimensions.clone()),
                copy_dimensions,
            ),
            copy_area: PixelRegion::for_whole_size(
                target_texture.texture.width(),
                target_texture.texture.height(),
            ),
        });

        let mut texture_target = TextureTarget {
            size: extent,
            texture: target_texture.texture.clone(),
            format: target_texture.texture.format(),
            buffer: buffer_info,
        };

        let frame_output = texture_target
            .get_next_texture()
            .expect("TextureTargetFrame.get_next_texture is infallible");

        run_pixelbender_shader_impl(
            &self.descriptors,
            shader,
            ShaderMode::ShaderJob,
            arguments,
            &target_texture.texture,
            &mut self.active_frame.command_encoder,
            Some(wgpu::RenderPassColorAttachment {
                view: frame_output.view(),
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                    store: wgpu::StoreOp::Store,
                },
                depth_slice: None,
            }),
            1,
            // When running a standalone shader, we always process the entire image
            &FilterSource::for_entire_texture(&target_texture.texture),
        )?;

        let index = Some(self.active_frame.submit_for_target(
            &self.descriptors,
            &texture_target,
            frame_output,
        ));

        let sync_handle = self.make_queue_sync_handle(
            texture_target,
            index,
            target_handle,
            PixelRegion::for_whole_size(extent.width, extent.height),
        );

        match target {
            PixelBenderTarget::Bitmap(_) => Ok(PixelBenderOutput::Bitmap(sync_handle)),
            PixelBenderTarget::Bytes { width, .. } => {
                let mut output = None;
                self.resolve_sync_handle(
                    sync_handle,
                    Box::new(|raw_pixels, buffer_width| {
                        let width = *width as usize;
                        let out_stride = output_channels * size_of::<f32>();

                        if buffer_width as usize != width * out_stride {
                            let mut new_pixels = Vec::new();
                            for row in raw_pixels.chunks(buffer_width as usize) {
                                let actual_row = &row[0..(width * std::mem::size_of::<[f32; 4]>())];

                                for pixel in actual_row
                                    .as_chunks::<{ std::mem::size_of::<[f32; 4]>() }>()
                                    .0
                                {
                                    new_pixels.extend_from_slice(&pixel[0..out_stride]);
                                }
                            }
                            output = Some(new_pixels);
                        } else {
                            output = Some(raw_pixels.to_vec());
                        };
                    }),
                )?;
                Ok(PixelBenderOutput::Bytes(output.unwrap()))
            }
        }
    }

    fn create_empty_texture(
        &mut self,
        width: NonZeroU32,
        height: NonZeroU32,
    ) -> Result<BitmapHandle, BitmapError> {
        let width = width.get();
        let height = height.get();

        if width > self.descriptors.limits.max_texture_dimension_2d
            || height > self.descriptors.limits.max_texture_dimension_2d
        {
            return Err(BitmapError::TooLarge);
        }

        let extent = wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        };

        let texture_label = create_debug_label!("Bitmap");
        let texture = self
            .descriptors
            .device
            .create_texture(&wgpu::TextureDescriptor {
                label: texture_label.as_deref(),
                size: extent,
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Rgba8Unorm,
                view_formats: &[wgpu::TextureFormat::Rgba8Unorm],
                usage: wgpu::TextureUsages::TEXTURE_BINDING
                    | wgpu::TextureUsages::COPY_DST
                    | wgpu::TextureUsages::RENDER_ATTACHMENT
                    | wgpu::TextureUsages::COPY_SRC,
            });
        Ok(BitmapHandle(Arc::new(Texture {
            view: texture.create_view(&Default::default()),
            texture,
            repeating_linear: Default::default(),
            repeating_nearest: Default::default(),
            clamped_linear: Default::default(),
            clamped_nearest: Default::default(),
            copy_count: Cell::new(0),
        })))
    }

    fn resolve_sync_handle(
        &mut self,
        handle: Box<dyn SyncHandle>,
        with_rgba: RgbaBufRead,
    ) -> Result<(), ruffle_render::error::Error> {
        let handle = Box::<dyn Any>::downcast::<QueueSyncHandle>(handle).unwrap();
        handle.capture(with_rgba, &mut self.active_frame);
        Ok(())
    }
}

pub async fn request_adapter_and_device(
    backend: wgpu::Backends,
    instance: &wgpu::Instance,
    surface: Option<&wgpu::Surface<'static>>,
    power_preference: wgpu::PowerPreference,
) -> Result<(wgpu::Adapter, wgpu::Device, wgpu::Queue), Error> {
    let adapter = instance.request_adapter(&wgpu::RequestAdapterOptions {
        power_preference,
        compatible_surface: surface,
        force_fallback_adapter: false,
    }).await
        .map_err(|_e| {
            let names = get_backend_names(backend);
            if names.is_empty() {
                "Ruffle requires hardware acceleration, but no compatible graphics device was found (no backend provided?)".to_string()
            } else if cfg!(target_vendor = "apple") {
                "Ruffle does not support OpenGL on macOS/iOS.".to_string()
            } else {
                format!("Ruffle requires hardware acceleration, but no compatible graphics device was found supporting {}", format_list(&names, "or"))
            }
        })?;

    let (device, queue) = request_device(&adapter).await?;
    Ok((adapter, device, queue))
}

// We try to request the highest limits we can get away with
async fn request_device(
    adapter: &wgpu::Adapter,
) -> Result<(wgpu::Device, wgpu::Queue), wgpu::RequestDeviceError> {
    // We start off with the lowest limits we actually need - basically GL-ES 3.0
    let mut limits = wgpu::Limits::downlevel_webgl2_defaults();
    // Then we increase parts of it to the maximum supported by the adapter, to take advantage of
    // more powerful hardware or capabilities
    limits = limits.using_resolution(adapter.limits());
    limits = limits.using_alignment(adapter.limits());
    limits.max_uniform_buffer_binding_size = adapter.limits().max_uniform_buffer_binding_size;
    limits.max_inter_stage_shader_variables = adapter.limits().max_inter_stage_shader_variables;
    // This will be a default limit in a future wgpu version (down from 8).
    // It's required for some WebGL devices to be supported.
    limits.max_color_attachments = 4;

    let mut features = Default::default();

    let optional_features = wgpu::Features::TEXTURE_ADAPTER_SPECIFIC_FORMAT_FEATURES
        | wgpu::Features::TEXTURE_COMPRESSION_BC
        | wgpu::Features::FLOAT32_FILTERABLE
        | GpuProfiler::ALL_WGPU_TIMER_FEATURES;

    features |= optional_features & adapter.features();

    adapter
        .request_device(&wgpu::DeviceDescriptor {
            label: None,
            required_features: features,
            required_limits: limits,
            memory_hints: Default::default(),
            trace: wgpu::Trace::Off,
            experimental_features: wgpu::ExperimentalFeatures::disabled(),
        })
        .await
}

/// Determines how we choose our frame buffer
#[derive(Clone)]
pub enum RenderTargetMode {
    // Construct a new frame buffer, clearng it with the provided color.
    // This is used when rendering to the actual display,
    // or when applying a filter. In both cases, we have a fixed background color,
    // and don't need to blend with anything else
    FreshWithColor(wgpu::Color),
    // Construct a new frame buffer, cleared with an existing texture.
    // we will blend with the previous contents of the texture.
    // This is used in `render_offscreen`, as we need to blend with the previous
    // contents of our `BitmapData` texture
    FreshWithTexture(wgpu::Texture),
    // Use the provided texture as our frame buffer, and clear it with the given color.
    ExistingWithColor(wgpu::Texture, wgpu::Color),
}

impl RenderTargetMode {
    pub fn color(&self) -> Option<wgpu::Color> {
        match self {
            RenderTargetMode::FreshWithColor(color) => Some(*color),
            RenderTargetMode::FreshWithTexture(_) => None,
            RenderTargetMode::ExistingWithColor(_, color) => Some(*color),
        }
    }
}

pub struct ActiveFrame {
    pub staging_belt: wgpu::util::StagingBelt,
    /// OpenHero patch: the last part of the frame. Those before it are in
    /// `chunk_buffers`.
    pub command_encoder: wgpu::CommandEncoder,
    pub chunk_buffers: ChunkBuffers,
    draws_since_flush: u32,
}

impl ActiveFrame {
    const MAX_DRAWS_PER_FLUSH: u32 = 100;

    pub fn new(descriptors: &Descriptors) -> Self {
        Self {
            command_encoder: descriptors
                .device
                .create_command_encoder(&Default::default()),
            staging_belt: wgpu::util::StagingBelt::new(descriptors.device.clone(), 65536),
            chunk_buffers: ChunkBuffers::new(descriptors),
            draws_since_flush: 0,
        }
    }

    pub fn submit_for_target<T: RenderTarget>(
        &mut self,
        descriptors: &Descriptors,
        target: &T,
        frame: T::Frame,
    ) -> SubmissionIndex {
        self.draws_since_flush = 0;
        self.staging_belt.finish();
        let draw_encoder = std::mem::replace(
            &mut self.command_encoder,
            descriptors
                .device
                .create_command_encoder(&Default::default()),
        );
        let index = target.submit(
            &descriptors.device,
            &descriptors.queue,
            self.chunk_buffers.parts.finish(draw_encoder),
            frame,
        );
        self.staging_belt.recall();
        index
    }

    pub fn submit_direct(&mut self, descriptors: &Descriptors) -> SubmissionIndex {
        self.draws_since_flush = 0;
        self.staging_belt.finish();
        let draw_encoder = std::mem::replace(
            &mut self.command_encoder,
            descriptors
                .device
                .create_command_encoder(&Default::default()),
        );
        let parts = self.chunk_buffers.parts.finish(draw_encoder);
        let index = descriptors.queue.submit(parts);
        self.staging_belt.recall();
        index
    }

    pub fn maybe_flush(&mut self, descriptors: &Descriptors) {
        // [NA] This is kind of a hack.
        // If we do "too much" during one frame, the submission ends up being way too large and goes OutOfMemory.
        // What it is that we're OOMing on is likely buffers and temporary textures and such from render_offscreen
        // Hard to track that though... so let's just flush it out if we do more than X draws per frame
        self.draws_since_flush += 1;

        if self.draws_since_flush > Self::MAX_DRAWS_PER_FLUSH {
            self.submit_direct(descriptors);
        }
    }
}

#[cfg(all(test, not(target_family = "wasm")))]
mod offscreen_pool_tests {
    use super::*;
    use crate::target::TextureTarget;
    use ruffle_render::bitmap::PixelSnapping;
    use ruffle_render::commands::CommandHandler;
    use ruffle_render::matrix::Matrix;
    use ruffle_render::transform::Transform;
    use swf::{BlurFilterFlags, Fixed16, Twips};

    const PICTURES: u32 = 12;

    /// Draws one frame of blurred pictures, no two the same size, and answers
    /// the frame and the most the offscreen pool held. `None` without a GPU.
    fn draw(budget: u64) -> Option<(Vec<u8>, u64)> {
        let mut backend = WgpuRenderBackend::<TextureTarget>::for_offscreen(
            (256, 256),
            wgpu::Backends::PRIMARY,
            wgpu::PowerPreference::default(),
        )
        .ok()?;
        backend.offscreen_pool_budget = budget;
        let mut commands = CommandList::new();
        let mut entries = vec![];
        for i in 0..PICTURES {
            let side = 200 + i;
            let size = NonZeroU32::new(side).unwrap();
            let handle = backend.create_empty_texture(size, size).unwrap();
            let mut picture = CommandList::new();
            picture.draw_rect(
                Color::from_rgb(0x20_40_60 + i * 0x0a_05_03, 255),
                Matrix::scale(100.0, 100.0),
            );
            entries.push(BitmapCacheEntry {
                handle: handle.clone(),
                commands: picture,
                clear: Color::from_rgba(0),
                filters: vec![Filter::BlurFilter(swf::BlurFilter {
                    blur_x: Fixed16::from_f32(8.0),
                    blur_y: Fixed16::from_f32(8.0),
                    flags: BlurFilterFlags::from_passes(2),
                })],
            });
            commands.render_bitmap(
                handle,
                Transform {
                    matrix: Matrix::translate(
                        Twips::from_pixels(f64::from(i * 12)),
                        Twips::from_pixels(f64::from(i * 12)),
                    ),
                    ..Default::default()
                },
                false,
                PixelSnapping::Always,
                PixelRegion::for_whole_size(side, side),
            );
        }
        backend.submit_frame(Color::BLACK, commands, entries);
        let frame = backend.capture_frame().unwrap().into_raw();
        Some((frame, backend.offscreen_pool_peak))
    }

    #[test]
    fn a_busy_frame_keeps_within_its_offscreen_budget() {
        let Some((whole, unlimited)) = draw(u64::MAX) else {
            eprintln!("no GPU here, not tested");
            return;
        };
        let one_picture = unlimited / u64::from(PICTURES);
        let budget = one_picture * 2;
        let (trimmed, peak) = draw(budget).unwrap();
        println!("unlimited {unlimited} bytes, trimmed {peak} bytes");
        // It is checked after each picture, so it can pass the budget by one.
        assert!(peak <= budget + one_picture * 2, "{peak} over {budget}");
        assert!(unlimited > peak * 2);
        assert!(whole.iter().any(|&b| b != 0 && b != 255));
        assert!(whole == trimmed, "trimming changed the picture");
    }

    /// Draws a frame of 40 layers that each multiply with what is below them,
    /// and a blurred picture on top. Answers the frame and the number of
    /// encoders it was recorded with. `None` without a GPU.
    fn draw_layers(in_one_encoder: bool) -> Option<(Vec<u8>, usize)> {
        use ruffle_render::commands::RenderBlendMode;
        let mut backend = WgpuRenderBackend::<TextureTarget>::for_offscreen(
            (256, 256),
            wgpu::Backends::PRIMARY,
            wgpu::PowerPreference::default(),
        )
        .ok()?;
        if in_one_encoder {
            backend.active_frame.chunk_buffers.parts.never_split();
        }
        let mut commands = CommandList::new();
        for i in 0..40 {
            let mut layer = CommandList::new();
            let color = Color::from_rgb(0xff_a0_60 - i * 0x02_01_01, 255);
            square(&mut layer, color, i as i32 * 5, i as i32 * 4, 60.0);
            commands.blend(layer, RenderBlendMode::Builtin(swf::BlendMode::Multiply));
        }
        let side = NonZeroU32::new(80).unwrap();
        let handle = backend.create_empty_texture(side, side).unwrap();
        let mut picture = CommandList::new();
        square(&mut picture, Color::BLUE, 20, 20, 40.0);
        let entry = BitmapCacheEntry {
            handle: handle.clone(),
            commands: picture,
            clear: Color::from_rgba(0),
            filters: vec![Filter::BlurFilter(swf::BlurFilter {
                blur_x: Fixed16::from_f32(8.0),
                blur_y: Fixed16::from_f32(8.0),
                flags: BlurFilterFlags::from_passes(3),
            })],
        };
        commands.render_bitmap(
            handle,
            Transform::default(),
            false,
            PixelSnapping::Always,
            PixelRegion::for_whole_size(80, 80),
        );
        backend.submit_frame(Color::WHITE, commands, vec![entry]);
        let encoders = backend.active_frame.chunk_buffers.parts.last_count;
        let frame = backend.capture_frame().unwrap().into_raw();
        Some((frame, encoders))
    }

    #[test]
    fn a_frame_of_many_passes_is_recorded_in_parts() {
        let Some((whole, 1)) = draw_layers(true) else {
            eprintln!("no GPU here, not tested");
            return;
        };
        let (parts, encoders) = draw_layers(false).unwrap();
        // Each layer takes at least one pass of its own and one to blend it.
        assert!(encoders >= 40 * 2 / 10, "only {encoders} encoders");
        assert!(whole.iter().any(|&b| b != 0 && b != 255));
        assert!(whole == parts, "the parts make another picture");
    }

    #[test]
    fn damage_rect_clamps_and_computes_diff() {
        assert_eq!(clamp_damage_rect([10, 20, 500, 500], 100, 100), Some([10, 20, 90, 80]));
        assert_eq!(clamp_damage_rect([200, 20, 50, 50], 100, 100), None);
        assert_eq!(clamp_damage_rect([10, 20, 0, 50], 100, 100), None);

        let mut prev = CommandList::new();
        prev.draw_rect(
            Color::RED,
            Matrix::create_box_with_rotation(
                10.0,
                10.0,
                0.0,
                Twips::from_pixels(20.0),
                Twips::from_pixels(30.0),
            ),
        );
        prev.draw_rect(
            Color::BLUE,
            Matrix::create_box_with_rotation(
                10.0,
                10.0,
                0.0,
                Twips::from_pixels(400.0),
                Twips::from_pixels(400.0),
            ),
        );

        let mut curr = CommandList::new();
        curr.draw_rect(
            Color::RED,
            Matrix::create_box_with_rotation(
                10.0,
                10.0,
                0.0,
                Twips::from_pixels(20.0),
                Twips::from_pixels(30.0),
            ),
        );
        curr.draw_rect(
            Color::GREEN,
            Matrix::create_box_with_rotation(
                10.0,
                10.0,
                0.0,
                Twips::from_pixels(400.0),
                Twips::from_pixels(400.0),
            ),
        );

        let rect = compute_damage_rect(&prev, &curr, 1920, 1080).expect("should compute damage rect");
        assert!(rect[0] >= 390 && rect[0] <= 400);
        assert!(rect[1] >= 390 && rect[1] <= 400);
        assert!(rect[2] < 100 && rect[3] < 100);
    }

    const STAGE: (u32, u32) = (1920, 1080);

    fn square(commands: &mut CommandList, color: Color, x: i32, y: i32, side: f32) {
        commands.draw_rect(
            color,
            Matrix::create_box(
                side,
                side,
                Twips::from_pixels_i32(x),
                Twips::from_pixels_i32(y),
            ),
        );
    }

    /// What `content` draws, seen through a mask. The mask is a square at
    /// (`x`, 100) that is 100 pixels wide.
    fn masked(commands: &mut CommandList, x: i32, content: impl FnOnce(&mut CommandList)) {
        commands.push_mask();
        square(commands, Color::WHITE, x, 100, 100.0);
        commands.activate_mask();
        content(commands);
        commands.deactivate_mask();
        square(commands, Color::WHITE, x, 100, 100.0);
        commands.pop_mask();
    }

    fn list(build: impl FnOnce(&mut CommandList)) -> CommandList {
        let mut commands = CommandList::new();
        build(&mut commands);
        commands
    }

    fn area(prev: &CommandList, curr: &CommandList, written: &[BitmapRef]) -> Damage {
        changed_area(prev, curr, written, STAGE.0, STAGE.1)
    }

    /// The damage of a square, which is drawn up to 4 pixels larger.
    fn around(x: u32, y: u32, w: u32, h: u32) -> Damage {
        Damage::Part(DrawnParts::one([x - 4, y - 4, w + 8, h + 8]))
    }

    /// Damage of these very pixels.
    fn exactly(rect: [u32; 4]) -> Damage {
        Damage::Part(DrawnParts::one(rect))
    }

    /// The rectangles that are drawn again.
    #[track_caller]
    fn parts(prev: &CommandList, curr: &CommandList) -> Vec<[u32; 4]> {
        match area(prev, curr, &[]) {
            Damage::Nothing => vec![],
            Damage::Part(parts) => parts.as_slice().to_vec(),
            Damage::Full(reason) => panic!("a full redraw because of {reason:?}"),
        }
    }

    /// Whether the 100 by 100 square at (`x`, `y`) lies within one of `parts`.
    fn holds(parts: &[[u32; 4]], x: u32, y: u32) -> bool {
        parts.iter().any(|[left, top, w, h]| {
            *left <= x && *top <= y && left + w >= x + 100 && top + h >= y + 100
        })
    }

    /// Squares of 100 pixels, each at its own place.
    fn squares(places: &[(i32, i32)]) -> CommandList {
        list(|c| {
            for (x, y) in places {
                square(c, Color::RED, *x, *y, 100.0);
            }
        })
    }

    #[test]
    fn two_small_changes_far_apart_are_drawn_apart() {
        let scene = |color| {
            list(|c| {
                square(c, color, 100, 100, 100.0);
                // It lies between them in the list and covers the whole stage.
                square(c, Color::BLACK, 0, 0, 5000.0);
                square(c, color, 1700, 900, 100.0);
            })
        };
        assert_eq!(
            parts(&scene(Color::RED), &scene(Color::BLUE)),
            [[96, 96, 108, 108], [1696, 896, 108, 108]]
        );
    }

    #[test]
    fn a_change_under_an_unchanged_command_damages_only_itself() {
        let scene = |color| {
            list(|c| {
                square(c, color, 500, 500, 100.0);
                square(c, Color::BLACK, 0, 0, 5000.0);
            })
        };
        assert_eq!(
            area(&scene(Color::RED), &scene(Color::BLUE), &[]),
            around(500, 500, 100, 100)
        );
    }

    #[test]
    fn a_reorder_damages_where_the_squares_overlap() {
        let scene = |first: Color, second: Color| {
            list(|c| {
                square(c, Color::BLACK, 0, 0, 5000.0);
                for color in [first, second] {
                    let x = if color == Color::RED { 300 } else { 340 };
                    square(c, color, x, 300, 100.0);
                }
                square(c, Color::WHITE, 1700, 900, 100.0);
            })
        };
        let found = parts(
            &scene(Color::RED, Color::BLUE),
            &scene(Color::BLUE, Color::RED),
        );
        // They overlap from 340 to 400.
        let [[x, y, w, h]] = found[..] else {
            panic!("{found:?}");
        };
        assert!(x <= 340 && x + w >= 400 && y <= 300 && y + h >= 400);
        assert!(x + w < 500, "{found:?}");
    }

    #[test]
    fn a_changed_mask_damages_its_shape_and_not_the_rest() {
        let scene = |x, color| {
            list(|c| {
                masked(c, x, |c| square(c, Color::BLUE, 0, 0, 5000.0));
                square(c, Color::BLACK, 0, 0, 5000.0);
                square(c, color, 1700, 900, 100.0);
            })
        };
        let found = parts(&scene(100, Color::RED), &scene(300, Color::GREEN));
        assert!(holds(&found, 100, 100), "{found:?}");
        assert!(holds(&found, 300, 100), "{found:?}");
        assert!(holds(&found, 1700, 900), "{found:?}");
        assert_eq!(found.len(), 2, "{found:?}");
    }

    #[test]
    fn commands_in_another_mask_state_count_as_changed() {
        // The same two squares, once behind a mask and once inside it.
        let scene = |inside: bool| {
            list(|c| {
                let content = |c: &mut CommandList| {
                    square(c, Color::RED, 1500, 100, 100.0);
                    square(c, Color::RED, 1500, 800, 100.0);
                };
                if inside {
                    masked(c, 100, content);
                } else {
                    masked(c, 100, |_| {});
                    content(c);
                }
            })
        };
        for (a, b) in [(false, true), (true, false)] {
            let found = parts(&scene(a), &scene(b));
            assert!(holds(&found, 1500, 100), "{found:?}");
            assert!(holds(&found, 1500, 800), "{found:?}");
        }
    }

    #[test]
    fn inserted_and_removed_commands_damage_only_themselves() {
        let less = squares(&[(0, 0), (300, 0), (600, 0), (900, 0), (1200, 0), (1500, 0)]);
        let more = squares(&[
            (0, 0),
            (300, 900),
            (300, 0),
            (600, 0),
            (900, 0),
            (1200, 0),
            (1700, 500),
            (1500, 0),
        ]);
        let wanted = [[1696, 496, 108, 108], [296, 896, 108, 108]];
        assert_eq!(parts(&less, &more), wanted);
        assert_eq!(parts(&more, &less), wanted);
    }

    #[test]
    fn an_unchanged_list_damages_nothing() {
        let scene = || {
            list(|c| {
                masked(c, 100, |c| square(c, Color::BLUE, 0, 0, 5000.0));
                square(c, Color::RED, 5, 5, 10.0);
            })
        };
        assert_eq!(area(&scene(), &scene(), &[]), Damage::Nothing);
        let empty = CommandList::new();
        assert_eq!(area(&empty, &empty, &[]), Damage::Nothing);
    }

    #[test]
    fn many_changes_are_drawn_in_few_parts_that_hold_them_all() {
        let places: Vec<_> = (0..60).map(|i| (i * 397 % 1800, i * 211 % 980)).collect();
        for count in [5, 9, 60] {
            let (before, after) = (list(|_| {}), squares(&places[..count]));
            let found = match area(&before, &after, &[]) {
                Damage::Part(parts) => parts.as_slice().to_vec(),
                Damage::Full(FullReason::MostOfStage) => continue,
                other => panic!("{other:?}"),
            };
            assert!(found.len() <= MAX_PARTS);
            for (x, y) in &places[..count] {
                assert!(holds(&found, *x as u32, *y as u32), "{found:?}");
            }
        }
    }

    #[test]
    fn separate_parts_together_can_be_most_of_the_stage() {
        // Two halves with a gap between them.
        let scene = |color| {
            list(|c| {
                for y in [0.0, 600.0] {
                    c.draw_rect(
                        color,
                        Matrix::create_box(1920.0, 460.0, Twips::ZERO, Twips::from_pixels(y)),
                    );
                }
            })
        };
        assert_eq!(
            area(&scene(Color::RED), &scene(Color::BLUE), &[]),
            Damage::Full(FullReason::MostOfStage)
        );
    }

    #[test]
    fn a_frame_that_needs_whole_targets_is_drawn_in_one_part() {
        use ruffle_render::commands::RenderBlendMode;
        let scene = |color| {
            list(|c| {
                c.push_mask();
                c.blend(
                    list(|c| square(c, Color::RED, 0, 0, 10.0)),
                    RenderBlendMode::Builtin(swf::BlendMode::Layer),
                );
                c.activate_mask();
                c.deactivate_mask();
                c.pop_mask();
                square(c, color, 100, 100, 100.0);
                square(c, color, 900, 600, 100.0);
            })
        };
        assert_eq!(
            area(&scene(Color::RED), &scene(Color::BLUE), &[]),
            around(100, 100, 900, 600)
        );
    }

    #[test]
    fn a_change_inside_masks_damages_only_what_changed() {
        let text = |color| {
            list(|c| {
                masked(c, 100, |c| {
                    square(c, Color::BLUE, 100, 100, 100.0);
                    masked(c, 120, |c| square(c, color, 130, 110, 10.0));
                })
            })
        };
        let (red, green) = (text(Color::RED), text(Color::GREEN));
        assert_eq!(area(&red, &green, &[]), around(130, 110, 10, 10));
        assert_eq!(area(&red, &red, &[]), Damage::Nothing);
        // The older rule gives up.
        assert_eq!(compute_damage_rect(&red, &green, STAGE.0, STAGE.1), None);
    }

    #[test]
    fn a_changed_mask_damages_its_old_and_new_shape() {
        let shown = |x| {
            list(|c| {
                square(c, Color::RED, 900, 900, 50.0);
                masked(c, x, |c| square(c, Color::BLUE, 150, 150, 10.0));
                square(c, Color::RED, 900, 900, 50.0);
            })
        };
        assert_eq!(
            area(&shown(100), &shown(130), &[]),
            around(100, 100, 130, 100)
        );
        // A mask that comes or goes, before and after one that is alike.
        let masks = |xs: &[i32]| {
            list(|c| {
                for x in xs {
                    masked(c, *x, |c| square(c, Color::BLUE, *x, 100, 10.0));
                }
            })
        };
        let cases: [(&[i32], &[i32]); 3] = [
            (&[100, 300], &[100]),
            (&[300, 100], &[100]),
            (&[100, 300, 500], &[100, 500]),
        ];
        for (more, less) in cases {
            let (more, less) = (masks(more), masks(less));
            for (a, b) in [(&more, &less), (&less, &more)] {
                let Damage::Part(parts) = area(a, b, &[]) else {
                    panic!("a full redraw");
                };
                let [x, y, w, h] = parts.bounds();
                assert!(x <= 300 && x + w >= 400 && y <= 100 && y + h >= 200);
            }
        }
    }

    #[test]
    fn changes_off_the_stage_damage_nothing() {
        let at = |x| list(|c| square(c, Color::RED, x, 0, 10.0));
        assert_eq!(area(&at(-50), &at(-100), &[]), Damage::Nothing);
        assert_eq!(area(&at(-50), &at(-5), &[]), exactly([0, 0, 9, 14]));
        let huge = list(|c| square(c, Color::RED, 0, 0, 5000.0));
        assert_eq!(
            area(&at(0), &huge, &[]),
            Damage::Full(FullReason::MostOfStage)
        );
    }

    #[test]
    fn a_layer_that_shapes_a_mask_is_drawn_in_full_when_it_changes() {
        use ruffle_render::commands::RenderBlendMode;
        let shown = |color| {
            list(|c| {
                c.push_mask();
                c.blend(
                    list(|c| square(c, color, 0, 0, 10.0)),
                    RenderBlendMode::Builtin(swf::BlendMode::Layer),
                );
                c.activate_mask();
                c.deactivate_mask();
                c.pop_mask();
            })
        };
        assert_eq!(
            area(&shown(Color::RED), &shown(Color::BLUE), &[]),
            Damage::Full(FullReason::LayerInMaskShape)
        );
    }

    #[test]
    fn a_change_in_a_layer_damages_only_what_changed() {
        use ruffle_render::commands::RenderBlendMode;
        let window = |hand: Color, mode| {
            list(|c| {
                let layer = list(|c| {
                    square(c, Color::BLUE, 0, 0, 1000.0);
                    masked(c, 300, |c| square(c, hand, 320, 120, 10.0));
                    square(c, Color::RED, 700, 700, 100.0);
                });
                c.blend(layer, RenderBlendMode::Builtin(mode));
            })
        };
        let layer = swf::BlendMode::Layer;
        assert_eq!(
            area(
                &window(Color::RED, layer),
                &window(Color::GREEN, layer),
                &[]
            ),
            around(320, 120, 10, 10)
        );
        // Put on in another way, all of it changes.
        assert_eq!(
            area(
                &window(Color::RED, layer),
                &window(Color::RED, swf::BlendMode::Add),
                &[],
            ),
            exactly([0, 0, 1004, 1004])
        );
        // The same for what an alpha mask shows, and for the mask itself.
        let shown = |inside: Color, mask: Color| {
            list(|c| {
                let of = |color: Color, x: i32| {
                    list(|c| {
                        square(c, Color::BLUE, 0, 0, 1000.0);
                        square(c, color, x, 200, 10.0);
                    })
                };
                c.render_alpha_mask(of(inside, 200), of(mask, 600));
            })
        };
        let before = shown(Color::RED, Color::RED);
        assert_eq!(
            area(&before, &shown(Color::GREEN, Color::RED), &[]),
            around(200, 200, 10, 10)
        );
        assert_eq!(
            area(&before, &shown(Color::RED, Color::GREEN), &[]),
            around(600, 200, 10, 10)
        );
    }

    /// Stands in for a texture, because only its handle matters here.
    #[derive(Debug)]
    struct NoTexture;
    impl ruffle_render::bitmap::BitmapHandleImpl for NoTexture {}

    fn no_texture() -> BitmapHandle {
        BitmapHandle(Arc::new(NoTexture))
    }

    fn picture(commands: &mut CommandList, handle: &BitmapHandle, x: i32) {
        commands.render_bitmap(
            handle.clone(),
            Transform {
                matrix: Matrix::translate(Twips::from_pixels_i32(x), Twips::from_pixels_i32(100)),
                ..Default::default()
            },
            false,
            PixelSnapping::Always,
            PixelRegion::for_whole_size(30, 20),
        );
    }

    #[test]
    fn a_written_texture_damages_where_it_is_drawn() {
        use ruffle_render::commands::RenderBlendMode;
        let (map, other) = (no_texture(), no_texture());
        let written = [BitmapRef::new(&map)];
        let shown = list(|c| {
            picture(c, &other, 900);
            masked(c, 100, |c| {
                let layer = list(|c| picture(c, &map, 200));
                c.blend(layer, RenderBlendMode::Builtin(swf::BlendMode::Add));
            });
        });
        assert_eq!(area(&shown, &shown, &[]), Damage::Nothing);
        assert_eq!(area(&shown, &shown, &written), around(200, 100, 30, 20));

        // Together with a changed command.
        let more = list(|c| {
            c.commands.extend(shown.commands.iter().cloned());
            square(c, Color::RED, 300, 100, 20.0);
        });
        assert_eq!(area(&shown, &more, &written), around(200, 100, 120, 20));

        // Nothing draws it any more, or ever did.
        let unused = list(|c| picture(c, &other, 900));
        assert_eq!(area(&unused, &unused, &written), Damage::Nothing);
        assert_eq!(area(&shown, &unused, &written), around(100, 100, 130, 100));
    }

    #[test]
    fn a_new_bitmap_is_never_taken_for_a_dropped_one() {
        let written: Vec<_> = (0..100)
            .map(|_| {
                let handle = no_texture();
                let written = BitmapRef::new(&handle);
                assert!(written.names(&handle));
                assert!(written.is_same(&BitmapRef::new(&handle)));
                written
            })
            .collect();
        for _ in 0..100 {
            let handle = no_texture();
            assert!(!written.iter().any(|w| w.names(&handle)));
        }
    }
}

fn clamp_damage_rect(rect: [u32; 4], width: u32, height: u32) -> Option<[u32; 4]> {
    let [x, y, w, h] = rect;
    if x >= width || y >= height {
        return None;
    }
    let w = w.min(width - x);
    let h = h.min(height - y);
    (w > 0 && h > 0).then_some([x, y, w, h])
}

/// OpenHero patch: what differs between the pictures of two command lists, when
/// the textures in `written` got new pixels in between.
fn changed_area(
    prev: &CommandList,
    curr: &CommandList,
    written: &[BitmapRef],
    width: u32,
    height: u32,
) -> Damage {
    let mut changed = Vec::new();
    if let Err(reason) = changed_bounds(prev, curr, written, &mut changed) {
        return Damage::Full(reason);
    }
    let rects = changed
        .into_iter()
        .filter_map(|bounds| stage_pixels(bounds, width, height));
    let Some(mut parts) = DrawnParts::covering(rects) else {
        return Damage::Nothing;
    };
    // Each rectangle would need a target of the whole stage here, so one draw
    // has to do.
    if parts.as_slice().len() > 1 && (needs_whole_stage(curr) || has_layer_in_mask_shape(curr)) {
        parts = DrawnParts::one(parts.bounds());
    }
    // A frame of most of the stage gains nothing from being cut.
    if parts.pixels() * 4 >= u64::from(width) * u64::from(height) * 3 {
        return Damage::Full(FullReason::MostOfStage);
    }
    Damage::Part(parts)
}

/// OpenHero patch: adds rectangles to `changed` that together hold every pixel
/// in which the pictures of two command lists can differ. The answer is an error
/// with the reason when they cannot be told.
///
/// `common_runs` finds commands that stand in both lists in the same order. The
/// other commands were added, removed, moved or changed, and their bounds are
/// what is added here.
///
/// Take a pixel that lies in none of these bounds. Both frames begin with the
/// same color, stencil and mask state there. A command outside the runs does not
/// touch the pixel, neither in color nor in the stencil. A command of a run does
/// the same to it in both lists, as long as both are in the same mask state. So
/// the pixel comes out the same.
///
/// Mask commands outside the runs can bring the lists into different mask
/// states. The commands of the runs count as changed too until the states are
/// alike again. That covers everything the masks in question hold.
///
/// The shape of a changed mask counts before and after the change. What a mask
/// shows lies within its shape, so the content needs no rectangle of its own
/// when only the shape changed.
///
/// Two commands that swap places change only pixels that both of them touch. One
/// of the two is outside the runs, and its bounds hold those pixels.
///
/// A layer that took the place of another one is not counted as a whole when both
/// are put on in the same way. A pixel of a layer only changes the same pixel of
/// what is around it, so the commands in the two layers are compared instead.
fn changed_bounds(
    prev: &CommandList,
    curr: &CommandList,
    written: &[BitmapRef],
    changed: &mut Vec<[f32; 4]>,
) -> Result<(), FullReason> {
    written_bounds(curr, written, changed)?;

    let (a, b) = (&prev.commands, &curr.commands);
    let runs = common_runs(a, b);
    let alike: usize = runs.iter().map(|run| run.len).sum();
    if changed.is_empty() && alike == a.len() && alike == b.len() {
        return Ok(());
    }
    // It may carry a change to any other pixel.
    if has_shader_blend(curr) {
        return Err(FullReason::ShaderBlend);
    }
    bounds_outside(&runs, a, b, changed)
}

/// OpenHero patch: adds the bounds of the commands that stand outside the runs
/// of two lists.
fn bounds_outside(
    runs: &[Run],
    a: &[Command],
    b: &[Command],
    changed: &mut Vec<[f32; 4]>,
) -> Result<(), FullReason> {
    let (mut a_masks, mut b_masks) = (MaskState::empty(), MaskState::empty());
    let (mut a_at, mut b_at) = (0, 0);
    for run in runs {
        let (a_gap, b_gap) = (&a[a_at..run.a], &b[b_at..run.b]);
        if a_masks == b_masks && is_one_for_one(a_gap, b_gap) {
            for (a, b) in a_gap.iter().zip(b_gap) {
                add_replaced(a, b, &mut a_masks, changed)?;
            }
            b_masks = a_masks;
        } else {
            for command in a_gap {
                add_changed(command, &mut a_masks, changed)?;
            }
            for command in b_gap {
                add_changed(command, &mut b_masks, changed)?;
            }
        }
        (a_at, b_at) = (run.a + run.len, run.b + run.len);
        for command in &a[run.a..a_at] {
            if a_masks == b_masks {
                follow_masks(&mut a_masks, command);
                b_masks = a_masks;
            } else {
                add_changed(command, &mut a_masks, changed)?;
                add_changed(command, &mut b_masks, changed)?;
            }
        }
    }
    if a_masks != b_masks {
        return Err(FullReason::MaskOrder);
    }
    Ok(())
}

/// OpenHero patch: whether each command of one list stands in the place of one
/// in the other. The mask commands have to be the same ones.
fn is_one_for_one(a: &[Command], b: &[Command]) -> bool {
    let mask = |command: &Command| match command {
        Command::PushMask => 1,
        Command::ActivateMask => 2,
        Command::DeactivateMask => 3,
        Command::PopMask => 4,
        _ => 0,
    };
    a.len() == b.len() && a.iter().map(mask).eq(b.iter().map(mask))
}

/// OpenHero patch: adds what differs when `b` stands in the place of `a`. `masks`
/// is the state in front of both, and afterwards the one behind them.
fn add_replaced(
    a: &Command,
    b: &Command,
    masks: &mut MaskState,
    changed: &mut Vec<[f32; 4]>,
) -> Result<(), FullReason> {
    use ruffle_render::commands::RenderBlendMode::Builtin;
    let mut look_into = |a: &CommandList, b: &CommandList| {
        let (a, b) = (&a.commands, &b.commands);
        bounds_outside(&common_runs(a, b), a, b, changed)
    };
    match (a, b) {
        _ if draws_mask(masks) => {}
        (Command::Blend(a, Builtin(mode)), Command::Blend(b, Builtin(same))) if mode == same => {
            return look_into(a, b);
        }
        (
            Command::RenderAlphaMask {
                maskee_commands: a,
                mask_commands: a_mask,
            },
            Command::RenderAlphaMask {
                maskee_commands: b,
                mask_commands: b_mask,
            },
        ) => {
            look_into(a, b)?;
            return look_into(a_mask, b_mask);
        }
        _ => {}
    }
    let mut before = *masks;
    add_changed(a, &mut before, changed)?;
    add_changed(b, masks, changed)
}

/// OpenHero patch: whether what is drawn now goes into the shape of a mask.
fn draws_mask(masks: &MaskState) -> bool {
    matches!(
        masks.mode,
        MaskMode::DrawMaskStencil | MaskMode::ClearMaskStencil
    )
}

/// OpenHero patch: adds the bounds of a changed command to `changed`. `masks` is
/// the state in front of the command, and afterwards the one behind it.
fn add_changed(
    command: &Command,
    masks: &mut MaskState,
    changed: &mut Vec<[f32; 4]>,
) -> Result<(), FullReason> {
    if draws_mask(masks)
        && matches!(
            command,
            Command::Blend(..) | Command::RenderAlphaMask { .. }
        )
    {
        return Err(FullReason::LayerInMaskShape);
    }
    follow_masks(masks, command);
    add_bounds(command, changed)
}

/// OpenHero patch: adds the place where `command` draws to `changed`.
fn add_bounds(command: &Command, changed: &mut Vec<[f32; 4]>) -> Result<(), FullReason> {
    match drawn_bounds(command) {
        ContentBounds::Unknown => return Err(FullReason::UnknownBounds),
        ContentBounds::Empty => {}
        ContentBounds::Within(bounds) => changed.push(bounds),
    }
    Ok(())
}

/// OpenHero patch: the state of the masks after `command`, as the renderer
/// keeps it.
fn follow_masks(masks: &mut MaskState, command: &Command) {
    match command {
        Command::PushMask => masks.push_mask(),
        Command::ActivateMask => masks.activate_mask(),
        Command::DeactivateMask => masks.deactivate_mask(),
        Command::PopMask => masks.pop_mask(),
        _ => {}
    }
}

/// OpenHero patch: adds the bounds of every command that draws a texture in
/// `written` to `changed`, also inside layers and masks. A pixel of a layer only
/// changes the same pixel of what is around it, so the bounds of the layer do
/// not matter.
fn written_bounds(
    commands: &CommandList,
    written: &[BitmapRef],
    changed: &mut Vec<[f32; 4]>,
) -> Result<(), FullReason> {
    if written.is_empty() {
        return Ok(());
    }
    let mut draws_mask = false;
    for command in &commands.commands {
        match command {
            Command::PushMask | Command::DeactivateMask => draws_mask = true,
            Command::ActivateMask | Command::PopMask => draws_mask = false,
            Command::RenderBitmap { bitmap, .. } | Command::RenderStage3D { bitmap, .. }
                if written.iter().any(|w| w.names(bitmap)) =>
            {
                add_bounds(command, changed)?;
            }
            Command::RenderShape { shape, .. } if as_mesh(shape).uses_any(written) => {
                add_bounds(command, changed)?;
            }
            Command::Blend(layer, _) => {
                layer_written_bounds([layer], written, draws_mask, changed)?;
            }
            Command::RenderAlphaMask {
                maskee_commands,
                mask_commands,
            } => {
                let lists = [maskee_commands, mask_commands];
                layer_written_bounds(lists, written, draws_mask, changed)?;
            }
            _ => {}
        }
    }
    Ok(())
}

/// OpenHero patch: `written_bounds` of the lists that make up one layer.
fn layer_written_bounds<const N: usize>(
    lists: [&CommandList; N],
    written: &[BitmapRef],
    draws_mask: bool,
    changed: &mut Vec<[f32; 4]>,
) -> Result<(), FullReason> {
    let before = changed.len();
    for list in lists {
        written_bounds(list, written, changed)?;
    }
    if draws_mask && changed.len() > before {
        return Err(FullReason::LayerInMaskShape);
    }
    Ok(())
}

/// OpenHero patch: the pixels of the stage that `bounds` touches, or `None` when
/// it lies off the stage.
fn stage_pixels(bounds: [f32; 4], width: u32, height: u32) -> Option<[u32; 4]> {
    let [x_min, y_min, x_max, y_max] = bounds;
    let x0 = (x_min.floor().max(0.0) as u32).min(width);
    let y0 = (y_min.floor().max(0.0) as u32).min(height);
    let x1 = (x_max.ceil().max(0.0) as u32).min(width);
    let y1 = (y_max.ceil().max(0.0) as u32).min(height);
    (x1 > x0 && y1 > y0).then(|| [x0, y0, x1 - x0, y1 - y0])
}

/// The rule from before `changed_area`. `set_full_redraw` brings it back, so
/// that both can be timed.
fn compute_damage_rect(
    prev: &CommandList,
    curr: &CommandList,
    width: u32,
    height: u32,
) -> Option<[u32; 4]> {
    let a = &prev.commands;
    let b = &curr.commands;
    let min_len = a.len().min(b.len());

    let mut mask_depth: i32 = 0;
    let mut prefix = 0;
    while prefix < min_len && a[prefix].draws_the_same(&b[prefix]) {
        match &a[prefix] {
            Command::PushMask => mask_depth += 1,
            Command::PopMask => mask_depth = (mask_depth - 1).max(0),
            _ => {}
        }
        prefix += 1;
    }
    if mask_depth > 0 {
        return None;
    }

    let mut suffix = 0;
    while suffix < (min_len - prefix)
        && a[a.len() - 1 - suffix].draws_the_same(&b[b.len() - 1 - suffix])
    {
        suffix += 1;
    }

    let mut union: Option<[f32; 4]> = None;
    for cmd in a[prefix..a.len() - suffix]
        .iter()
        .chain(b[prefix..b.len() - suffix].iter())
    {
        if !accumulate_command_bounds(cmd, 4.0, &mut union) {
            return None;
        }
    }

    let [x_min, y_min, x_max, y_max] = union?;
    let x0 = (x_min.floor().max(0.0) as u32).min(width);
    let y0 = (y_min.floor().max(0.0) as u32).min(height);
    let x1 = (x_max.ceil().max(0.0) as u32).min(width);
    let y1 = (y_max.ceil().max(0.0) as u32).min(height);
    let w = x1.saturating_sub(x0);
    let h = y1.saturating_sub(y0);
    if w == 0 || h == 0 {
        return None;
    }
    // Fall back to a full-stage redraw when most of the viewport is dirty.
    let dirty_area = u64::from(w) * u64::from(h);
    let total_area = u64::from(width) * u64::from(height);
    if total_area > 0 && dirty_area * 4 >= total_area * 3 {
        return None;
    }
    Some([x0, y0, w, h])
}

/// Adds the bounds of what a command draws to `out`, in stage pixels and `pad`
/// pixels larger. Answers `false` when they cannot be told.
pub(crate) fn accumulate_command_bounds(
    cmd: &Command,
    pad: f32,
    out: &mut Option<[f32; 4]>,
) -> bool {
    match cmd {
        Command::RenderShape { shape, transform } => {
            if transform.tz != 0.0 || transform.perspective_projection.is_some() {
                return false;
            }
            let mesh = crate::mesh::as_mesh(shape);
            merge_transformed_rect(transform.matrix, mesh.bounds, pad, out)
        }
        Command::RenderBitmap {
            transform,
            region,
            pixel_snapping,
            ..
        } => {
            if transform.tz != 0.0 || transform.perspective_projection.is_some() {
                return false;
            }
            let rect = [0.0, 0.0, region.width() as f32, region.height() as f32];
            // OpenHero patch: the picture is drawn where it is snapped to.
            let mut matrix = transform.matrix;
            pixel_snapping.apply(&mut matrix);
            merge_transformed_rect(matrix, rect, pad, out)
        }
        Command::DrawRect { matrix, .. }
        | Command::DrawLine { matrix, .. }
        | Command::DrawLineRect { matrix, .. } => {
            merge_transformed_rect(*matrix, [0.0, 0.0, 1.0, 1.0], pad, out)
        }
        Command::Blend(sub, _) => {
            // Filters and blend layers can expand past geometry edges (glow/drop-shadow).
            let inner_pad = pad.max(24.0);
            sub.commands
                .iter()
                .all(|c| accumulate_command_bounds(c, inner_pad, out))
        }
        Command::RenderAlphaMask {
            maskee_commands,
            mask_commands,
        } => {
            let inner_pad = pad.max(24.0);
            maskee_commands
                .commands
                .iter()
                .chain(mask_commands.commands.iter())
                .all(|c| accumulate_command_bounds(c, inner_pad, out))
        }
        Command::RenderStage3D { .. }
        | Command::PushMask
        | Command::ActivateMask
        | Command::DeactivateMask
        | Command::PopMask => false,
    }
}

/// Answers `false`, and adds nothing, when a corner has no finite place.
fn merge_transformed_rect(
    matrix: ruffle_render::matrix::Matrix,
    rect: [f32; 4],
    pad: f32,
    out: &mut Option<[f32; 4]>,
) -> bool {
    let [x0, y0, x1, y1] = rect;
    let tx = matrix.tx.to_pixels() as f32;
    let ty = matrix.ty.to_pixels() as f32;
    let corners = [(x0, y0), (x1, y0), (x0, y1), (x1, y1)];
    let mut min_x = f32::INFINITY;
    let mut min_y = f32::INFINITY;
    let mut max_x = f32::NEG_INFINITY;
    let mut max_y = f32::NEG_INFINITY;
    for (cx, cy) in corners {
        let px = matrix.a * cx + matrix.c * cy + tx;
        let py = matrix.b * cx + matrix.d * cy + ty;
        min_x = min_x.min(px);
        min_y = min_y.min(py);
        max_x = max_x.max(px);
        max_y = max_y.max(py);
    }
    if !(min_x.is_finite() && min_y.is_finite() && max_x.is_finite() && max_y.is_finite()) {
        return false;
    }
    let next = [min_x - pad, min_y - pad, max_x + pad, max_y + pad];
    *out = Some(match *out {
        Some([ox0, oy0, ox1, oy1]) => [
            ox0.min(next[0]),
            oy0.min(next[1]),
            ox1.max(next[2]),
            oy1.max(next[3]),
        ],
        None => next,
    });
    true
}
