//! World-space 3D Scaleform UI quads (`SF_GFx_Quad` / `SF_GFx_QuadAssetSpec`).
//!
//! Exposes all eight SWTOR scene-node properties (`gfxMovieName`,
//! `cameraFacing`, `cameraOriented`, `quadDiffuseColor`, `quadScale`,
//! `edgeAA`, `strokeStyle`, and `curvePixelError`) and renders the movie into
//! an RGBA8 or GPU texture ready for `#FlatShade` / `#TexAlpha` quad rendering.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use ruffle_core::backend::log::LogBackend;
use ruffle_core::backend::navigator::{NullExecutor, NullNavigatorBackend};
use ruffle_core::{
    FloatDuration, Player, PlayerBuilder, StageAlign, StageScaleMode, ViewportDimensions,
};
use ruffle_render_wgpu::backend::{
    WgpuRenderBackend, create_wgpu_instance, request_adapter_and_device,
};
use ruffle_render_wgpu::descriptors::Descriptors;
use ruffle_render_wgpu::target::TextureTarget;
use ruffle_render_wgpu::wgpu;

use crate::game::GameData;
use crate::{SharedGpu, gpu_blit};

/// Stroke rendering style for `SF_GFx_Quad.strokeStyle`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum QuadStrokeStyle {
    #[default]
    Normal,
    Hairline,
    NoStroke,
}

impl QuadStrokeStyle {
    pub fn from_property(s: &str) -> Self {
        match s.trim().to_ascii_lowercase().as_str() {
            "hairline" => Self::Hairline,
            "nostroke" | "none" => Self::NoStroke,
            _ => Self::Normal,
        }
    }
}

/// All eight scene-node properties of a world-space 3D Scaleform quad
/// (`SF_GFx_Quad`).
#[derive(Debug, Clone, PartialEq)]
pub struct ScaleformQuadSpec {
    /// Archive path or movie name (`gfxMovieName`).
    pub gfx_movie_name: String,
    /// Face camera position (`cameraFacing`).
    pub camera_facing: bool,
    /// Match camera orientation basis (`cameraOriented`).
    pub camera_oriented: bool,
    /// RGBA tint multiplier (`quadDiffuseColor`).
    pub quad_diffuse_color: [f32; 4],
    /// World-space scale multiplier (`quadScale`).
    pub quad_scale: f32,
    /// Enable edge anti-aliasing (`edgeAA`).
    pub edge_aa: bool,
    /// Vector stroke style (`strokeStyle`).
    pub stroke_style: QuadStrokeStyle,
    /// Tessellation curve pixel error tolerance (`curvePixelError`).
    pub curve_pixel_error: f32,
}

impl Default for ScaleformQuadSpec {
    fn default() -> Self {
        Self {
            gfx_movie_name: String::new(),
            camera_facing: false,
            camera_oriented: false,
            quad_diffuse_color: [1.0, 1.0, 1.0, 1.0],
            quad_scale: 1.0,
            edge_aa: true,
            stroke_style: QuadStrokeStyle::Normal,
            curve_pixel_error: 1.0,
        }
    }
}

impl ScaleformQuadSpec {
    /// Apply one HeroEngine property key/value pair onto this quad spec.
    pub fn set_property(&mut self, key: &str, value: &str) -> bool {
        let parse_bool = |v: &str| {
            let t = v.trim();
            t.eq_ignore_ascii_case("true") || t == "1"
        };
        match key.trim() {
            "gfxMovieName" => {
                self.gfx_movie_name = value.trim().to_string();
                true
            }
            "cameraFacing" => {
                self.camera_facing = parse_bool(value);
                true
            }
            "cameraOriented" => {
                self.camera_oriented = parse_bool(value);
                true
            }
            "quadDiffuseColor" => {
                let parts: Vec<f32> = value
                    .trim_matches(|c| c == '(' || c == ')' || c == '#' || c == ' ')
                    .split(',')
                    .filter_map(|p| p.trim().parse::<f32>().ok())
                    .collect();
                if parts.len() >= 3 {
                    self.quad_diffuse_color = [
                        parts[0],
                        parts[1],
                        parts[2],
                        parts.get(3).copied().unwrap_or(1.0),
                    ];
                    true
                } else {
                    false
                }
            }
            "quadScale" => {
                if let Ok(s) = value.trim().parse::<f32>()
                    && s.is_finite()
                {
                    self.quad_scale = s;
                    true
                } else {
                    false
                }
            }
            "edgeAA" => {
                self.edge_aa = parse_bool(value);
                true
            }
            "strokeStyle" => {
                self.stroke_style = QuadStrokeStyle::from_property(value);
                true
            }
            "curvePixelError" => {
                if let Ok(err) = value.trim().parse::<f32>()
                    && err.is_finite()
                    && err > 0.0
                {
                    self.curve_pixel_error = err;
                    true
                } else {
                    false
                }
            }
            _ => false,
        }
    }
}

