//! Tight-rect secondary Ruffle `Player` host for isolated AVM2 (AS3) mod SWFs.
//!
//! Unlike `ui_hud.swf` (which hosts AVM1 custom menus inside the primary HUD
//! player), an ActionScript 3 mod SWF cannot execute inside an AVM1 movie.
//! [`Avm2MenuHost`] allocates a tight-rect `Player` sized to the menu's actual
//! pixel bounds, shares [`Descriptors`] (`RP-07`) and [`SwfFontCache`]
//! (`AS-02`) with the main HUD, renders directly into a host [`DrawTarget`]
//! without ping-pong blitting, and pauses ticking while hidden.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use ruffle_core::backend::navigator::{NullExecutor, NullNavigatorBackend};
use ruffle_core::{
    FloatDuration, Player, PlayerBuilder, StageAlign, StageScaleMode, ViewportDimensions,
};
use ruffle_render_wgpu::backend::WgpuRenderBackend;
use ruffle_render_wgpu::target::TextureTarget;
use ruffle_render_wgpu::wgpu;

use crate::backends::{ClipboardBridge, Log, SwtorFsCommands, SwtorUiBackend};
use crate::bridge::{Bridge, Game};
use crate::custom_menu::CustomMenuEvent;
use crate::game::GameData;
use crate::gpu_blit::{DrawTarget, GpuBlitter};
use crate::{KeyInput, Mouse, SharedGpu, Value, build_renderer, make_player_hooks, movie_folder};

/// Tight-rect secondary Ruffle host for an isolated AVM2 (ActionScript 3) mod SWF.
pub struct Avm2MenuHost {
    menu_id: String,
    player: Arc<Mutex<Player>>,
    executor: NullExecutor,
    bridge: Rc<RefCell<Bridge>>,
    gpu_blitter: Option<GpuBlitter>,
    width: u32,
    height: u32,
    scale_factor: f64,
    visible: bool,
}

impl Avm2MenuHost {
    /// Create a new tight-rect AVM2 host for `swf_bytes`, sized to `(width, height)`.
    ///
    /// Shares `Arc<Descriptors>` via `shared_gpu` (`RP-07`) and `Arc<SwfFontCache>`
    /// from `game` (`AS-02`).
    pub fn new(
        menu_id: impl Into<String>,
        swf_bytes: &[u8],
        game: Arc<GameData>,
        width: u32,
        height: u32,
        scale_factor: f64,
        shared_gpu: Option<SharedGpu>,
    ) -> Result<Self, String> {
        let menu_id = menu_id.into();
        let width = width.max(1);
        let height = height.max(1);
        let scale_factor = if scale_factor.is_finite() && scale_factor > 0.0 {
            scale_factor
        } else {
            1.0
        };

        let (renderer, gpu_blitter) = build_renderer(width, height, shared_gpu, &menu_id)?;
        let base = movie_folder()?;
        let executor = NullExecutor::new();
        let (local_files, translator, image_provider) = make_player_hooks(&game);
        let navigator = NullNavigatorBackend::with_base_path(&base, &executor)
            .map_err(|e| e.to_string())?
            .with_local_files(local_files);
        let url = format!("file://{}/{menu_id}.swf", base.display());
        let movie = ruffle_core::tag_utils::SwfMovieData::from_data(swf_bytes, url, None, None)
            .map_err(|e| format!("AVM2 menu '{menu_id}' did not parse: {e}"))?;

        let mut bridge_val = Bridge::new(game.clone());
        bridge_val.set_viewport_size(width, height);
        let bridge = Rc::new(RefCell::new(bridge_val));
        let trace_enabled = std::env::var_os("OPENHERO_FLASH_TRACE").is_some();

        let player = PlayerBuilder::new()
            .with_renderer(renderer)
            .with_navigator(navigator)
            .with_ui(SwtorUiBackend::new(ClipboardBridge::new()))
            .with_log(Log(trace_enabled))
            .with_external_interface(Box::new(Game(bridge.clone())))
            .with_fs_commands(Box::new(SwtorFsCommands {
                bridge: bridge.clone(),
                trace: trace_enabled,
            }))
            .with_text_translator(translator)
            .with_image_provider(image_provider)
            .with_movie(movie)
            .with_viewport_dimensions(width, height, scale_factor)
            .with_scale_mode(StageScaleMode::NoScale, true)
            .with_align(StageAlign::TOP | StageAlign::LEFT, true)
            .with_autoplay(true)
            .build();

        {
            let mut guard = player
                .lock()
                .map_err(|_| format!("AVM2 menu '{menu_id}' player poisoned"))?;
            guard.set_window_mode("transparent");
            if let Some(cache) = game.swf_font_cache() {
                guard.register_swf_font_cache(&cache);
            }
        }

        Ok(Self {
            menu_id,
            player,
            executor,
            bridge,
            gpu_blitter,
            width,
            height,
            scale_factor,
            visible: true,
        })
    }

