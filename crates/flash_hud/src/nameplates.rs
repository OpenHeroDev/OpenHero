//! SWTOR's Scaleform floating nameplate movie (`bwaui_nameplates.gfx`),
//! hosted in Ruffle alongside `ui_hud.gfx`.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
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

/// Distance and scale settings matching SWTOR's six nameplate configuration
/// keys (`NameplateMinimumDistance`, `NameplateMaximumDistance`,
/// `NameplateMinimumScale`, `NameplateMaximumScale`, `NameplateScaleModifier`,
/// and `NameplateDepth`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct NameplateConfig {
    pub minimum_distance: f32,
    pub maximum_distance: f32,
    pub minimum_scale: f32,
    pub maximum_scale: f32,
    pub scale_modifier: f32,
    pub depth: f32,
}

impl Default for NameplateConfig {
    fn default() -> Self {
        Self {
            minimum_distance: 5.0,
            maximum_distance: 60.0,
            minimum_scale: 0.55,
            maximum_scale: 1.0,
            scale_modifier: 1.0,
            depth: 100.0,
        }
    }
}

impl NameplateConfig {
    /// Compute the Flash `_xscale`/`_yscale` percentage for an actor at
    /// `distance` metres with the movie's `screen_scale`.
    pub fn scale_percent(&self, distance: f32, screen_scale: f32) -> f64 {
        let span = (self.maximum_distance - self.minimum_distance).max(0.001);
        let t = ((distance - self.minimum_distance) / span).clamp(0.0, 1.0);
        let dist_scale = self.maximum_scale + (self.minimum_scale - self.maximum_scale) * t;
        let combined = (dist_scale * self.scale_modifier * screen_scale).clamp(0.15, 2.5);
        f64::from(combined) * 100.0
    }
}

/// One projected actor nameplate for the current frame.
#[derive(Debug, Clone, PartialEq)]
pub struct NameplateEntry {
    pub id: u64,
    pub name: String,
    pub title: String,
    pub health_ratio: f32,
    pub screen_x: f32,
    pub screen_y: f32,
    pub distance: f32,
    pub hostile: bool,
    /// Hostile but fights only when attacked: SWTOR names these in yellow
    /// rather than red.
    pub neutral: bool,
    pub selected: bool,
    pub visible: bool,
}

struct NameplateBridge {
    game: Arc<GameData>,
    screen_scale: f32,
    colours: Option<Vec<String>>,
}

struct NameplateExternal(Rc<RefCell<NameplateBridge>>);

impl ExternalInterfaceProvider for NameplateExternal {
    fn call_method(&self, _context: &mut UpdateContext<'_>, name: &str, args: &[Value]) -> Value {
        let mut bridge = self.0.borrow_mut();
        match name {
            "openhero_setNameplatesScreenScale" => {
                if let Some(Value::Number(s)) = args.first()
                    && s.is_finite()
                    && *s > 0.0
                {
                    bridge.screen_scale = *s as f32;
                }
                Value::Undefined
            }
            "getsColorData" => {
                let game = bridge.game.clone();
                let colours = bridge
                    .colours
                    .get_or_insert_with(|| game.colour_table())
                    .clone();
                Value::List(colours.into_iter().map(Value::String).collect())
            }
            _ => Value::Undefined,
        }
    }

    fn on_callback_available(&self, _name: &str) {}

    fn get_id(&self) -> Option<String> {
        None
    }
}

struct NameplateFsCommands {
    game: Arc<GameData>,
    trace: bool,
}

impl FsCommandProvider for NameplateFsCommands {
    fn on_fs_command(&self, command: &str, args: &str) -> bool {
        if command.eq_ignore_ascii_case("setLanguage") {
            self.game.set_language(args);
        } else if self.trace && !command.eq_ignore_ascii_case("setVarAndCache") {
            eprintln!("[GFX] [Action] nameplate fscommand: {command}({args})");
        }
        true
    }
}

struct NameplateLog(bool);

