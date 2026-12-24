//! World-space 3D Scaleform UI quads (`SF_GFx_Quad` / `SF_GFx_QuadAssetSpec`).
//!
//! Exposes all eight SWTOR scene-node properties (`gfxMovieName`,
//! `cameraFacing`, `cameraOriented`, `quadDiffuseColor`, `quadScale`,
//! `edgeAA`, `strokeStyle`, and `curvePixelError`) and renders the movie into
//! an RGBA8 or GPU texture ready for `#FlatShade` / `#TexAlpha` quad rendering.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use ruffle_core::context::UpdateContext;
use ruffle_core::external::{ExternalInterfaceProvider, FsCommandProvider, Value};
use ruffle_core::{StageAlign, StageScaleMode};
use ruffle_render_wgpu::wgpu;

use crate::game::GameData;
use crate::{KeyInput, Mouse, MovieHost, MovieHostBuilder, SharedGpu, gpu_blit};

const MAX_SECONDARY_COMMANDS: usize = 4096;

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

struct QuadBridge {
    commands: Vec<(String, Vec<Value>)>,
    warned_overflow: bool,
}

struct QuadExternal(Rc<RefCell<QuadBridge>>);

impl ExternalInterfaceProvider for QuadExternal {
    fn call_method(&self, _context: &mut UpdateContext<'_>, name: &str, args: &[Value]) -> Value {
        if name.starts_with("cmd") {
            let mut bridge = self.0.borrow_mut();
            if bridge.commands.len() < MAX_SECONDARY_COMMANDS {
                bridge.commands.push((name.to_string(), args.to_vec()));
            } else if !bridge.warned_overflow {
                bridge.warned_overflow = true;
                eprintln!(
                    "flash hud: quad command queue exceeded {MAX_SECONDARY_COMMANDS} entries; dropping overflow"
                );
            }
        }
        Value::Undefined
    }

    fn on_callback_available(&self, _name: &str) {}

    fn get_id(&self) -> Option<String> {
        None
    }
}

struct QuadFsCommands {
    game: Arc<GameData>,
    trace: bool,
}

impl FsCommandProvider for QuadFsCommands {
    fn on_fs_command(&self, command: &str, args: &str) -> bool {
        if command.eq_ignore_ascii_case("setLanguage") {
            self.game.set_language(args);
        } else if self.trace && !command.eq_ignore_ascii_case("setVarAndCache") {
            eprintln!("[GFX] [Action] quad fscommand: {command}({args})");
        }
        true
    }
}

/// Hosted 3D in-world Scaleform quad movie (`SF_GFx_Quad`).
pub struct ScaleformQuadMovie {
    pub spec: ScaleformQuadSpec,
    host: MovieHost,
    bridge: Rc<RefCell<QuadBridge>>,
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
        let stem = spec
            .gfx_movie_name
            .rsplit('/')
            .next()
            .unwrap_or("quad")
            .trim_end_matches(".gfx")
            .trim_end_matches(".swf");
        let trace_enabled = std::env::var_os("OPENHERO_FLASH_TRACE").is_some();
        let bridge = Rc::new(RefCell::new(QuadBridge {
            commands: Vec::new(),
            warned_overflow: false,
        }));
        let host = MovieHostBuilder::new()
            .with_external_interface(Box::new(QuadExternal(bridge.clone())))
            .with_fs_commands(Box::new(QuadFsCommands {
                game: game.clone(),
                trace: trace_enabled,
            }))
            .with_stage_align(StageAlign::empty())
            .with_scale_mode(StageScaleMode::ShowAll)
            .with_font_swf(font_swf)
            .build(
                &game,
                &spec.gfx_movie_name,
                stem,
                width,
                height,
                scale_factor,
                shared_gpu,
            )?;

        let mut custom_functions_ready = false;
        if let Ok(mut guard) = host.player.lock() {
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
            host,
            bridge,
            custom_functions_ready,
        })
    }

    pub fn tick(&mut self, dt: Duration) {
        self.host.tick(dt);
        if !self.custom_functions_ready
            && let Ok(mut player) = self.host.player.lock()
        {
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

    pub fn mouse(&mut self, input: Mouse) {
        self.host.mouse(input);
    }

    pub fn key(&mut self, input: KeyInput) {
        self.host.key(input);
    }

    pub fn invoke(&mut self, name: &str, args: Vec<Value>) -> Option<Value> {
        self.host.invoke(name, args)
    }

    pub fn call(&mut self, path: &str, method: &str, args: Vec<Value>) -> Option<Value> {
        self.host.call(path, method, args)
    }

    pub fn set(&mut self, path: &str, name: &str, value: Value) -> bool {
        self.host.set(path, name, value)
    }

    pub fn take_commands(&mut self) -> Vec<(String, Vec<Value>)> {
        std::mem::take(&mut self.bridge.borrow_mut().commands)
    }

    pub fn scale_factor(&self) -> f64 {
        self.host.scale_factor
    }

    pub fn set_scale_factor(&mut self, scale_factor: f64) {
        self.resize_with_scale(self.host.width, self.host.height, scale_factor);
    }

    pub fn resize(&mut self, width: u32, height: u32) {
        self.resize_with_scale(width, height, self.host.scale_factor);
    }

    pub fn resize_with_scale(&mut self, width: u32, height: u32, scale_factor: f64) {
        self.host.resize_with_scale(width, height, scale_factor);
    }

    pub fn render_to_gpu(&mut self) -> Option<(u32, u32, wgpu::Texture, wgpu::TextureView)> {
        self.host.render_to_gpu()
    }

    pub fn render_to_gpu_into_target(
        &mut self,
        target: &gpu_blit::DrawTarget,
    ) -> Option<(u32, u32)> {
        self.host.render_to_gpu_into_target(target)
    }

    pub fn render_into(&mut self, out: &mut Vec<u8>) -> Option<(u32, u32)> {
        self.host.render_into(out)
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
