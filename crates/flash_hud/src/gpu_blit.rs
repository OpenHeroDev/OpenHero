//! GPU-side premultiplied presentation for shared-device Ruffle rendering.
//!
//! Ruffle renders premultiplied sRGB bytes into its `Rgba8Unorm`
//! `TextureTarget`. The host composites that texture directly as
//! `Rgba8UnormSrgb` with premultiplied blending (`One`, `OneMinusSrcAlpha`),
//! preserving additive glow lines without dimming the 3D scene and avoiding a
//! full-screen un-premultiply render pass every HUD frame.
//!
//! When the host publishes an `Rgba8Unorm` [`DrawTarget`] (viewed by the UI as
//! `Rgba8UnormSrgb`), frames are copied straight into it via
//! `copy_texture_to_texture` with no render pass. Until that image exists,
//! and while the host keeps its own panels in step with the HUD's windows,
//! [`GpuBlitter::blit`] goes round a few `Rgba8Unorm` output slots with
//! `Rgba8UnormSrgb` sample views, and the host copies the frame it shows.

use std::sync::Arc;
use std::time::Instant;

use ruffle_render_wgpu::wgpu;

/// Shared `wgpu` handles provided by the host (Bevy's `RenderApp`) so Ruffle
/// renders directly on the host's GPU device without CPU readback.
#[derive(Clone)]
pub struct SharedGpu {
    pub instance: wgpu::Instance,
    pub adapter: wgpu::Adapter,
    pub device: wgpu::Device,
    pub queue: wgpu::Queue,
}

/// One rendered HUD frame residing directly on the shared GPU device.
pub struct GpuFrame {
    pub width: u32,
    pub height: u32,
    pub texture: wgpu::Texture,
    /// Premultiplied `Rgba8UnormSrgb` view ready for Bevy's UI sampler.
    pub view: wgpu::TextureView,
    /// Docked-panel bounds snapshotted at the exact moment this frame was drawn.
    pub dock: crate::PrefsDockState,
    /// Window bounds in logical stage coordinates, as drawn in this frame.
    pub rects: Arc<Vec<crate::WindowHitRect>>,
    /// Keeps the output slot this frame sits in from being drawn over while
    /// the host still has the frame.
    pub lease: Option<Arc<()>>,
    /// When the HUD finished drawing it, so the host can report its age.
    pub drawn_at: Instant,
    /// Counts up by one for each frame drawn.
    pub number: u64,
    /// Whether the frame landed straight in the host's image, leaving it
    /// nothing to copy.
    pub in_image: bool,
    /// Monotonic generation of the `DrawTarget` this frame was drawn into (`0`
    /// when drawn into the fallback ping-pong buffer).
    pub target_generation: u64,
}

/// The host's HUD image on the shared device: where a frame is copied when the
/// host has an image to draw into.
#[derive(Clone)]
pub struct DrawTarget {
    pub texture: wgpu::Texture,
    /// Premultiplied `Rgba8UnormSrgb` view for fallback render-pass blits.
    pub view: wgpu::TextureView,
    pub width: u32,
    pub height: u32,
    /// Monotonic generation incremented by the host whenever the target image
    /// or its dimensions change.
    pub generation: u64,
}

struct OutputSlot {
    width: u32,
    height: u32,
    texture: wgpu::Texture,
    sample_view: wgpu::TextureView,
    /// Shared with the frame drawn into it, for as long as the host has that.
    lease: Arc<()>,
}

impl OutputSlot {
    fn new(device: &wgpu::Device, width: u32, height: u32) -> Self {
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("flash_hud_shared_display"),
            size: wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            view_formats: &[
                wgpu::TextureFormat::Rgba8Unorm,
                wgpu::TextureFormat::Rgba8UnormSrgb,
            ],
            usage: wgpu::TextureUsages::COPY_DST
                | wgpu::TextureUsages::TEXTURE_BINDING
                | wgpu::TextureUsages::COPY_SRC
                | wgpu::TextureUsages::RENDER_ATTACHMENT,
        });
        let sample_view = texture.create_view(&wgpu::TextureViewDescriptor {
            format: Some(wgpu::TextureFormat::Rgba8UnormSrgb),
            ..Default::default()
        });
        Self {
            width,
            height,
            texture,
            sample_view,
            lease: Arc::new(()),
        }
    }
}