impl LogBackend for NameplateLog {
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

/// Quantized snapshot of one nameplate's last synced state, used to skip
/// redundant `sync_nameplate` calls and GPU redraws when nothing changed.
#[derive(Debug, Clone, PartialEq, Eq)]
struct CachedNameplate {
    screen_x_half_px: i32,
    screen_y_half_px: i32,
    scale_tenths: i32,
    depth_order: i32,
    in_range: bool,
    name: String,
    title: String,
    health_milli: i32,
    hostility: u8,
    selected: bool,
}

fn sanitize_scale_factor(scale_factor: f64) -> f64 {
    if scale_factor.is_finite() && scale_factor > 0.0 {
        scale_factor
    } else {
        1.0
    }
}

/// Hosted `bwaui_nameplates.gfx` Scaleform movie.
pub struct NameplateMovie {
    player: Arc<Mutex<Player>>,
    executor: NullExecutor,
    bridge: Rc<RefCell<NameplateBridge>>,
    gpu_blitter: Option<gpu_blit::GpuBlitter>,
    config: NameplateConfig,
    active_ids: HashSet<u64>,
    cached: HashMap<u64, CachedNameplate>,
    scratch_next_ids: HashSet<u64>,
    scratch_removed: Vec<u64>,
    scratch_order: Vec<usize>,
    scratch_changed: Vec<(usize, f64, f64, f64, i32, bool, u8)>,
    width: u32,
    height: u32,
    scale_factor: f64,
    loaded_signaled: bool,
    dirty: bool,
}

impl NameplateMovie {
    /// Load `bwaui_nameplates.gfx` from `game`, reusing `font_swf` and
    /// optionally the host's shared `wgpu` device.
    pub fn new(
        game: Arc<GameData>,
        width: u32,
        height: u32,
        font_swf: Option<&[u8]>,
        shared_gpu: Option<SharedGpu>,
    ) -> Result<Self, String> {
        Self::new_with_scale_factor(game, width, height, 1.0, font_swf, shared_gpu)
    }

    /// Load `bwaui_nameplates.gfx` at physical dimensions `(width, height)`
    /// and DPI `scale_factor` so Ruffle tessellates vector text natively.
    pub fn new_with_scale_factor(
        game: Arc<GameData>,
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
            .map_err(|e| format!("no GPU device for nameplates: {e}"))?;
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
            .movie("bwaui_nameplates")
            .ok_or("bwaui_nameplates is not in the install")?;
        let url = format!("file://{}/bwaui_nameplates.swf", base.display());
        let movie = ruffle_core::tag_utils::SwfMovieData::from_data(&swf, url, None, None)
            .map_err(|e| format!("bwaui_nameplates did not read: {e}"))?;

        let config = game.nameplate_config();
        let trace_enabled = std::env::var_os("OPENHERO_FLASH_TRACE").is_some();
        let bridge = Rc::new(RefCell::new(NameplateBridge {
            game: game.clone(),
            screen_scale: 1.0,
            colours: None,
        }));
        let player = PlayerBuilder::new()
            .with_renderer(renderer)
            .with_navigator(navigator)
            .with_log(NameplateLog(trace_enabled))
            .with_external_interface(Box::new(NameplateExternal(bridge.clone())))
            .with_fs_commands(Box::new(NameplateFsCommands {
                game: game.clone(),
                trace: trace_enabled,
            }))
            .with_movie(movie)
            .with_viewport_dimensions(width, height, scale_factor)
            .with_scale_mode(StageScaleMode::NoScale, true)
            .with_align(StageAlign::TOP | StageAlign::LEFT, true)
            .with_autoplay(true)
            .build();

        let mut loaded_signaled = false;
        {
            let mut guard = player.lock().map_err(|_| "nameplate player is poisoned")?;
            guard.set_window_mode("transparent");
            if let Some(bytes) = font_swf {
                let _ = crate::register_font_library(&mut guard, bytes);
            } else if let Some(bytes) = game.font_library() {
                let _ = crate::register_font_library(&mut guard, &bytes);
            }
            guard.mutate_with_update_context(|ctx| {
                loaded_signaled = ruffle_core::external::bind_nameplate_host_functions(ctx);
            });
        }

        Ok(Self {
            player,
            executor,
            bridge,
            gpu_blitter,
            config,
            active_ids: HashSet::new(),
            cached: HashMap::new(),
            scratch_next_ids: HashSet::new(),
            scratch_removed: Vec::new(),
            scratch_order: Vec::new(),
            scratch_changed: Vec::new(),
            width,
            height,
            scale_factor,
            loaded_signaled,
            dirty: true,
        })
    }

    /// Whether the nameplate movie has finished binding and signaled ready
    /// (`OnNameplateLoaded`).
    pub fn is_loaded(&self) -> bool {
        self.loaded_signaled
    }

    pub fn config(&self) -> NameplateConfig {
        self.config
    }

    pub fn set_config(&mut self, config: NameplateConfig) {
        if self.config == config {
            return;
        }
        self.config = config;
        self.cached.clear();
        self.dirty = true;
    }

    pub fn scale_factor(&self) -> f64 {
        self.scale_factor
    }