    pub fn menu_id(&self) -> &str {
        &self.menu_id
    }

    pub fn is_visible(&self) -> bool {
        self.visible
    }

    /// Show or hide the menu. Hidden hosts pause [`Self::tick`] and skip rendering.
    pub fn set_visible(&mut self, visible: bool) {
        self.visible = visible;
        if visible && let Ok(mut player) = self.player.lock() {
            player.request_render();
        }
    }

    pub fn size(&self) -> (u32, u32) {
        (self.width, self.height)
    }

    /// Resize the tight-rect viewport to match updated menu bounds.
    pub fn resize(&mut self, width: u32, height: u32, scale_factor: f64) {
        let width = width.max(1);
        let height = height.max(1);
        let scale_factor = if scale_factor.is_finite() && scale_factor > 0.0 {
            scale_factor
        } else {
            self.scale_factor
        };
        if (width, height) == (self.width, self.height)
            && (scale_factor - self.scale_factor).abs() < 1e-4
        {
            return;
        }
        self.width = width;
        self.height = height;
        self.scale_factor = scale_factor;
        self.bridge.borrow_mut().set_viewport_size(width, height);
        if let Ok(mut player) = self.player.lock() {
            player.set_viewport_dimensions(ViewportDimensions {
                width,
                height,
                scale_factor,
            });
            player.request_render();
        }
    }

    /// Advance the AVM2 player by `dt` when visible. Returns `false` if paused.
    pub fn tick(&mut self, dt: Duration) -> bool {
        if !self.visible {
            return false;
        }
        self.executor.run();
        if let Ok(mut player) = self.player.lock() {
            player.tick(FloatDuration::from_std(dt));
        }
        self.executor.run();
        true
    }

    /// Render directly into `target` without ping-pong blitting.
    pub fn render_into_target(&mut self, target: &DrawTarget) -> Option<(u32, u32)> {
        if !self.visible {
            return None;
        }
        let blitter = self.gpu_blitter.as_mut()?;
        let mut player = self.player.lock().ok()?;
        if !player.needs_render() {
            return None;
        }
        player.render();
        let renderer = <dyn std::any::Any>::downcast_mut::<WgpuRenderBackend<TextureTarget>>(
            player.renderer_mut(),
        )?;
        let source = renderer.target();
        let (w, h) = (source.size.width, source.size.height);
        let texture = source.texture.clone();
        drop(player);
        if target.texture.format() == wgpu::TextureFormat::Rgba8Unorm
            && target.width == w
            && target.height == h
        {
            blitter.copy_into(&texture, &target.texture, w, h);
        } else {
            blitter.blit_into(&texture, &target.view);
        }
        Some((w, h))
    }

    /// Render to an RGBA buffer (useful for headless testing).
    pub fn render_rgba(&mut self) -> Option<(u32, u32, Vec<u8>)> {
        if !self.visible {
            return None;
        }
        let mut player = self.player.lock().ok()?;
        player.render();
        let renderer = <dyn std::any::Any>::downcast_mut::<WgpuRenderBackend<TextureTarget>>(
            player.renderer_mut(),
        )?;
        let mut out = vec![0u8; (self.width as usize) * (self.height as usize) * 4];
        let (w, h) = renderer.capture_frame_into(&mut out, false)?;
        Some((w, h, out))
    }

    pub fn mouse_hits_stage(&self) -> bool {
        if !self.visible {
            return false;
        }
        self.player
            .lock()
            .map(|mut p| p.mouse_hits_stage())
            .unwrap_or(false)
    }

    pub fn mouse(&mut self, event: Mouse) {
        if !self.visible {
            return;
        }
        let ev = crate::mouse_to_player_event(event);
        if let Ok(mut player) = self.player.lock() {
            player.handle_event(ev);
        }
    }

    pub fn key(&mut self, event: KeyInput) {
        if !self.visible {
            return;
        }
        let ev = crate::key_to_player_event(event);
        if let Ok(mut player) = self.player.lock() {
            player.handle_event(ev);
        }
    }

    pub fn call_external_callback(&mut self, name: &str, args: Vec<Value>) -> Option<Value> {
        self.player
            .lock()
            .ok()?
            .call_external_callback(name, args)
    }

    pub fn drain_custom_menu_events(&mut self) -> Vec<CustomMenuEvent> {
        self.bridge.borrow_mut().drain_custom_menu_events()
    }
}
