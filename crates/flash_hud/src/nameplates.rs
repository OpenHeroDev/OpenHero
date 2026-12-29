//! SWTOR's Scaleform floating nameplate movie (`bwaui_nameplates.gfx`),
//! hosted in Ruffle alongside `ui_hud.gfx`.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use ruffle_core::context::UpdateContext;
use ruffle_core::external::{ExternalInterfaceProvider, FsCommandProvider, Value};
use ruffle_core::{StageAlign, StageScaleMode};
use ruffle_render_wgpu::wgpu;

use crate::draw_quality::DrawQuality;
use crate::game::GameData;
use crate::{MovieHost, MovieHostBuilder, PhysicalPx, SharedGpu, SwfFontCache, gpu_blit};

const MAX_SECONDARY_COMMANDS: usize = 4096;

/// Child indicator clips on `bwaui_nameplates`'s `Nameplate` component that
/// are not driven by [`NameplateEntry`] (including `mc_heraldryContainer`,
/// which holds `template_circle` on the left of the nameplate).
const UNUSED_INDICATOR_CLIPS: &[&str] = &[
    "mc_heraldryContainer",
    "mc_classIndicatorMC",
    "mc_LFG",
    "mc_flair",
    "mc_toughnessIndicator",
    "mc_castBarContainer",
    "mc_staminaBarContainer",
];

fn hide_unused_indicators(ctx: &mut UpdateContext<'_>, id: u64) -> bool {
    let mut hid_any = false;
    for clip in UNUSED_INDICATOR_CLIPS {
        let path = format!("_root.__openhero_nameplates.{id}.m_movieClip.{clip}");
        if ruffle_core::external::set_avm1_path(ctx, &path, "_visible", Value::Bool(false)) {
            hid_any = true;
        }
    }
    hid_any
}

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
    pub screen_x: PhysicalPx,
    pub screen_y: PhysicalPx,
    pub distance: f32,
    pub hostile: bool,
    /// Hostile but fights only when attacked: SWTOR names these in yellow
    /// rather than red.
    pub neutral: bool,
    /// A friendly NPC that is not the player's companion: named in blue.
    pub friend: bool,
    pub selected: bool,
    pub visible: bool,
    pub show_health_bar: bool,
    pub scale_with_distance: bool,
}