    pub fn set_scale_factor(&mut self, scale_factor: f64) {
        self.resize_with_scale(self.width, self.height, scale_factor);
    }

    pub fn has_active(&self) -> bool {
        !self.active_ids.is_empty()
    }

    pub fn is_dirty(&self) -> bool {
        self.dirty
    }

    pub fn tick(&mut self, dt: Duration) {
        self.executor.run();
        if let Ok(mut player) = self.player.lock() {
            player.tick(FloatDuration::from_std(dt));
            if !self.loaded_signaled {
                let mut ready_now = false;
                player.mutate_with_update_context(|ctx| {
                    ready_now = ruffle_core::external::bind_nameplate_host_functions(ctx);
                });
                if ready_now {
                    self.loaded_signaled = true;
                }
            }
            if player.needs_render() {
                self.dirty = true;
            }
        }
        self.executor.run();
    }

    /// Reconcile the movie's active nameplates against `entries`, sorting
    /// back-to-front by camera distance using `NameplateDepth` as base depth.
    /// Diffs against cached previous state (with screen coordinates quantized
    /// to 0.5 px) so unchanged entries skip `sync_nameplate` and redraws.
    pub fn sync(&mut self, entries: &[NameplateEntry]) {
        if entries.is_empty() {
            if !self.active_ids.is_empty() {
                self.clear();
            }
            return;
        }
        self.scratch_next_ids.clear();
        self.scratch_next_ids
            .extend(entries.iter().map(|entry| entry.id));

        self.scratch_removed.clear();
        self.scratch_removed.extend(
            self.active_ids
                .iter()
                .copied()
                .filter(|id| !self.scratch_next_ids.contains(id)),
        );

        self.scratch_order.clear();
        self.scratch_order.extend(0..entries.len());
        self.scratch_order.sort_by(|&a, &b| {
            entries[b]
                .distance
                .partial_cmp(&entries[a].distance)
                .unwrap_or(std::cmp::Ordering::Equal)
                .then_with(|| entries[a].id.cmp(&entries[b].id))
        });

        let base_depth = self.config.depth.max(1.0) as i32;
        let screen_scale = self.bridge.borrow().screen_scale;
        let config = self.config;
        let inv_scale = (1.0 / self.scale_factor) as f32;

        self.scratch_changed.clear();
        for (rank, &idx) in self.scratch_order.iter().enumerate() {
            let entry = &entries[idx];
            let scale_pct = config.scale_percent(entry.distance, screen_scale);
            let in_range = entry.visible
                && entry.distance >= 0.0
                && entry.distance <= config.maximum_distance;
            let depth_order = base_depth.saturating_add(rank as i32);
            let hostility = match (entry.hostile, entry.neutral) {
                (true, false) => 2,
                (true, true) => 1,
                _ => 0,
            };
            let stage_x = entry.screen_x * inv_scale;
            let stage_y = entry.screen_y * inv_scale;
            let screen_x_half_px = (stage_x * 2.0).round() as i32;
            let screen_y_half_px = (stage_y * 2.0).round() as i32;
            let scale_tenths = (scale_pct * 10.0).round() as i32;
            let health_milli = (entry.health_ratio * 1000.0).round() as i32;

            let unchanged = self.cached.get(&entry.id).is_some_and(|prev| {
                prev.screen_x_half_px == screen_x_half_px
                    && prev.screen_y_half_px == screen_y_half_px
                    && prev.scale_tenths == scale_tenths
                    && prev.depth_order == depth_order
                    && prev.in_range == in_range
                    && prev.health_milli == health_milli
                    && prev.hostility == hostility
                    && prev.selected == entry.selected
                    && prev.name == entry.name
                    && prev.title == entry.title
            });
            if !unchanged {
                self.cached.insert(
                    entry.id,
                    CachedNameplate {
                        screen_x_half_px,
                        screen_y_half_px,
                        scale_tenths,
                        depth_order,
                        in_range,
                        name: entry.name.clone(),
                        title: entry.title.clone(),
                        health_milli,
                        hostility,
                        selected: entry.selected,
                    },
                );
                self.scratch_changed.push((
                    idx,
                    f64::from(screen_x_half_px) * 0.5,
                    f64::from(screen_y_half_px) * 0.5,
                    scale_pct,
                    depth_order,
                    in_range,
                    hostility,
                ));
            }
        }

        for id in &self.scratch_removed {
            self.cached.remove(id);
        }
        std::mem::swap(&mut self.active_ids, &mut self.scratch_next_ids);

        let had_changes = !self.scratch_removed.is_empty() || !self.scratch_changed.is_empty();
        if let Ok(mut player) = self.player.lock() {
            if had_changes {
                let removed = &self.scratch_removed;
                let changed = &self.scratch_changed;
                player.mutate_with_update_context(|ctx| {
                    for id in removed {
                        ruffle_core::external::destroy_nameplate(ctx, *id);
                    }
                    for &(idx, qx, qy, scale_pct, depth_order, in_range, hostility) in changed {
                        let entry = &entries[idx];
                        ruffle_core::external::sync_nameplate(
                            ctx,
                            entry.id,
                            qx,
                            qy,
                            scale_pct,
                            depth_order,
                            in_range,
                            &entry.name,
                            &entry.title,
                            f64::from(entry.health_ratio),
                            hostility,
                            entry.selected,
                        );
                    }
                });
                self.dirty = true;
            } else if player.needs_render() {
                self.dirty = true;
            }
        }
    }

