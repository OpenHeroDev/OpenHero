//! SWTOR's Scaleform space combat overlay movies
//! (`/gfx/gfx_production/bwaui_space_overlay.gfx` and
//! `/gfx/gfx_production/bwaui_space_overlay_foreground.gfx`),
//! corresponding to `bwa::SpaceCombat::OverlayDisplay`.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use ruffle_core::backend::log::LogBackend;
use ruffle_core::backend::navigator::{NullExecutor, NullNavigatorBackend};
use ruffle_core::context::UpdateContext;
use ruffle_core::external::{ExternalInterfaceProvider, FsCommandProvider, Value};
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

pub const SPACE_OVERLAY_PATH: &str = "/gfx/gfx_production/bwaui_space_overlay.gfx";
pub const SPACE_OVERLAY_FOREGROUND_PATH: &str =
    "/gfx/gfx_production/bwaui_space_overlay_foreground.gfx";

/// Live space combat telemetry served to `bwaui_space_overlay.gfx` and
/// `bwaui_space_overlay_foreground.gfx`.
#[derive(Debug, Clone, PartialEq)]
pub struct SpaceCombatState {
    pub vehicle_health: f64,
    pub vehicle_max_health: f64,
    pub shield_energy: f64,
    pub max_shield_energy: f64,
    pub vehicle_portrait: String,
}

impl Default for SpaceCombatState {
    fn default() -> Self {
        Self {
            vehicle_health: 100.0,
            vehicle_max_health: 100.0,
            shield_energy: 100.0,
            max_shield_energy: 100.0,
            vehicle_portrait: String::new(),
        }
    }
}

struct SpaceOverlayBridge {
    game: Arc<GameData>,
    state: SpaceCombatState,
}

struct SpaceOverlayExternal(Rc<RefCell<SpaceOverlayBridge>>);

impl ExternalInterfaceProvider for SpaceOverlayExternal {
    fn call_method(&self, _context: &mut UpdateContext<'_>, name: &str, _args: &[Value]) -> Value {
        let bridge = self.0.borrow();
        match name {
            "getsSpaceCombatVehicleHealth" => Value::List(vec![
                Value::Number(bridge.state.vehicle_health),
                Value::Number(bridge.state.vehicle_max_health),
            ]),
            "getsSpaceCombatVehicleShieldEnergy" => Value::List(vec![
                Value::Number(bridge.state.shield_energy),
                Value::Number(bridge.state.max_shield_energy),
            ]),
            "getsSpaceCombatVehiclePortrait" => {
                Value::String(bridge.state.vehicle_portrait.clone())
            }
            "getsGUIColorTable" => Value::List(
                bridge
                    .game
                    .colour_table()
                    .into_iter()
                    .map(Value::String)
                    .collect(),
            ),
            _ => Value::Undefined,
        }
    }

    fn on_callback_available(&self, _name: &str) {}

    fn get_id(&self) -> Option<String> {
        None
    }
}

struct SpaceOverlayFsCommands {
    game: Arc<GameData>,
    trace: bool,
}

impl FsCommandProvider for SpaceOverlayFsCommands {
    fn on_fs_command(&self, command: &str, args: &str) -> bool {
        if command.eq_ignore_ascii_case("setLanguage") {
            self.game.set_language(args);
        } else if self.trace && !command.eq_ignore_ascii_case("setVarAndCache") {
            eprintln!("[GFX] [Action] space overlay fscommand: {command}({args})");
        }
        true
    }
}

struct SpaceOverlayLog(bool);

impl LogBackend for SpaceOverlayLog {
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

/// One hosted space combat overlay movie (`bwaui_space_overlay` or
/// `bwaui_space_overlay_foreground`).
pub struct SpaceOverlayMovie {
    player: Arc<Mutex<Player>>,
    executor: NullExecutor,
    bridge: Rc<RefCell<SpaceOverlayBridge>>,
    gpu_blitter: Option<gpu_blit::GpuBlitter>,
    width: u32,
    height: u32,
    scale_factor: f64,
    custom_functions_ready: bool,
}

impl SpaceOverlayMovie {
    /// Load either the background (`foreground == false`) or foreground
    /// (`foreground == true`) space combat overlay movie.
    pub fn new(
        game: Arc<GameData>,
        foreground: bool,
        width: u32,
        height: u32,
        font_swf: Option<&[u8]>,
        shared_gpu: Option<SharedGpu>,
    ) -> Result<Self, String> {
        Self::new_with_scale_factor(game, foreground, width, height, 1.0, font_swf, shared_gpu)
    }

    /// Load either space combat overlay movie at physical dimensions
    /// `(width, height)` and DPI `scale_factor`.
    pub fn new_with_scale_factor(
        game: Arc<GameData>,
        foreground: bool,
        width: u32,
        height: u32,
        scale_factor: f64,
        font_swf: Option<&[u8]>,
        shared_gpu: Option<SharedGpu>,
    ) -> Result<Self, String> {
        let movie_path = if foreground {
            SPACE_OVERLAY_FOREGROUND_PATH
        } else {
            SPACE_OVERLAY_PATH
        };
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
            .map_err(|e| format!("no GPU device for space overlay: {e}"))?;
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
            .movie(movie_path)
            .ok_or_else(|| format!("{movie_path} is not in the install"))?;
        let stem = if foreground {
            "bwaui_space_overlay_foreground"
        } else {
            "bwaui_space_overlay"
        };
        let url = format!("file://{}/{stem}.swf", base.display());
        let movie = ruffle_core::tag_utils::SwfMovieData::from_data(&swf, url, None, None)
            .map_err(|e| format!("{stem} did not read: {e}"))?;

        let trace_enabled = std::env::var_os("OPENHERO_FLASH_TRACE").is_some();
        let bridge = Rc::new(RefCell::new(SpaceOverlayBridge {
            game: game.clone(),
            state: SpaceCombatState::default(),
        }));
        let player = PlayerBuilder::new()
            .with_renderer(renderer)
            .with_navigator(navigator)
            .with_log(SpaceOverlayLog(trace_enabled))
            .with_external_interface(Box::new(SpaceOverlayExternal(bridge.clone())))
            .with_fs_commands(Box::new(SpaceOverlayFsCommands {
                game: game.clone(),
                trace: trace_enabled,
            }))
            .with_movie(movie)
            .with_viewport_dimensions(width, height, scale_factor)
            .with_scale_mode(StageScaleMode::NoScale, true)
            .with_align(StageAlign::TOP | StageAlign::LEFT, true)
            .with_autoplay(true)
            .build();

        let mut custom_functions_ready = false;
        {
            let mut guard = player.lock().map_err(|_| "space overlay player poisoned")?;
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
            player,
            executor,
            bridge,
            gpu_blitter,
            width,
            height,
            scale_factor,
            custom_functions_ready,
        })
    }

    pub fn set_state(&mut self, state: SpaceCombatState) {
        self.bridge.borrow_mut().state = state;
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