struct NameplateBridge {
    game: Arc<GameData>,
    screen_scale: f32,
    colours: Option<Vec<String>>,
    commands: Vec<(String, Vec<Value>)>,
    warned_overflow: bool,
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
            _ => {
                if name.starts_with("cmd") {
                    if bridge.commands.len() < MAX_SECONDARY_COMMANDS {
                        bridge.commands.push((name.to_string(), args.to_vec()));
                    } else if !bridge.warned_overflow {
                        bridge.warned_overflow = true;
                        eprintln!(
                            "flash hud: nameplate command queue exceeded {MAX_SECONDARY_COMMANDS} entries; dropping overflow"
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
    show_health_bar: bool,
}

/// Hosted `bwaui_nameplates.gfx` Scaleform movie.
pub struct NameplateMovie {
    host: MovieHost,
    bridge: Rc<RefCell<NameplateBridge>>,
    config: NameplateConfig,
    active_ids: HashSet<u64>,
    icons_hidden: HashSet<u64>,
    cached: HashMap<u64, CachedNameplate>,
    scratch_next_ids: HashSet<u64>,
    scratch_removed: Vec<u64>,
    scratch_order: Vec<usize>,
    scratch_changed: Vec<(usize, f64, f64, f64, i32, bool, u8)>,
    loaded_signaled: bool,
    dirty: bool,
    force_full_redraw: bool,
    draw_quality: DrawQuality,
    /// Whether any plate of the last [`Self::sync`] shows.
    any_visible: bool,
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
        Self::new_with_font_cache(
            game,
            width,
            height,
            scale_factor,
            None,
            font_swf,
            shared_gpu,
        )
    }

    /// Load `bwaui_nameplates.gfx` using an optional pre-parsed `Arc<SwfFontCache>`.
    pub fn new_with_font_cache(
        game: Arc<GameData>,
        width: u32,
        height: u32,
        scale_factor: f64,
        font_cache: Option<Arc<SwfFontCache>>,
        font_swf: Option<&[u8]>,
        shared_gpu: Option<SharedGpu>,
    ) -> Result<Self, String> {
        let config = game.nameplate_config();
        let trace_enabled = std::env::var_os("OPENHERO_FLASH_TRACE").is_some();
        let bridge = Rc::new(RefCell::new(NameplateBridge {
            game: game.clone(),
            screen_scale: 1.0,
            colours: None,
            commands: Vec::new(),
            warned_overflow: false,
        }));
        let host = MovieHostBuilder::new()
            .with_external_interface(Box::new(NameplateExternal(bridge.clone())))
            .with_fs_commands(Box::new(NameplateFsCommands {
                game: game.clone(),
                trace: trace_enabled,
            }))
            .with_stage_align(StageAlign::TOP | StageAlign::LEFT)
            .with_scale_mode(StageScaleMode::NoScale)
            .with_font_cache(font_cache)
            .with_font_swf(font_swf)
            .build(
                &game,
                "bwaui_nameplates",
                "bwaui_nameplates",
                width,
                height,
                scale_factor,
                shared_gpu,
            )?;

        let mut loaded_signaled = false;
        let draw_quality = {
            let mut guard = host
                .player
                .lock()
                .map_err(|_| "the nameplates' player is poisoned")?;
            guard.mutate_with_update_context(|ctx| {
                loaded_signaled = ruffle_core::external::bind_nameplate_host_functions(ctx);
            });
            DrawQuality::new("SWTOR nameplates", &mut guard, host.gpu_blitter.as_ref())
        };

        Ok(Self {
            host,
            bridge,
            config,
            active_ids: HashSet::new(),
            icons_hidden: HashSet::new(),
            cached: HashMap::new(),
            scratch_next_ids: HashSet::new(),
            scratch_removed: Vec::new(),
            scratch_order: Vec::new(),
            scratch_changed: Vec::new(),
            loaded_signaled,
            dirty: true,
            force_full_redraw: true,
            draw_quality,
            any_visible: false,
        })
    }

    /// Drain any `cmd*` calls forwarded by `bwaui_nameplates`.
    pub fn take_commands(&mut self) -> Vec<(String, Vec<Value>)> {
        std::mem::take(&mut self.bridge.borrow_mut().commands)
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
        self.host.scale_factor
    }

    pub fn set_scale_factor(&mut self, scale_factor: f64) {
        self.resize_with_scale(self.host.width, self.host.height, scale_factor);
    }

    pub fn has_active(&self) -> bool {
        !self.active_ids.is_empty()
    }

    /// Whether any plate shows: one in range that the host does not hide.
    pub fn has_visible(&self) -> bool {
        self.any_visible
    }

    pub fn is_dirty(&self) -> bool {
        self.dirty
    }

    pub fn tick(&mut self, dt: Duration) {
        self.host.tick(dt);
        if let Ok(mut player) = self.host.player.lock() {
            if self.draw_quality.settle(&mut player) {
                self.dirty = true;
                self.force_full_redraw = true;
            }
            self.draw_quality.log();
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
            if !self.active_ids.is_empty() && self.icons_hidden.len() < self.active_ids.len() {
                let pending: Vec<u64> = self
                    .active_ids
                    .iter()
                    .copied()
                    .filter(|id| !self.icons_hidden.contains(id))
                    .collect();
                if !pending.is_empty() {
                    let mut newly_hidden = Vec::new();
                    player.mutate_with_update_context(|ctx| {
                        for id in pending {
                            let loaded = ruffle_core::external::get_avm1_path(
                                ctx,
                                &format!("_root.__openhero_nameplates.{id}"),
                                "m_loaded",
                            )
                            .is_some_and(|v| v == "true");
                            if loaded {
                                if hide_unused_indicators(ctx, id) {
                                    self.dirty = true;
                                }
                                newly_hidden.push(id);
                            }
                        }
                    });
                    self.icons_hidden.extend(newly_hidden);
                }
            }
        }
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
        let scale_factor = self.host.scale_factor;

        self.scratch_changed.clear();
        self.any_visible = false;
        for (rank, &idx) in self.scratch_order.iter().enumerate() {
            let entry = &entries[idx];
            let scale_pct = if entry.scale_with_distance {
                config.scale_percent(entry.distance, screen_scale)
            } else {
                f64::from((config.scale_modifier * screen_scale).clamp(0.15, 2.5)) * 100.0
            };
            let in_range =
                entry.visible && entry.distance >= 0.0 && entry.distance <= config.maximum_distance;
            self.any_visible |= in_range;
            let depth_order = base_depth.saturating_add(rank as i32);
            let hostility = match (entry.hostile, entry.neutral) {
                (true, false) => 2,
                (true, true) => 1,
                (false, _) if entry.friend => 3,
                _ => 0,
            };
            let stage_x = entry.screen_x.to_logical(scale_factor).get();
            let stage_y = entry.screen_y.to_logical(scale_factor).get();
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
                    && prev.show_health_bar == entry.show_health_bar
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
                        show_health_bar: entry.show_health_bar,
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
            self.icons_hidden.remove(id);
        }
        std::mem::swap(&mut self.active_ids, &mut self.scratch_next_ids);

        let had_changes = !self.scratch_removed.is_empty() || !self.scratch_changed.is_empty();
        if let Ok(mut player) = self.host.player.lock() {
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
                        let plate_path = format!("_root.__openhero_nameplates.{}", entry.id);
                        let _ = ruffle_core::external::call_avm1_path(
                            ctx,
                            &plate_path,
                            "setAlwaysShowHP",
                            vec![Value::Bool(entry.show_health_bar)],
                        );
                        let hp_bar_path = format!("{plate_path}.m_movieClip.m_healthBar");
                        let _ = ruffle_core::external::set_avm1_path(
                            ctx,
                            &hp_bar_path,
                            "_visible",
                            Value::Bool(entry.show_health_bar),
                        );
                        hide_unused_indicators(ctx, entry.id);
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
        if let Ok(mut player) = self.host.player.lock() {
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
        self.any_visible = false;
        self.icons_hidden.clear();
        self.cached.clear();
        self.dirty = true;
        self.force_full_redraw = true;
    }

    pub fn resize(&mut self, width: u32, height: u32) {
        self.resize_with_scale(width, height, self.host.scale_factor);
    }

    pub fn resize_with_scale(&mut self, width: u32, height: u32, scale_factor: f64) {
        let prev_sf = self.host.scale_factor;
        // The host cleared its image for the new size, so it needs a picture
        // even when the size turns out to be the old one.
        self.dirty = true;
        self.force_full_redraw = true;
        if let Ok(mut player) = self.host.player.lock() {
            player.request_render();
        }
        if !self.host.resize_with_scale(width, height, scale_factor) {
            return;
        }
        if (self.host.scale_factor - prev_sf).abs() >= 1e-4 {
            self.cached.clear();
        }
    }

    /// Whether `target` is new and still needs the plates' picture.
    pub(crate) fn needs_present(&self, target: &gpu_blit::DrawTarget) -> bool {
        self.host
            .gpu_blitter
            .as_ref()
            .is_some_and(|b| !b.holds_picture(target))
    }

    /// Before a draw: a dirty movie is drawn whole, and the draw is timed now
    /// and then.
    fn start_draw(&mut self, dirty: bool) {
        let full = std::mem::take(&mut self.force_full_redraw) || dirty;
        if let Ok(mut player) = self.host.player.lock() {
            if full {
                player.set_damage_rect(None);
            }
            self.draw_quality.start(&mut player);
        }
    }

    /// After a draw. A lower quality needs the whole picture again.
    fn note_drawn(&mut self) {
        if let Ok(mut player) = self.host.player.lock()
            && self.draw_quality.drawn(&mut player, true)
        {
            self.dirty = true;
            self.force_full_redraw = true;
        }
    }

    // Each of these answers `None`, and leaves nothing dirty, when the movie
    // stepped but its picture stayed the same.
    pub fn render_to_gpu(
        &mut self,
    ) -> Option<(
        u32,
        u32,
        wgpu::Texture,
        wgpu::TextureView,
        std::sync::Arc<()>,
    )> {
        let dirty = std::mem::take(&mut self.dirty);
        self.start_draw(dirty);
        let drawn = self.host.render_to_gpu_with_force(dirty);
        self.note_drawn();
        drawn
    }

    pub fn render_to_gpu_into_target(
        &mut self,
        target: &gpu_blit::DrawTarget,
    ) -> Option<(u32, u32)> {
        let dirty = std::mem::take(&mut self.dirty);
        self.start_draw(dirty);
        let drawn = self
            .host
            .render_to_gpu_into_target_with_force(target, dirty);
        self.note_drawn();
        drawn
    }

    pub fn render_to_gpu_into(&mut self, target_view: &wgpu::TextureView) -> Option<(u32, u32)> {
        let blitter = self.host.gpu_blitter.as_mut()?;
        let mut player = self.host.player.lock().ok()?;
        let dirty = std::mem::take(&mut self.dirty);
        if self.force_full_redraw || dirty {
            self.force_full_redraw = false;
            player.set_damage_rect(None);
        }
        if !(dirty || player.needs_render()) || !player.render() {
            return None;
        }
        let renderer = <dyn std::any::Any>::downcast_mut::<
            ruffle_render_wgpu::backend::WgpuRenderBackend<
                ruffle_render_wgpu::target::TextureTarget,
            >,
        >(player.renderer_mut())?;
        let target = renderer.target();
        let (w, h) = (target.size.width, target.size.height);
        blitter.blit_into(&target.texture, target_view);
        Some((w, h))
    }

    pub fn render_into(&mut self, out: &mut Vec<u8>) -> Option<(u32, u32)> {
        let dirty = std::mem::take(&mut self.dirty);
        self.start_draw(dirty);
        let drawn = self.host.render_into_with_force(out, dirty);
        self.note_drawn();
        drawn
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