    pub fn clear(&mut self) {
        if self.active_ids.is_empty() {
            return;
        }
        if let Ok(mut player) = self.player.lock() {
            let ids = &self.active_ids;
            player.mutate_with_update_context(|ctx| {
                // Each plate's clip off the stage first: clearing the
                // registry alone leaves them drawn where they last stood.
                for id in ids {
                    ruffle_core::external::destroy_nameplate(ctx, *id);
                }
                ruffle_core::external::clear_nameplates(ctx);
            });
        }
        self.active_ids.clear();
        self.cached.clear();
        self.dirty = true;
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
        let scale_changed = (scale_factor - self.scale_factor).abs() >= 1e-4;
        self.width = w;
        self.height = h;
        self.scale_factor = scale_factor;
        if scale_changed {
            self.cached.clear();
        }
        if let Ok(mut player) = self.player.lock() {
            player.set_viewport_dimensions(ViewportDimensions {
                width: w,
                height: h,
                scale_factor,
            });
        }
        self.dirty = true;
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
        self.dirty = false;
        Some((w, h, tex, view))
    }

    pub fn render_to_gpu_into_target(&mut self, target: &gpu_blit::DrawTarget) -> Option<(u32, u32)> {
        let blitter = self.gpu_blitter.as_mut()?;
        let mut player = self.player.lock().ok()?;
        player.render();
        let renderer = <dyn std::any::Any>::downcast_mut::<WgpuRenderBackend<TextureTarget>>(
            player.renderer_mut(),
        )?;
        let target_src = renderer.target();
        let (w, h) = (target_src.size.width, target_src.size.height);
        if target.texture.format() == wgpu::TextureFormat::Rgba8Unorm
            && target.width == w
            && target.height == h
        {
            blitter.copy_into(&target_src.texture, &target.texture, w, h);
        } else {
            blitter.blit_into(&target_src.texture, &target.view);
        }
        self.dirty = false;
        Some((w, h))
    }

    pub fn render_to_gpu_into(&mut self, target_view: &wgpu::TextureView) -> Option<(u32, u32)> {
        let blitter = self.gpu_blitter.as_mut()?;
        let mut player = self.player.lock().ok()?;
        player.render();
        let renderer = <dyn std::any::Any>::downcast_mut::<WgpuRenderBackend<TextureTarget>>(
            player.renderer_mut(),
        )?;
        let target = renderer.target();
        let (w, h) = (target.size.width, target.size.height);
        blitter.blit_into(&target.texture, target_view);
        self.dirty = false;
        Some((w, h))
    }

    pub fn render_into(&mut self, out: &mut Vec<u8>) -> Option<(u32, u32)> {
        let mut player = self.player.lock().ok()?;
        player.render();
        let renderer = <dyn std::any::Any>::downcast_mut::<WgpuRenderBackend<TextureTarget>>(
            player.renderer_mut(),
        )?;
        let dims = renderer.capture_frame_into(out, false)?;
        self.dirty = false;
        Some(dims)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scale_for_distance_interpolates_and_clamps() {
        let cfg = NameplateConfig::default();
        assert!((cfg.scale_percent(0.0, 1.0) - 100.0).abs() < 1e-3);
        assert!((cfg.scale_percent(5.0, 1.0) - 100.0).abs() < 1e-3);
        assert!((cfg.scale_percent(60.0, 1.0) - 55.0).abs() < 1e-3);
        assert!((cfg.scale_percent(120.0, 1.0) - 55.0).abs() < 1e-3);
        assert!((cfg.scale_percent(5.0, 1.5) - 150.0).abs() < 1e-3);
    }
}
