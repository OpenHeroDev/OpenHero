//! Live `img://rtt_*` pictures the host draws on the shared GPU (the
//! character sheet's and the Outfitter's 3D preview), written straight into
//! the movie's bitmap textures, as Scaleform shows a render target the game
//! draws: no copy back to the CPU and no upload, every frame the HUD draws.
//!
//! The host's picture is an `Rgba8UnormSrgb` render target whose alpha holds
//! the character's coverage, but not that of its glows. The pass reads its
//! encoded bytes through an `Rgba8Unorm` view (the host makes the texture
//! with that view format), covers every texel that is not the clear colour
//! (alpha 1, as the copy-back path did) and writes premultiplied bytes into
//! the movie's `Rgba8Unorm` bitmap with bilinear filtering.

use std::collections::VecDeque;

use ruffle_render_wgpu::wgpu;

const MAX_CACHED_SRCS: usize = 16;
const MAX_CACHED_TARGETS: usize = 64;

/// One host texture shown at an `img://rtt_*` address.
#[derive(Clone)]
pub struct LiveImage {
    /// The address the movie loads it at (`img://rtt_csheet_pc`).
    pub address: String,
    /// The host's texture, on the shared device. It must allow an
    /// `Rgba8Unorm` view.
    pub texture: wgpu::Texture,
    pub width: u32,
    pub height: u32,
}

const SHADER: &str = r#"
struct Out {
    @builtin(position) pos: vec4<f32>,
    @location(0) uv: vec2<f32>,
};

@vertex
fn vs_main(@builtin(vertex_index) idx: u32) -> Out {
    let x = f32((idx & 1u) << 2u) - 1.0;
    let y = 1.0 - f32((idx & 2u) << 1u);
    var out: Out;
    out.pos = vec4<f32>(x, y, 0.0, 1.0);
    out.uv = vec2<f32>((x + 1.0) * 0.5, (1.0 - y) * 0.5);
    return out;
}

@group(0) @binding(0)
var src_tex: texture_2d<f32>;
@group(0) @binding(1)
var src_sampler: sampler;

@fragment
fn fs_main(in: Out) -> @location(0) vec4<f32> {
    let c = textureSample(src_tex, src_sampler, in.uv);
    // Any texel that is not the clear colour (black, alpha 0) is the
    // character. A black surface has its coverage in alpha.
    let covered = any(c > vec4<f32>(0.0));
    return select(vec4<f32>(0.0), vec4<f32>(c.rgb, 1.0), covered);
}
"#;

/// The cover-and-copy pass from a host texture into a movie bitmap.
pub struct LiveBlitter {
    device: wgpu::Device,
    queue: wgpu::Queue,
    layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    pipeline: wgpu::RenderPipeline,
    cached_srcs: VecDeque<(wgpu::Texture, wgpu::TextureView, wgpu::BindGroup)>,
    cached_targets: VecDeque<(wgpu::Texture, wgpu::TextureView)>,
}

impl LiveBlitter {
    pub fn new(device: wgpu::Device, queue: wgpu::Queue) -> Self {
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("flash_hud_live_image_shader"),
            source: wgpu::ShaderSource::Wgsl(SHADER.into()),
        });
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("flash_hud_live_image_sampler"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            address_mode_w: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("flash_hud_live_image_bgl"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("flash_hud_live_image_layout"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("flash_hud_live_image_pipeline"),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs_main"),
                buffers: &[],
                compilation_options: Default::default(),
            },
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs_main"),
                targets: &[Some(wgpu::ColorTargetState {
                    format: wgpu::TextureFormat::Rgba8Unorm,
                    blend: None,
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
            layout,
            sampler,
            pipeline,
            cached_srcs: VecDeque::new(),
            cached_targets: VecDeque::new(),
        }
    }

    fn ensure_src_bind_group(&mut self, src: &wgpu::Texture) -> usize {
        if let Some(pos) = self.cached_srcs.iter().position(|(tex, _, _)| tex == src) {
            return pos;
        }
        if self.cached_srcs.len() >= MAX_CACHED_SRCS {
            self.cached_srcs.pop_front();
        }
        let src_view = src.create_view(&wgpu::TextureViewDescriptor {
            format: Some(wgpu::TextureFormat::Rgba8Unorm),
            ..Default::default()
        });
        let bind_group = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("flash_hud_live_image_bg"),
            layout: &self.layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(&src_view),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Sampler(&self.sampler),
                },
            ],
        });
        self.cached_srcs
            .push_back((src.clone(), src_view, bind_group));
        self.cached_srcs.len() - 1
    }

    fn ensure_target_view(&mut self, target: &wgpu::Texture) -> usize {
        if let Some(pos) = self
            .cached_targets
            .iter()
            .position(|(tex, _)| tex == target)
        {
            return pos;
        }
        if self.cached_targets.len() >= MAX_CACHED_TARGETS {
            self.cached_targets.pop_front();
        }
        let view = target.create_view(&wgpu::TextureViewDescriptor {
            format: Some(wgpu::TextureFormat::Rgba8Unorm),
            ..Default::default()
        });
        self.cached_targets.push_back((target.clone(), view));
        self.cached_targets.len() - 1
    }

    /// Prunes cached target views that are no longer in `active` (for example,
    /// after an `rtt_*` `BitmapData` is disposed).
    pub fn retain_targets(&mut self, active: &[wgpu::Texture]) {
        self.cached_targets
            .retain(|(tex, _)| active.iter().any(|t| t == tex));
    }

    /// Draws all `(src, targets)` pairs in one `CommandEncoder` and one
    /// `queue.submit()`, reusing cached views and bind groups across frames.
    pub fn draw_batch(&mut self, batches: &[(&wgpu::Texture, &[wgpu::Texture])]) {
        let mut resolved: Vec<(usize, Vec<usize>)> = Vec::new();
        for (src, targets) in batches {
            if targets.is_empty() {
                continue;
            }
            let src_idx = self.ensure_src_bind_group(src);
            let mut target_indices = Vec::with_capacity(targets.len());
            for target in *targets {
                target_indices.push(self.ensure_target_view(target));
            }
            resolved.push((src_idx, target_indices));
        }
        if resolved.is_empty() {
            return;
        }

        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("flash_hud_live_image_encoder"),
            });
        for (src_idx, target_indices) in resolved {
            let bind_group = &self.cached_srcs[src_idx].2;
            for target_idx in target_indices {
                let view = &self.cached_targets[target_idx].1;
                let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("flash_hud_live_image_pass"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view,
                        depth_slice: None,
                        resolve_target: None,
                        ops: wgpu::Operations {
                            // Fullscreen triangle overwrites every pixel of the target.
                            load: wgpu::LoadOp::DontCare(unsafe {
                                wgpu::LoadOpDontCare::enabled()
                            }),
                            store: wgpu::StoreOp::Store,
                        },
                    })],
                    depth_stencil_attachment: None,
                    timestamp_writes: None,
                    occlusion_query_set: None,
                    multiview_mask: None,
                });
                pass.set_pipeline(&self.pipeline);
                pass.set_bind_group(0, bind_group, &[]);
                pass.draw(0..3, 0..1);
            }
        }
        self.queue.submit(Some(encoder.finish()));
    }

    /// Draws `src` into every texture of `targets` (the movie's bitmaps for
    /// one address), in one submission, reusing cached views and bind groups.
    pub fn draw(&mut self, src: &wgpu::Texture, targets: &[wgpu::Texture]) {
        self.draw_batch(&[(src, targets)]);
    }
}
