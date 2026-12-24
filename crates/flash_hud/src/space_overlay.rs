//! SWTOR's Scaleform space combat overlay movies
//! (`/gfx/gfx_production/bwaui_space_overlay.gfx` and
//! `/gfx/gfx_production/bwaui_space_overlay_foreground.gfx`),
//! corresponding to `bwa::SpaceCombat::OverlayDisplay`.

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
    commands: Vec<(String, Vec<Value>)>,
    warned_overflow: bool,
}

struct SpaceOverlayExternal(Rc<RefCell<SpaceOverlayBridge>>);

impl ExternalInterfaceProvider for SpaceOverlayExternal {
    fn call_method(&self, _context: &mut UpdateContext<'_>, name: &str, args: &[Value]) -> Value {
        let mut bridge = self.0.borrow_mut();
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
            _ => {
                if name.starts_with("cmd") {
                    if bridge.commands.len() < MAX_SECONDARY_COMMANDS {
                        bridge.commands.push((name.to_string(), args.to_vec()));
                    } else if !bridge.warned_overflow {
                        bridge.warned_overflow = true;
                        eprintln!(
                            "flash hud: space overlay command queue exceeded {MAX_SECONDARY_COMMANDS} entries; dropping overflow"
                        );
                    }
                }
                Value::Undefined
            }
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

/// One hosted space combat overlay movie (`bwaui_space_overlay` or
/// `bwaui_space_overlay_foreground`).
pub struct SpaceOverlayMovie {
    host: MovieHost,
    bridge: Rc<RefCell<SpaceOverlayBridge>>,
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
        let stem = if foreground {
            "bwaui_space_overlay_foreground"
        } else {
            "bwaui_space_overlay"
        };
        let trace_enabled = std::env::var_os("OPENHERO_FLASH_TRACE").is_some();
        let bridge = Rc::new(RefCell::new(SpaceOverlayBridge {
            game: game.clone(),
            state: SpaceCombatState::default(),
            commands: Vec::new(),
            warned_overflow: false,
        }));
        let host = MovieHostBuilder::new()
            .with_external_interface(Box::new(SpaceOverlayExternal(bridge.clone())))
            .with_fs_commands(Box::new(SpaceOverlayFsCommands {
                game: game.clone(),
                trace: trace_enabled,
            }))
            .with_stage_align(StageAlign::TOP | StageAlign::LEFT)
            .with_scale_mode(StageScaleMode::NoScale)
            .with_font_swf(font_swf)
            .build(
                &game,
                movie_path,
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
            host,
            bridge,
            custom_functions_ready,
        })
    }

    pub fn set_state(&mut self, state: SpaceCombatState) {
        self.bridge.borrow_mut().state = state;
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