struct QuadLog(bool);

impl LogBackend for QuadLog {
    fn avm_trace(&self, message: &str) {
        if self.0 {
            eprintln!("[GFX] [Action] {message}");
        }
    }
    fn avm_warning(&self, message: &str) {
        if self.0 {
            eprintln!("[GFX] [Script] {message}");
        }
    }
}

fn sanitize_scale_factor(scale_factor: f64) -> f64 {
    if scale_factor.is_finite() && scale_factor > 0.0 {
        scale_factor
    } else {
        1.0
    }
}

/// Hosted 3D in-world Scaleform quad movie (`SF_GFx_Quad`).
pub struct ScaleformQuadMovie {
    pub spec: ScaleformQuadSpec,
    player: Arc<Mutex<Player>>,
    executor: NullExecutor,
    gpu_blitter: Option<gpu_blit::GpuBlitter>,
    width: u32,
    height: u32,
    scale_factor: f64,
    custom_functions_ready: bool,
}

impl ScaleformQuadMovie {
    pub fn new(
        game: Arc<GameData>,
        spec: ScaleformQuadSpec,
        width: u32,
        height: u32,
        font_swf: Option<&[u8]>,
        shared_gpu: Option<SharedGpu>,
    ) -> Result<Self, String> {
        Self::new_with_scale_factor(game, spec, width, height, 1.0, font_swf, shared_gpu)
    }

    pub fn new_with_scale_factor(
        game: Arc<GameData>,
        spec: ScaleformQuadSpec,
        width: u32,
        height: u32,
        scale_factor: f64,
        font_swf: Option<&[u8]>,
        shared_gpu: Option<SharedGpu>,
    ) -> Result<Self, String> {
        let (width, height) = (width.max(1), height.max(1));
        let scale_factor = sanitize_scale_factor(scale_factor);
        let (descriptors, target, gpu_blitter) = if let Some(gpu) = shared_gpu {
            let blitter = gpu_blit::GpuBlitter::new(gpu.device.clone(), gpu.queue.clone());
            let descriptors = Arc::new(Descriptors::new(
                gpu.instance,
                gpu.adapter,
                gpu.device,
                gpu.queue,
            ));
            let target = TextureTarget::new_gpu_only(&descriptors.device, (width, height))
                .map_err(|e| e.to_string())?;
            (descriptors, target, Some(blitter))
        } else {
            let instance = create_wgpu_instance(
                wgpu::Backends::PRIMARY,
                wgpu::BackendOptions::default(),
                None,
            );
            let (adapter, device, queue) = futures::executor::block_on(request_adapter_and_device(
                wgpu::Backends::PRIMARY,
                &instance,
                None,
                wgpu::PowerPreference::HighPerformance,
            ))
            .map_err(|e| format!("no GPU device for 3D quad: {e}"))?;
            let descriptors = Arc::new(Descriptors::new(instance, adapter, device, queue));
            let target = TextureTarget::new(&descriptors.device, (width, height))
                .map_err(|e| e.to_string())?;
            (descriptors, target, None)
        };
        let renderer = WgpuRenderBackend::new(descriptors, target).map_err(|e| e.to_string())?;
        let base = crate::movie_folder()?;
        let executor = NullExecutor::new();
        let navigator =
            NullNavigatorBackend::with_base_path(&base, &executor).map_err(|e| e.to_string())?;
        let swf = game
            .movie(&spec.gfx_movie_name)
            .ok_or_else(|| format!("SF_GFx_Quad movie [{}] failed to load", spec.gfx_movie_name))?;
        let stem = spec
            .gfx_movie_name
            .rsplit('/')
            .next()
            .unwrap_or("quad")
            .trim_end_matches(".gfx")
            .trim_end_matches(".swf");
        let url = format!("file://{}/{stem}.swf", base.display());
        let movie = ruffle_core::tag_utils::SwfMovieData::from_data(&swf, url, None, None)
            .map_err(|e| format!("SF_GFx_Quad movie [{stem}] failed to parse: {e}"))?;

        let trace_enabled = std::env::var_os("OPENHERO_FLASH_TRACE").is_some();
        let player = PlayerBuilder::new()
            .with_renderer(renderer)
            .with_navigator(navigator)
            .with_log(QuadLog(trace_enabled))
            .with_movie(movie)
            .with_viewport_dimensions(width, height, scale_factor)
            .with_scale_mode(StageScaleMode::ShowAll, true)
            .with_align(StageAlign::empty(), true)
            .with_autoplay(true)
            .build();

        let mut custom_functions_ready = false;
        {
            let mut guard = player.lock().map_err(|_| "quad player poisoned")?;
            guard.set_window_mode("transparent");
            if let Some(bytes) = font_swf {
                let _ = crate::register_font_library(&mut guard, bytes);
            } else if let Some(bytes) = game.font_library() {
                let _ = crate::register_font_library(&mut guard, &bytes);
            }
            guard.mutate_with_update_context(|ctx| {
                ruffle_core::external::install_localize_with_tokens(ctx);
                if ruffle_core::external::bind_root_host_functions(ctx) {
                    custom_functions_ready =
                        ruffle_core::external::invoke_custom_functions_ready(ctx);
                }
            });
        }

        Ok(Self {
            spec,
            player,
            executor,
            gpu_blitter,
            width,
            height,
            scale_factor,
            custom_functions_ready,
        })
    }