const PREMUL_BLIT_SHADER: &str = r#"
@vertex
fn vs_main(@builtin(vertex_index) idx: u32) -> @builtin(position) vec4<f32> {
    let x = f32((idx & 1u) << 2u) - 1.0;
    let y = 1.0 - f32((idx & 2u) << 1u);
    return vec4<f32>(x, y, 0.0, 1.0);
}

@group(0) @binding(0)
var src_tex: texture_2d<f32>;

fn srgb_to_linear(c: vec3<f32>) -> vec3<f32> {
    let lo = c / 12.92;
    let hi = pow((c + vec3<f32>(0.055)) / 1.055, vec3<f32>(2.4));
    return select(hi, lo, c <= vec3<f32>(0.04045));
}

@fragment
fn fs_premul_linear(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<f32> {
    let c = textureLoad(src_tex, vec2<i32>(pos.xy), 0);
    return vec4<f32>(srgb_to_linear(c.rgb), c.a);
}
"#;

pub struct GpuBlitter {
    device: wgpu::Device,
    queue: wgpu::Queue,
    bind_group_layout: wgpu::BindGroupLayout,
    /// Fallback pass for callers that only provide an `Rgba8UnormSrgb` view
    /// without an `Rgba8Unorm` texture suitable for `copy_texture_to_texture`.
    pipeline_srgb: wgpu::RenderPipeline,
    outputs: Vec<OutputSlot>,
    next_slot: usize,
    cached_src: Option<(wgpu::Texture, wgpu::TextureView, wgpu::BindGroup)>,
    /// The [`DrawTarget`] the last picture went into.
    presented: Option<wgpu::Texture>,
}

impl GpuBlitter {
    pub fn new(device: wgpu::Device, queue: wgpu::Queue) -> Self {
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("flash_hud_premul_blit_shader"),
            source: wgpu::ShaderSource::Wgsl(PREMUL_BLIT_SHADER.into()),
        });
        let bind_group_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("flash_hud_premul_blit_bgl"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Float { filterable: false },
                    view_dimension: wgpu::TextureViewDimension::D2,
                    multisampled: false,
                },
                count: None,
            }],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("flash_hud_premul_blit_layout"),
            bind_group_layouts: &[Some(&bind_group_layout)],
            immediate_size: 0,
        });
        let pipeline_srgb = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("flash_hud_premul_blit_pipeline"),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs_main"),
                buffers: &[],
                compilation_options: Default::default(),
            },
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs_premul_linear"),
                targets: &[Some(wgpu::ColorTargetState {
                    format: wgpu::TextureFormat::Rgba8UnormSrgb,
                    blend: Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
                compilation_options: Default::default(),
            }),
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            multiview_mask: None,
            cache: None,
        });
        Self {
            device,
            queue,
            bind_group_layout,
            pipeline_srgb,
            outputs: Vec::new(),
            next_slot: 0,
            cached_src: None,
            presented: None,
        }
    }

    /// A clock for this device, when it has one.
    pub(crate) fn clock(&self) -> Option<crate::gpu_clock::GpuClock> {
        crate::gpu_clock::GpuClock::new(&self.device, &self.queue)
    }

    /// Copies Ruffle's premultiplied `Rgba8Unorm` output directly into `dst`
    /// (`Rgba8Unorm`, viewed by the UI as `Rgba8UnormSrgb`) with no render pass.
    pub fn copy_into(&self, src: &wgpu::Texture, dst: &wgpu::Texture, width: u32, height: u32) {
        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("flash_hud_premul_copy_encoder"),
            });
        encoder.copy_texture_to_texture(
            src.as_image_copy(),
            dst.as_image_copy(),
            wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
        );
        self.queue.submit(Some(encoder.finish()));
    }

    /// Composites Ruffle's premultiplied output into an `Rgba8UnormSrgb`
    /// render-target view using premultiplied alpha blending (`One`,
    /// `OneMinusSrcAlpha`). Prefer [`Self::copy_into`] when the target
    /// texture is `Rgba8Unorm`.
    pub fn blit_into(&mut self, src: &wgpu::Texture, target: &wgpu::TextureView) {
        let needs_rebuild = self
            .cached_src
            .as_ref()
            .is_none_or(|(tex, _, _)| tex != src);
        if needs_rebuild {
            let src_view = src.create_view(&wgpu::TextureViewDescriptor {
                format: Some(wgpu::TextureFormat::Rgba8Unorm),
                ..Default::default()
            });
            let bind_group = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("flash_hud_premul_blit_bg"),
                layout: &self.bind_group_layout,
                entries: &[wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(&src_view),
                }],
            });
            self.cached_src = Some((src.clone(), src_view, bind_group));
        }
        let (_, _, bind_group) = self.cached_src.as_ref().expect("cached_src populated");

        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("flash_hud_premul_blit_encoder"),
            });
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("flash_hud_premul_blit_pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: target,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            pass.set_pipeline(&self.pipeline_srgb);
            pass.set_bind_group(0, bind_group, &[]);
            pass.draw(0..3, 0..1);
        }
        self.queue.submit(Some(encoder.finish()));
    }

    /// Whether `target` is where the last picture went, so that it needs
    /// nothing until the picture changes.
    pub fn holds_picture(&self, target: &DrawTarget) -> bool {
        self.presented.as_ref() == Some(&target.texture)
    }

    /// Puts Ruffle's `width` by `height` picture into `target`: a plain copy
    /// when the two match, a fullscreen pass otherwise.
    pub fn present(&mut self, src: &wgpu::Texture, target: &DrawTarget, width: u32, height: u32) {
        if target.texture.format() == wgpu::TextureFormat::Rgba8Unorm
            && (target.width, target.height) == (width, height)
        {
            self.copy_into(src, &target.texture, width, height);
        } else {
            self.blit_into(src, &target.view);
        }
        self.presented = Some(target.texture.clone());
    }

    /// Lets the output slots go. A frame the host still holds keeps its own.
    pub fn release_outputs(&mut self) {
        self.outputs.clear();
    }

    /// Copies Ruffle's premultiplied `src` into the next free display texture
    /// on the shared GPU queue (no fullscreen render pass) and returns
    /// `(texture, srgb_view, lease)` for premultiplied UI compositing. The
    /// texture is not drawn over while the lease is held.
    pub fn blit(
        &mut self,
        src: &wgpu::Texture,
        width: u32,
        height: u32,
    ) -> (wgpu::Texture, wgpu::TextureView, Arc<()>) {
        if self
            .outputs
            .first()
            .is_some_and(|slot| slot.width != width || slot.height != height)
        {
            // Release previous render targets before allocating new ones so
            // rapid window resizes do not spike VRAM into Out of Memory.
            self.outputs.clear();
        }
        while self.outputs.len() < 2 {
            self.outputs
                .push(OutputSlot::new(&self.device, width, height));
        }
        let leases = self.outputs.iter().map(|slot| &slot.lease);
        let at = next_free(leases, self.next_slot).unwrap_or_else(|| {
            self.outputs
                .push(OutputSlot::new(&self.device, width, height));
            self.outputs.len() - 1
        });
        self.next_slot = at + 1;
        // The host copies this picture into its image, so whether that image
        // holds the newest one is no longer known here.
        self.presented = None;
        let slot = &self.outputs[at];
        self.copy_into(src, &slot.texture, width, height);
        (
            slot.texture.clone(),
            slot.sample_view.clone(),
            slot.lease.clone(),
        )
    }
}

/// The first slot from `start` on, going round, whose lease nobody else holds.
fn next_free<'a>(
    leases: impl ExactSizeIterator<Item = &'a Arc<()>> + Clone,
    start: usize,
) -> Option<usize> {
    let len = leases.len();
    leases
        .enumerate()
        .filter(|(_, lease)| Arc::strong_count(lease) == 1)
        .map(|(at, _)| at)
        .min_by_key(|at| (at + len - start % len) % len)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_held_slot_is_never_drawn_over() {
        let slots = [Arc::new(()), Arc::new(()), Arc::new(())];
        assert_eq!(next_free(slots.iter(), 1), Some(1));
        assert_eq!(next_free(slots.iter(), 3), Some(0), "goes round");
        let held = slots[1].clone();
        assert_eq!(next_free(slots.iter(), 1), Some(2));
        let others = (slots[0].clone(), slots[2].clone());
        assert_eq!(next_free(slots.iter(), 1), None, "a new slot is needed");
        drop(held);
        assert_eq!(next_free(slots.iter(), 2), Some(1));
        drop(others);
    }
}