    pub fn tick(&mut self, dt: Duration) {
        self.executor.run();
        if let Ok(mut player) = self.player.lock() {
            player.tick(FloatDuration::from_std(dt));
            if !self.custom_functions_ready {
                let mut ready_now = false;
                player.mutate_with_update_context(|ctx| {
                    ruffle_core::external::install_localize_with_tokens(ctx);
                    if ruffle_core::external::bind_root_host_functions(ctx) {
                        ready_now = ruffle_core::external::invoke_custom_functions_ready(ctx);
                    }
                });
                if ready_now {
                    self.custom_functions_ready = true;
                }
            }
        }
        self.executor.run();
    }

    pub fn scale_factor(&self) -> f64 {
        self.scale_factor
    }

    pub fn set_scale_factor(&mut self, scale_factor: f64) {
        self.resize_with_scale(self.width, self.height, scale_factor);
    }

    pub fn resize(&mut self, width: u32, height: u32) {
        self.resize_with_scale(width, height, self.scale_factor);
    }

    pub fn resize_with_scale(&mut self, width: u32, height: u32, scale_factor: f64) {
        let (w, h) = (width.max(1), height.max(1));
        let scale_factor = sanitize_scale_factor(scale_factor);
        if (w, h) == (self.width, self.height) && (scale_factor - self.scale_factor).abs() < 1e-4 {
            return;
        }
        self.width = w;
        self.height = h;
        self.scale_factor = scale_factor;
        if let Ok(mut player) = self.player.lock() {
            player.set_viewport_dimensions(ViewportDimensions {
                width: w,
                height: h,
                scale_factor,
            });
        }
    }

    pub fn render_to_gpu(&mut self) -> Option<(u32, u32, wgpu::Texture, wgpu::TextureView)> {
        let blitter = self.gpu_blitter.as_mut()?;
        let mut player = self.player.lock().ok()?;
        player.render();
        let renderer = <dyn std::any::Any>::downcast_mut::<WgpuRenderBackend<TextureTarget>>(
            player.renderer_mut(),
        )?;
        let target = renderer.target();
        let (w, h) = (target.size.width, target.size.height);
        let (tex, view) = blitter.blit(&target.texture, w, h);
        Some((w, h, tex, view))
    }

    pub fn render_into(&mut self, out: &mut Vec<u8>) -> Option<(u32, u32)> {
        let mut player = self.player.lock().ok()?;
        player.render();
        let renderer = <dyn std::any::Any>::downcast_mut::<WgpuRenderBackend<TextureTarget>>(
            player.renderer_mut(),
        )?;
        renderer.capture_frame_into(out, false)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quad_spec_parses_all_eight_properties() {
        let mut spec = ScaleformQuadSpec::default();
        assert!(spec.set_property("gfxMovieName", "/gfx/gfx_production/terminal.gfx"));
        assert!(spec.set_property("cameraFacing", "true"));
        assert!(spec.set_property("cameraOriented", "false"));
        assert!(spec.set_property("quadDiffuseColor", "(0.5, 0.75, 1.0, 0.9)"));
        assert!(spec.set_property("quadScale", "2.5"));
        assert!(spec.set_property("edgeAA", "0"));
        assert!(spec.set_property("strokeStyle", "hairline"));
        assert!(spec.set_property("curvePixelError", "0.5"));
        assert_eq!(spec.gfx_movie_name, "/gfx/gfx_production/terminal.gfx");
        assert!(spec.camera_facing);
        assert!(!spec.camera_oriented);
        assert_eq!(spec.quad_diffuse_color, [0.5, 0.75, 1.0, 0.9]);
        assert!((spec.quad_scale - 2.5).abs() < 1e-6);
        assert!(!spec.edge_aa);
        assert_eq!(spec.stroke_style, QuadStrokeStyle::Hairline);
        assert!((spec.curve_pixel_error - 0.5).abs() < 1e-6);
    }
}
