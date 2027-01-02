//! SWTOR's own HUD over the viewer, drawn by the `flash_hud` crate.
//!
//! The HUD runs on a thread of its own. Each frame the viewer fills a [`Feed`]
//! with the player and the target, and this module sends the HUD only what
//! changed, as the game's own events. The newest frame the HUD drew is copied
//! into an image that covers the window, behind the viewer's own panels.
//!
//! The HUD is on by default when the `flash_hud` feature is built, and can be
//! disabled with `OPENHERO_FLASH_HUD=0`. While it is on and
//! ready, the viewer's own combat panels are hidden, so the two do not draw
//! over each other. Conversations, menus and the area picker stay the
//! viewer's own.

pub(crate) mod ability_wheel;
mod alignment;
pub(crate) mod built_saber;
mod char_stats;
pub(crate) mod codex;
pub(crate) mod collections;
mod commands;
mod companion_ui;
pub(crate) mod currencies;
pub(crate) mod custom_menus;
pub(crate) mod death_window;
pub(crate) mod destroy;
mod discipline;
pub(crate) mod docks;
mod exit_prompt;
mod flytext_ui;
pub(crate) mod galaxy_map;
pub(crate) mod galaxy_map_ui;
pub(crate) mod game_windows;
mod gifts;
mod graphics_opts;
mod holocom;
pub(crate) mod input;
pub(crate) mod inventory_ui;
mod kit;
#[cfg(test)]
mod live_trace_tests;
mod loot_ui;
pub(crate) mod mail_ui;
mod map_markers;
mod maps;
mod menubar_ui;
pub(crate) mod mission_reward;
mod mod_hot_reload;
mod new_letters;
mod old_letters;
pub(crate) mod outfitter;
mod panel_data;
mod panels_sync;
mod portraits;
pub mod preferences_ui;
mod render;
mod reply_ball;
mod reply_stick;
pub(crate) mod retail_ui;
pub(crate) mod saber_bench;
mod script_items;
pub(crate) mod sheet_ui;
pub(crate) mod size_bar;
mod sync;
mod tactical_layout;
mod tactical_picker;
mod tactical_timers;
mod tactical_ui;
pub(crate) mod ui_theme;
pub(crate) mod unit_frames;
pub(crate) mod vendor;
mod wardrobe;
mod wardrobe_ui;
pub(crate) mod window_frame;
pub(crate) mod worn_look;

use bevy::prelude::*;
use bevy::render::renderer::{RenderAdapter, RenderDevice, RenderInstance, RenderQueue};
use bevy::render::{ExtractSchedule, Render, RenderApp, RenderSystems};
use flash_hud::HudThread;

pub(crate) use discipline::style_matches_origin;
#[cfg(test)]
pub(crate) use live_trace_tests::LIVE_STATE_LOCK;
use maps::AreaMapCache;
pub(crate) use maps::{redraw_maps, show_taxi_map};
pub(crate) use render::{GameUiFont, GameUiFontBold, change_root};

/// Closes the Escape menu.
pub(crate) fn close_escape_menu(overlay: &mut Overlay) {
    game_windows::set_open(overlay, game_windows::Win::Escape, false);
}

/// Opens or closes the Abilities window.
pub(crate) fn set_abilities_open(overlay: &mut Overlay, open: bool) {
    game_windows::set_open(overlay, game_windows::Win::Abilities, open);
}
use render::{
    FontLibrarySwf, SharedHudGpuBridge, SharedRenderGpu, apply_game_ui_font, force_cpu_readback,
};

/// The HUD's id for the player. Any number works, as long as it stays put.
pub(crate) const PLAYER_ID: f64 = 1.0;
/// Targets are numbered from here, by their sim id.
const TARGET_BASE: f64 = 1000.0;

/// One character as the HUD shows it.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Unit {
    pub sim_id: u64,
    pub name: String,
    pub level: u32,
    pub hp: f64,
    pub max_hp: f64,
    pub resource: f64,
    pub max_resource: f64,
    /// SWTOR `HSLEnums` resource bar style (`ENERGY_STYLE_*`: 1 Force, 2 Focus,
    /// 3 Rage, 4 Energy, 5 Heat, 6..9 Ammo).
    pub resource_style: f64,
    /// Resource regeneration tier (`ENERGY_REGEN_*`: 1 Very Slow .. 4 Fast, 5 Invalid).
    pub energy_regen_tier: f64,
    /// Resource regeneration rate in resource units per second (after alacrity).
    pub energy_regen_rate: f64,
    /// Active secondary class stack count (Centering/Fury, Upper Hand, Supercharge, Energy Lode).
    pub secondary_stacks: u32,
    /// Maximum secondary class stack count (0 when the style has no secondary stack pool).
    pub secondary_max: u32,
    /// True while this unit is stealthed.
    pub stealthed: bool,
    /// True while this unit is in cover.
    pub in_cover: bool,
    /// Current Resolve (Stamina) bar value (`0..=1000`).
    pub resolve: f64,
    /// Remaining Resolve white-bar CC immunity duration in seconds (`0.0` when not immune).
    pub resolve_immune_secs: f64,
    pub npc: bool,
    /// Its rank as the portrait's border shows it (`setCharacterToughness`,
    /// `cbtToughness_*`: 1 none, 3 standard, 4 strong, 5 elite, 7 player,
    /// 8 companion, higher for champions and bosses).
    pub toughness: f64,
    /// The line under the name: a class, or a kind of enemy.
    pub class: String,
    /// Metres from the player; only a target has one.
    pub distance: Option<f64>,
    /// The cast or channel under way, for the cast bar.
    pub cast: Option<Cast>,
    /// When a cast ended this frame due to an interrupt or cancel, `(ability_id, outcome)`
    /// where `outcome` is `CAST_INTERRUPTED` (5) or `CAST_CANCELLED` (4).
    pub cast_end_outcome: Option<(u32, f64)>,
    /// Active buffs (positive) and debuffs (negative) on this unit.
    pub effects: Vec<EffectSlot>,
}

impl Unit {
    /// Take `other`'s values in place, reusing the strings this unit already
    /// holds. A frame where only the health moved allocates nothing.
    fn copy_from(&mut self, other: &Unit) {
        self.sim_id = other.sim_id;
        self.name.clone_from(&other.name);
        self.level = other.level;
        self.hp = other.hp;
        self.max_hp = other.max_hp;
        self.resource = other.resource;
        self.max_resource = other.max_resource;
        self.resource_style = other.resource_style;
        self.energy_regen_tier = other.energy_regen_tier;
        self.energy_regen_rate = other.energy_regen_rate;
        self.secondary_stacks = other.secondary_stacks;
        self.secondary_max = other.secondary_max;
        self.stealthed = other.stealthed;
        self.in_cover = other.in_cover;
        self.resolve = other.resolve;
        self.resolve_immune_secs = other.resolve_immune_secs;
        self.npc = other.npc;
        self.toughness = other.toughness;
        self.class.clone_from(&other.class);
        self.distance = other.distance;
        self.cast_end_outcome = other.cast_end_outcome;
        if self.cast != other.cast {
            self.cast.clone_from(&other.cast);
        }
        if self.effects != other.effects {
            self.effects.clone_from(&other.effects);
        }
    }
}

/// One active buff or debuff on a unit frame's effect tray.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct EffectSlot {
    pub id: u32,
    /// Shared with the cached ability text, so a feed built every frame does
    /// not copy or re-format it.
    pub name: std::sync::Arc<str>,
    pub description: std::sync::Arc<str>,
    pub icon: std::sync::Arc<str>,
    pub positive: bool,
    /// The number on its icon (`IconButtonIdEffect`'s charges): its charges,
    /// or its stacks when it can hold more than one; 0 shows none, as a
    /// single-stack buff in SWTOR's tray carries no number.
    pub quantity: u32,
    /// When the effect expires, in sim ms.
    pub ends: i64,
    /// Total duration of the effect, in ms.
    pub length: i64,
    pub caster_is_player: bool,
}

/// A cast or channel under way.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Cast {
    /// The ability's number on the HUD (see [`Slot::id`]).
    pub ability: u32,
    pub name: String,
    /// The icon's file name in `/resources/gfx/icons/`.
    pub icon: String,
    /// When it fills or its channel ends, in sim ms.
    pub ends: i64,
    /// Its whole length, in ms.
    pub length: i64,
    pub channel: bool,
    /// False for casts and channels that cannot be interrupted.
    pub interruptible: bool,
}

/// The HUD's cast outcome for a cast that stopped (`CBT_OUTCOME_STOP_CAST`).
const CAST_STOPPED: f64 = 2.0;
/// The HUD's cast outcome for a cancelled cast (`CBT_OUTCOME_CANCELLED`).
pub const CAST_CANCELLED: f64 = 4.0;
/// The HUD's cast outcome for an interrupted cast (`CBT_OUTCOME_INTERUPPTED`).
pub const CAST_INTERRUPTED: f64 = 5.0;
/// The HUD's icon button type for an active buff or debuff (`ICONBUTTONID_TYPE_EFFECT`).
const SLOT_EFFECT: f64 = 5.0;

/// What the viewer wants the HUD to show this frame.
#[derive(Resource, Debug, Clone, PartialEq, Default)]
pub struct Feed {
    pub player: Option<Unit>,
    pub target: Option<Unit>,
    /// The target's current target, for the Target of Target frame.
    pub target_of_target: Option<Unit>,
    /// The player's persistent focus target (`g.focus_target`), for the Focus Target frame and castbar.
    pub focus_target: Option<Unit>,
    /// Active party/operations group members (excluding the player), for Party/Ops frames.
    pub party_members: Vec<Unit>,
    /// Party member targets `(member_sim_id, target_sim_id)` for `onChangedPartyTargetId`.
    pub party_targets: Vec<(u64, u64)>,
    /// Center-screen ability refusal error banners emitted this frame.
    pub refusal_banners: Vec<String>,
    /// New combat log lines emitted this frame: `(rgb_color, text)`.
    pub chat_lines: Vec<(u32, String)>,
    /// The player's main bar, slot 1 first.
    pub bar: Vec<Slot>,
    /// This frame's main-bar key changes, as (slot counted from 1, held
    /// down). They are sent every frame they appear, not only on change.
    pub keys: Vec<(u8, bool)>,
    /// The bar's running cooldowns: (timer id, ready again at, whole length),
    /// in sim ms.
    pub cooldowns: Vec<(u32, i64, i64)>,
    /// The bar's running charge recharge timers: (timer id, next charge at, whole length),
    /// in sim ms.
    pub charge_timers: Vec<(u32, i64, i64)>,
    /// Whether the player's combat style has access to the cover quickbar (Gunslinger / Sniper).
    pub cover_bar_access: bool,
    /// The player's global cooldown while it runs: (ends at, whole length),
    /// in sim ms.
    pub gcd: Option<(i64, i64)>,
    /// The player's procs lighting bar slots: (the aura's effect number, the
    /// ability's number on the HUD), for `setEffectProcVisualsActive`.
    pub procs: Vec<(u32, u32)>,
    /// The sim's time this frame, in ms. It turns the times above into
    /// wall-clock ends. It never makes two feeds differ, so a feed that only
    /// moved on in time is not sent again.
    pub clock: Clock,
}

impl Feed {
    /// Take `other`'s values in place, reusing every string and vector this
    /// feed already owns. Only `Unit` and the quickbar hold text, and both
    /// copy theirs field by field, so a frame in combat copies numbers.
    fn copy_from(&mut self, other: &Feed) {
        fn unit(dst: &mut Option<Unit>, src: &Option<Unit>) {
            match (dst.as_mut(), src) {
                (Some(dst), Some(src)) => dst.copy_from(src),
                (None, None) => {}
                _ => *dst = src.clone(),
            }
        }
        unit(&mut self.player, &other.player);
        unit(&mut self.target, &other.target);
        unit(&mut self.target_of_target, &other.target_of_target);
        unit(&mut self.focus_target, &other.focus_target);
        if self.party_members.len() != other.party_members.len() {
            self.party_members.clone_from(&other.party_members);
        } else {
            for (dst, src) in self.party_members.iter_mut().zip(&other.party_members) {
                dst.copy_from(src);
            }
        }
        self.party_targets.clone_from(&other.party_targets);
        self.refusal_banners.clone_from(&other.refusal_banners);
        self.chat_lines.clone_from(&other.chat_lines);
        if self.bar.len() != other.bar.len() {
            self.bar.clear();
            self.bar.extend_from_slice(&other.bar);
        } else {
            for (mine, theirs) in self.bar.iter_mut().zip(&other.bar) {
                mine.copy_from(theirs);
            }
        }
        self.keys.clone_from(&other.keys);
        self.cooldowns.clone_from(&other.cooldowns);
        self.charge_timers.clone_from(&other.charge_timers);
        self.cover_bar_access = other.cover_bar_access;
        self.gcd = other.gcd;
        self.procs.clone_from(&other.procs);
        self.clock = other.clock;
    }
}

/// The sim's time, in ms, ignored when feeds are compared.
#[derive(Debug, Clone, Copy, Default)]
pub struct Clock(pub i64);

impl PartialEq for Clock {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}

/// The HUD's number for the main bar (`QUICKBAR_MAIN_INDEX`).
const MAIN_BAR: f64 = 1.0;

/// The HUD's timer type for an ability's cooldown
/// (`TMRTIMERTYPE_ABILITYCOOLDOWN`).
const TIMER_ABILITY_COOLDOWN: f64 = flash_hud::hsl_enums::TMRTIMERTYPE_ABILITYCOOLDOWN;
/// The HUD's timer type for an ability's charge recharge
/// (`TMRTIMERTYPE_ABILITYCHARGERECHARGE`).
const TIMER_ABILITY_CHARGE_RECHARGE: f64 = flash_hud::hsl_enums::TMRTIMERTYPE_ABILITYCHARGERECHARGE;

/// One ability on the player's bar.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Slot {
    /// The number the HUD knows the ability by. Any number works, as long
    /// as it is whole, above 0 and the same for the same ability.
    pub id: u32,
    /// Whether the current target is within this ability's range, facing arc, and LoS.
    pub in_range: bool,
    /// Whether this ability is currently being cast/channeled or toggled active.
    pub is_in_use: bool,
    /// Whether this ability is currently held in the ability queue.
    pub is_queued: bool,
    /// Whether this ability currently has an active dynamic proc glow.
    pub has_proc_visuals: bool,
    /// Timer id for charge recharge (ability id when charged, 0 otherwise).
    pub timer_charge_id: u32,
    /// Current available charges (0 when not a charged ability).
    pub quantity: u32,
    /// Maximum charges (0 when not a charged ability).
    pub max_quantity: u32,
    /// Full tooltip and slot metadata answered via `as.GetsAbility`. Shared
    /// with the bar's cache, so a feed built every frame copies no text.
    pub ability: std::sync::Arc<flash_hud::game::Ability>,
}

impl Slot {
    /// Take `other`'s values in place, keeping this slot's ability when both
    /// hold the same one.
    fn copy_from(&mut self, other: &Slot) {
        if *self == *other {
            return;
        }
        self.id = other.id;
        self.in_range = other.in_range;
        self.is_in_use = other.is_in_use;
        self.is_queued = other.is_queued;
        self.has_proc_visuals = other.has_proc_visuals;
        self.timer_charge_id = other.timer_charge_id;
        self.quantity = other.quantity;
        self.max_quantity = other.max_quantity;
        if *self.ability != *other.ability {
            self.ability = other.ability.clone();
        }
    }
}

/// The HUD's type number for an ability slot (`ICONBUTTONID_TYPE_ABILITY`).
const SLOT_ABILITY: f64 = 1.0;

/// Whether the character's progress must not be written now, for the parts of
/// the HUD that do not see the game.
static SAVES_HELD: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// [`Game::saves_held`](viewer::Game::saves_held), as of the last time the
/// conversations were followed.
pub(crate) fn saves_held() -> bool {
    SAVES_HELD.load(std::sync::atomic::Ordering::Acquire)
}

fn note_saves_held(game: Option<Res<crate::Game>>) {
    let held = game.is_some_and(|g| g.saves_held());
    SAVES_HELD.store(held, std::sync::atomic::Ordering::Release);
}

/// Orders the HUD's systems after the viewer fills the feed.
#[derive(SystemSet, Debug, Clone, PartialEq, Eq, Hash)]
pub struct FlashSet;

#[derive(Resource)]
pub struct LayoutRequest(pub usize);

#[derive(Resource)]
pub struct ScaleRequest(pub f32);

/// Dynamic registry entry for custom or host-tracked Flash windows.
#[derive(Clone, Debug)]
pub(crate) struct WindowSpec {
    pub(crate) id: String,
    pub(crate) open: bool,
    pub(crate) focused: bool,
    pub(crate) toggle_event: Option<String>,
    pub(crate) close_aliases: Vec<String>,
    pub(crate) frees_cursor: bool,
    pub(crate) closes_on_escape: bool,
    pub(crate) modal: bool,
    pub(crate) is_custom: bool,
    pub(crate) is_rust_frame: bool,
    pub(crate) custom_state: Option<flash_hud::custom_menu::CustomMenuState>,
    pub(crate) custom_spec: Option<flash_hud::custom_menu::MenuSpec>,
}

/// Dynamic window registry replacing hardcoded panel-boolean checks for custom
/// menus, cursor freeing, and the ordered Escape close stack.
#[derive(Clone, Debug, Default)]
pub(crate) struct WindowRegistry {
    entries: Vec<WindowSpec>,
    /// Ordered stack of open windows that close on Escape, oldest at index 0
    /// and topmost at the end. Covers both shipped game windows (`__shipped:*`)
    /// and registered custom menus.
    escape_stack: Vec<String>,
    /// What the movie itself had open when `input::window_open` last looked.
    movie: flash_hud::MovieWindows,
    /// The question before leaving the game (`exit_prompt`).
    leaving: exit_prompt::Asked,
    /// Whether the movie's warzone invitation is up. The movie does not list
    /// it with its other windows, so its own message says so.
    warzone_invite: bool,
}

impl WindowRegistry {
    #[allow(dead_code)]
    pub(crate) fn register(&mut self, spec: WindowSpec) {
        let id = spec.id.clone();
        let should_push = spec.open && spec.closes_on_escape;
        if let Some(existing) = self.entries.iter_mut().find(|w| w.id == spec.id) {
            *existing = spec;
        } else {
            self.entries.push(spec);
        }
        if should_push {
            self.push_escape(&id);
        } else {
            self.remove_escape(&id);
        }
    }

    pub(crate) fn register_custom_menu(
        &mut self,
        spec: flash_hud::custom_menu::MenuSpec,
        frees_cursor: bool,
    ) {
        let id = spec.id.clone();
        let closes_on_escape = spec.close_on_escape;
        let modal = spec.modal;
        if let Some(existing) = self.entries.iter_mut().find(|w| w.id == id) {
            existing.frees_cursor = frees_cursor;
            existing.closes_on_escape = closes_on_escape;
            existing.modal = modal;
            existing.is_custom = true;
            existing.is_rust_frame = false;
            if existing.custom_state.is_none() {
                existing.custom_state = Some(flash_hud::custom_menu::CustomMenuState::Registered);
            }
            existing.custom_spec = Some(spec);
            return;
        }
        self.entries.push(WindowSpec {
            id,
            open: false,
            focused: false,
            toggle_event: None,
            close_aliases: Vec::new(),
            frees_cursor,
            closes_on_escape,
            modal,
            is_custom: true,
            is_rust_frame: false,
            custom_state: Some(flash_hud::custom_menu::CustomMenuState::Registered),
            custom_spec: Some(spec),
        });
    }

    pub(crate) fn register_rust_frame(
        &mut self,
        id: &str,
        frees_cursor: bool,
        closes_on_escape: bool,
    ) {
        if let Some(existing) = self.entries.iter_mut().find(|w| w.id == id) {
            existing.frees_cursor = frees_cursor;
            existing.closes_on_escape = closes_on_escape;
            existing.modal = false;
            existing.is_custom = false;
            existing.is_rust_frame = true;
            existing.custom_state = None;
            existing.custom_spec = None;
            return;
        }
        self.entries.push(WindowSpec {
            id: id.to_string(),
            open: false,
            focused: false,
            toggle_event: None,
            close_aliases: Vec::new(),
            frees_cursor,
            closes_on_escape,
            modal: false,
            is_custom: false,
            is_rust_frame: true,
            custom_state: None,
            custom_spec: None,
        });
    }

    pub(crate) fn unregister_custom_menu(&mut self, id: &str) {
        self.entries.retain(|w| w.id != id);
        self.remove_escape(id);
    }

    pub(crate) fn set_custom_state(
        &mut self,
        id: &str,
        state: flash_hud::custom_menu::CustomMenuState,
    ) {
        use flash_hud::custom_menu::CustomMenuState;
        let mut push = false;
        let mut remove = false;
        if let Some(entry) = self.entries.iter_mut().find(|w| w.id == id) {
            entry.custom_state = Some(state);
            match state {
                CustomMenuState::Mounted => {
                    entry.open = true;
                    entry.focused = true;
                    if entry.closes_on_escape {
                        push = true;
                    }
                }
                CustomMenuState::Hidden | CustomMenuState::Disposed => {
                    entry.open = false;
                    entry.focused = false;
                    remove = true;
                }
                CustomMenuState::Registered | CustomMenuState::Preloaded => {}
            }
        }
        if push {
            self.clear_other_focus(id);
            self.push_escape(id);
        } else if remove {
            self.remove_escape(id);
        }
    }

    fn clear_other_focus(&mut self, keep_id: &str) {
        for entry in &mut self.entries {
            if entry.id != keep_id {
                entry.focused = false;
            }
        }
    }

    #[allow(dead_code)]
    pub(crate) fn set_focused(&mut self, id: &str, focused: bool) {
        let is_open = self
            .entries
            .iter()
            .find(|w| w.id == id)
            .is_some_and(|w| w.open);
        if focused && !is_open {
            return;
        }
        let mut bring_to_top = false;
        if focused {
            self.clear_other_focus(id);
        }
        if let Some(entry) = self.entries.iter_mut().find(|w| w.id == id) {
            entry.focused = focused && entry.open;
            if entry.focused && entry.closes_on_escape {
                bring_to_top = true;
            }
        }
        if bring_to_top {
            self.push_escape(id);
        }
    }

    #[cfg(test)]
    pub(crate) fn any_custom_open_or_focused(&self) -> bool {
        self.any_custom_open_besides(&[])
    }

    /// Whether a custom window other than those in `besides` is open.
    pub(crate) fn any_custom_open_besides(&self, besides: &[&str]) -> bool {
        self.entries.iter().any(|w| {
            (w.is_custom || w.is_rust_frame)
                && (w.open || w.focused)
                && !besides.contains(&w.id.as_str())
        })
    }

    #[allow(dead_code)]
    pub(crate) fn custom_state(&self, id: &str) -> Option<flash_hud::custom_menu::CustomMenuState> {
        self.entries.iter().find(|w| w.id == id)?.custom_state
    }

    pub(crate) fn custom_spec(&self, id: &str) -> Option<&flash_hud::custom_menu::MenuSpec> {
        self.entries
            .iter()
            .find(|w| w.id == id)?
            .custom_spec
            .as_ref()
    }

    pub(crate) fn custom_spec_mut(
        &mut self,
        id: &str,
    ) -> Option<&mut flash_hud::custom_menu::MenuSpec> {
        self.entries
            .iter_mut()
            .find(|w| w.id == id)?
            .custom_spec
            .as_mut()
    }

    #[allow(dead_code)]
    pub(crate) fn is_open(&self, id: &str) -> bool {
        self.entries.iter().any(|w| w.id == id && w.open)
    }

    /// Whether a Ruffle-backed window a Bevy panel is docked in is open.
    pub(crate) fn any_docked_open(&self) -> bool {
        use flash_hud::custom_menu::WindowChrome;
        self.entries.iter().any(|w| {
            let spec = w.custom_spec.as_ref();
            w.open
                && w.is_custom
                && !w.is_rust_frame
                && spec.is_some_and(|s| s.chrome == WindowChrome::DockedPanel)
        })
    }

    #[allow(dead_code)]
    pub(crate) fn set_open(&mut self, id: &str, open: bool) -> bool {
        let Some(entry) = self.entries.iter_mut().find(|w| w.id == id) else {
            return false;
        };
        entry.open = open;
        if !open {
            entry.focused = false;
        }
        let closes_on_escape = entry.closes_on_escape;
        if open && closes_on_escape {
            self.push_escape(id);
        } else if !open {
            self.remove_escape(id);
        }
        true
    }

    pub(crate) fn push_escape(&mut self, id: &str) {
        self.escape_stack.retain(|x| x != id);
        self.escape_stack.push(id.to_string());
    }

    pub(crate) fn remove_escape(&mut self, id: &str) {
        self.escape_stack.retain(|x| x != id);
    }

    /// Reconcile a shipped game window's boolean open state with the ordered
    /// Escape stack. Newly opened windows are pushed onto the top of the stack;
    /// closed windows are removed without disturbing the order of other windows.
    pub(crate) fn reconcile_shipped_escape(&mut self, id: &str, is_open: bool) {
        let present = self.escape_stack.iter().any(|x| x == id);
        if is_open && !present {
            self.escape_stack.push(id.to_string());
        } else if !is_open && present {
            self.escape_stack.retain(|x| x != id);
        }
    }

    #[allow(dead_code)]
    pub(crate) fn escape_stack(&self) -> &[String] {
        &self.escape_stack
    }

    /// Pop and close the topmost open window that closes on Escape.
    /// Returns its window ID, or `None` when the stack is empty.
    pub(crate) fn pop_topmost_escape(&mut self) -> Option<String> {
        while let Some(id) = self.escape_stack.pop() {
            if id.starts_with("__shipped:") {
                return Some(id);
            }
            if let Some(entry) = self.entries.iter_mut().find(|w| w.id == id)
                && entry.open
                && entry.closes_on_escape
            {
                entry.open = false;
                entry.focused = false;
                if entry.is_custom {
                    entry.custom_state = Some(flash_hud::custom_menu::CustomMenuState::Hidden);
                }
                return Some(id);
            }
        }
        None
    }

    pub(crate) fn toggle(&mut self, id: &str, thread: &HudThread) -> Option<bool> {
        let (next_open, is_custom, custom_state, spec_clone, toggle_event, closes_on_escape) = {
            let entry = self.entries.iter_mut().find(|w| w.id == id)?;
            entry.open = !entry.open;
            if !entry.open {
                entry.focused = false;
            }
            (
                entry.open,
                entry.is_custom,
                entry.custom_state,
                entry.custom_spec.clone(),
                entry.toggle_event.clone(),
                entry.closes_on_escape,
            )
        };
        if is_custom {
            use flash_hud::custom_menu::CustomMenuState;
            if next_open {
                match custom_state {
                    Some(CustomMenuState::Hidden) => {
                        thread.set_custom_menu_visible(id, true);
                    }
                    _ => {
                        if let Some(spec) = spec_clone {
                            thread.open_custom_menu(spec);
                        }
                    }
                }
                self.set_custom_state(id, CustomMenuState::Mounted);
            } else {
                thread.set_custom_menu_visible(id, false);
                self.set_custom_state(id, CustomMenuState::Hidden);
            }
        } else {
            if let Some(ref event) = toggle_event {
                thread.invoke(event, vec![flash_hud::Value::Bool(next_open)]);
            }
            if next_open && closes_on_escape {
                self.push_escape(id);
            } else if !next_open {
                self.remove_escape(id);
            }
        }
        Some(next_open)
    }

    pub(crate) fn close_by_alias(&mut self, alias: &str) -> bool {
        let mut closed_ids = Vec::new();
        for entry in &mut self.entries {
            if entry.id.eq_ignore_ascii_case(alias)
                || entry
                    .close_aliases
                    .iter()
                    .any(|a| a.eq_ignore_ascii_case(alias))
            {
                entry.open = false;
                entry.focused = false;
                if entry.is_custom {
                    entry.custom_state = Some(flash_hud::custom_menu::CustomMenuState::Hidden);
                }
                closed_ids.push(entry.id.clone());
            }
        }
        for id in &closed_ids {
            self.remove_escape(id);
        }
        !closed_ids.is_empty()
    }

    pub(crate) fn any_frees_cursor(&self) -> bool {
        self.entries.iter().any(|w| w.open && w.frees_cursor)
    }

    /// Whether a window, a dialog or a menu that needs the mouse is open. A
    /// window that Escape closes, a registered window and a window of the
    /// movie's own all count without being named here.
    pub(crate) fn needs_mouse(&self) -> bool {
        self.any_frees_cursor()
            || self
                .escape_stack
                .iter()
                .any(|id| id.starts_with("__shipped:"))
            || self.dialog_open()
            || self.movie.any()
            || self.warzone_invite
    }

    /// Whether the movie's warzone invitation is up.
    pub(crate) fn warzone_invite_open(&self) -> bool {
        self.warzone_invite
    }

    /// Whether a dialog of the movie is up or about to be.
    pub(crate) fn dialog_open(&self) -> bool {
        self.movie.dialog || self.leaving.open()
    }

    /// Takes over what the movie has open now.
    pub(crate) fn follow_movie(&mut self, movie: flash_hud::MovieWindows, now: std::time::Instant) {
        self.movie = movie;
        self.leaving.follow(movie.dialog, now);
    }

    pub(crate) fn has_blocking_modal(&self) -> bool {
        self.entries
            .iter()
            .any(|w| w.open && w.modal && !w.closes_on_escape)
    }

    pub(crate) fn iter_entries(&self) -> impl Iterator<Item = &WindowSpec> {
        self.entries.iter()
    }
}

#[derive(Resource)]
pub(crate) struct Overlay {
    pub(crate) thread: HudThread,
    pub(super) image: Handle<Image>,
    pub(super) hud_material: Option<Handle<render::PremultipliedHudMaterial>>,
    pub(crate) size: (u32, u32),
    pub(super) scale_factor: f64,
    /// Debounced pending window resize `(new_size, new_scale_factor, last_changed_at)`.
    pub(super) pending_resize: Option<((u32, u32), f64, std::time::Instant)>,
    pub(super) sent: Feed,
    pub(crate) shown: bool,
    pub(super) applied_initial_scale: bool,
    pub(super) reported: bool,
    /// When the HUD's cost was last written to the log.
    pub(super) logged: Option<std::time::Instant>,
    /// The cursor's last position sent to the HUD, in HUD pixels.
    pub(crate) cursor: Option<(f64, f64)>,
    /// A mouse button went down on the HUD and is still held, so the HUD
    /// keeps the mouse until it comes up, as when dragging.
    pub(super) held: bool,
    /// Whether SWTOR's `PreferencesWindow` is currently open (toggled by F10).
    pub(crate) prefs_open: bool,
    /// Dock state and HUD dimensions locked to the exact frame being presented
    /// on screen, so docked Bevy panels never lag or drift behind Flash windows.
    pub(super) frame_dock: flash_hud::PrefsDockState,
    pub(super) frame_rects: std::sync::Arc<Vec<flash_hud::WindowHitRect>>,
    pub(super) frame_size: (u32, u32),
    /// Whether the wardrobe custom Flash window is open.
    pub(crate) wardrobe_open: bool,
    /// Whether one of the wardrobe's text boxes has the keys.
    pub(super) wardrobe_typing: bool,
    /// Whether the Bevy Preferences window has a text box or keybind capture active.
    pub(super) prefs_typing: bool,
    /// Last OpenHero options snapshot pushed to `HudThread`.
    pub(super) last_options: Option<flash_hud::OpenHeroOptions>,
    /// Zero-alloc fingerprint of `build_options` inputs.
    pub(super) last_options_hash: Option<u64>,
    /// Last conversation state pushed to `HudThread`.
    pub(super) last_dialog: flash_hud::dialog::DialogState,
    /// Whether the last synced dialog state had an active conversation.
    pub(super) last_dialog_active: bool,
    /// Last quickbar hotkey hashes sent to `Quickslot1`..`Quickslot24`.
    pub(super) last_hotkeys: [String; 24],
    /// Whether `last_hotkeys` still needs an initial sync.
    pub(super) hotkeys_dirty: bool,
    /// Zero-alloc fingerprint of active missions / untracked set / quest index.
    pub(super) last_missions_hash: Option<u64>,
    /// The level the sheet's numbers were last set for (`Game::stats_level`).
    pub(super) last_combat_level: u8,
    /// Zero-alloc scalar key for `CharacterSheetInfo` formatting.
    pub(super) last_char_sheet_key: Option<(u32, String, String, i64, i64, i64, i64, i64, i64)>,
    /// The origin last given as `getsOriginClassName` outside character select.
    pub(super) last_origin_answer: Option<String>,
    /// The name last given as `getsPlayerName` outside character select.
    pub(super) last_name_answer: Option<String>,
    /// The light and dark points last given to the sheet's alignment ring.
    pub(super) last_alignment: Option<(i64, i64)>,
    /// The discipline (`dis.<advanced>.<key>`) last given as
    /// `getsActiveDisciplineInfo`.
    pub(super) last_discipline: Option<(&'static str, &'static str)>,
    /// The utility choices, loadout and discipline last given as the
    /// Ability Tree's four answers.
    pub(super) last_ability_tree: Option<([u8; 8], usize, usize)>,
    /// Active icon drag state `(source_id, source_target_enum)` for quickslot swaps.
    pub(super) drag_source: Option<(u32, u32)>,
    /// Where the left button went down on the HUD, and a drag let go over
    /// the world that the HUD has not answered yet (when to give up waiting).
    pub(super) press_at: Option<(f64, f64, std::time::Instant)>,
    /// When the HUD last began an icon drag (`cmdDragIconBegin`).
    pub(super) drag_begun_at: Option<std::time::Instant>,
    pub(super) world_drop_due: Option<std::time::Instant>,
    /// The HUD asked for clicks in the world (`cmdRegisterGameMouseInterest`,
    /// from `MouseManager.registerForGameClicks`): each is sent back as
    /// `onGameClick`. The dragger asks while it carries an icon.
    pub(super) game_mouse_interest: bool,
    /// Quests the user explicitly untracked via `cmdTrackQuest`.
    pub(super) untracked_quests: std::collections::HashSet<u32>,
    /// The character's experience, level and bar size as last sent (the
    /// game's `Game::player_xp` and friends, the played character's own).
    pub(super) player_xp: u32,
    pub(super) player_level: u32,
    /// The level they fight at, as last sent.
    pub(super) player_fights_at: u32,
    pub(super) player_xp_needed: u32,
    pub(super) player_rested_xp: u32,
    pub(super) player_is_resting: bool,
    /// Last active missions pushed to `MissionTracker` / `LogWindow`.
    pub(super) last_missions: Vec<flash_hud::panels::MissionEntry>,
    /// What the mission log has shown of each reward item, read once.
    pub(super) reward_looks: panels_sync::RewardLooks,
    /// Last area metadata pushed to `HudWorldMap`.
    pub(crate) last_map_info: flash_hud::panels::MapInfo,
    /// Last integer player `(x, y)` sent to `setPlayerPosition`.
    pub(super) last_pos: Option<(i32, i32)>,
    /// Last CharacterSheet summary tooltips pushed.
    pub(super) last_char_sheet: flash_hud::panels::CharacterSheetInfo,
    /// Last active companion state sent to the HUD.
    pub(super) last_companion: Option<companion_ui::CompanionHudSnapshot>,
    /// Cached contact list read from `contactsPrototype`.
    pub(super) alliance_contacts: Vec<swtor_world::companions::ContactEntry>,
    /// Dirty-check hash of the last Alliance HUD state sent to `thread`.
    pub(super) last_alliance_key: Option<u64>,
    /// Whether the Alliance / Contacts window is open.
    pub(super) alliance_open: bool,
    /// Window open flags for keyboard and menubar toggles.
    pub(super) char_sheet_open: bool,
    pub(super) inventory_open: bool,
    /// A text box of the character sheet or the bag takes the keys.
    pub(super) sheet_typing: bool,
    /// An icon is being dragged from the character sheet or the bag.
    pub(super) sheet_drag: bool,
    /// The same for the Abilities and vendor windows: a text box takes the
    /// keys, and an icon is being dragged.
    pub(super) panel_typing: bool,
    /// Where the tactical style's strip is drawn, as shares of the screen.
    pub(super) tactical_strip: Option<[f32; 4]>,
    /// The same for its ability selector.
    pub(super) tactical_picker: Option<[f32; 4]>,
    /// The same for the selector's cards in the corner of the screen.
    pub(super) tactical_corner: Option<[f32; 4]>,
    /// The selector stands where the target's name plate would, and shows the
    /// same, so that plate is not drawn.
    pub(super) tactical_plate: bool,
    /// Keeps SWTOR's own timers still through a pause.
    timer_hold: tactical_timers::Hold,
    /// Rearranges SWTOR's interface while the style is on.
    tactical_layout: tactical_layout::Layout,
    pub(super) panel_drag: bool,
    /// The character sheet should show its COMBAT STYLE tab.
    pub(super) sheet_styles_wanted: bool,
    /// Commands the docked Bevy windows send, in SWTOR's own form. They run
    /// with the movie's (`commands::drain_hud_commands`).
    pub(super) local_commands: Vec<(String, Vec<flash_hud::Value>)>,
    /// What the character sheet's numbers were last worked out from.
    pub(super) sheet_inputs: Option<char_stats::Inputs>,
    /// The currencies and the mission items last sent to the HUD.
    pub(super) currencies: Vec<flash_hud::panels::CurrencyEntry>,
    pub(super) mission_items: Vec<flash_hud::panels::ItemEntry>,
    pub(super) mission_log_open: bool,
    /// SWTOR's revive window, shown while the player is defeated.
    pub(super) death_window_open: bool,
    /// The mission whose holocom call the player clicked (`cmdAnswerCall`),
    /// opened on the next frame.
    pub(super) answer_call: Option<usize>,
    /// The loot window's commands (`cmdLootTakeAll`, `cmdCloseLootWindow`,
    /// and `take` with the id of an item clicked in it), for `loot_ui`.
    pub(super) loot_commands: Vec<(String, Option<u32>)>,
    /// The ids of the items the loot window shows: a `cmdUseItem` on one
    /// takes it rather than using a bag item.
    pub(super) loot_window_items: Vec<u32>,
    pub(super) map_open: bool,
    /// The galaxy map is open, and the HUD is in its state for that
    /// ([`galaxy_map_ui`]).
    pub(super) galaxy_map_open: bool,
    pub(super) layout_editor_open: bool,
    pub(super) ship_open: bool,
    pub(super) crew_skills_open: bool,
    /// The loot window shows what a corpse or a chest holds. It has the
    /// gamepad then, and the mouse is free.
    pub(super) loot_open: bool,
    pub(crate) inventory_init_sent: bool,
    /// Cached real SWTOR area map texture + world-space bounds for the active area.
    pub(super) area_map: Option<std::sync::Arc<AreaMapCache>>,
    /// Background loader channel for the active area's SWTOR map `.dds`.
    pub(super) area_map_rx:
        Option<std::sync::Mutex<std::sync::mpsc::Receiver<Option<AreaMapCache>>>>,
    /// The map page the player is on (an index into the cache's pages).
    pub(super) map_page: Option<usize>,
    /// Optional page override for the world map when clicking a map link
    /// (`cmdShowMapLink`); `None` follows `map_page`.
    pub(super) world_map_page: Option<usize>,
    /// The minimap zoom the HUD last asked for (`cmdSetMiniMapZoom`).
    pub(super) minimap_zoom: f32,
    /// What the minimap was last drawn for: feet, facing, page and zoom.
    pub(super) last_minimap: Option<(Vec3, f32, Option<usize>, f32)>,
    /// Scheduled panel-data replay timestamps after a lazy panel SWF opens.
    pub(super) panel_sync_due: Option<std::time::Instant>,
    pub(super) panel_sync_follow_up: Option<std::time::Instant>,
    /// Last loadout index whose disciplines were pushed to `GameData`.
    pub(super) last_discipline_loadout: Option<usize>,
    /// Quantized hash of last pushed map markers so stationary units do not spam Ruffle.
    pub(super) last_map_notes_hash: u64,
    /// While set and in the future, `pointer()` skips forwarding the OS cursor
    /// so control-socket `ui_click`/`ui_hover`/`ui_drag` events are not overwritten.
    pub(crate) synthetic_mouse_until: Option<std::time::Instant>,
    /// Panel open and close events held back until their data is sent.
    pub(super) pending_panel_events: Vec<(&'static str, Vec<flash_hud::Value>)>,
    /// How old the HUD frames were when the host took them, summed in ms.
    /// Dynamic registry of custom and host-tracked windows.
    pub(crate) windows: WindowRegistry,
    pub(super) frame_age_ms: f32,
    /// How many frames that sum covers.
    pub(super) frame_age_count: u32,
}

/// Opens or closes the character sheet window.
pub(crate) fn set_character_sheet_open(o: &mut Overlay, open: bool) {
    sheet_ui::set_open(o, sheet_ui::Which::Character, open);
}

/// Opens or closes the inventory window.
pub(crate) fn set_inventory_open(o: &mut Overlay, open: bool) {
    sheet_ui::set_open(o, sheet_ui::Which::Inventory, open);
}

impl Overlay {
    /// The id of the map page the player is on (`minimap::Page::id`), and
    /// whether it is a page inside another (an interior), once the area's
    /// maps are read.
    pub(crate) fn map_page_id(&self) -> Option<(u64, bool)> {
        let maps = &self.area_map.as_ref()?.maps;
        let page = maps.pages.get(self.map_page?)?;
        Some((page.id(), page.has_parent))
    }

    /// Whether the map page the player is on is a cantina's.
    pub(crate) fn on_rest_page(&self) -> bool {
        let page = self.area_map.as_ref().zip(self.map_page);
        page.and_then(|(map, at)| map.maps.pages.get(at))
            .is_some_and(swtor_world::rest::is_rest_page)
    }

    pub(crate) fn clear_missions_cache(&mut self) {
        self.untracked_quests.clear();
        self.last_missions_hash = None;
        self.last_missions.clear();
        self.thread.set_missions(PLAYER_ID, Vec::new());
    }
}

impl Overlay {
    pub(crate) fn schedule_panel_sync(&mut self) {
        let now = std::time::Instant::now();
        self.panel_sync_due = Some(now + std::time::Duration::from_millis(80));
        self.panel_sync_follow_up = Some(now + std::time::Duration::from_millis(350));
    }

    /// Whether the Escape menu, a conversation or the defeat window hides the
    /// docked Bevy panels.
    pub(crate) fn modal_open(&self) -> bool {
        self.windows.is_open(game_windows::ESCAPE_ID)
            || self.last_dialog_active
            || self.death_window_open
    }

    /// Whether a text field of the HUD, the wardrobe, or Preferences takes the keys.
    pub(crate) fn typing(&self) -> bool {
        self.wardrobe_typing
            || self.prefs_typing
            || self.sheet_typing
            || self.panel_typing
            || self.thread.text_focused()
    }

    /// Open or close a HUD panel once its data has been sent, so the window's
    /// first drawn frame already holds the data instead of opening empty.
    pub(crate) fn open_panel(&mut self, event: &'static str, args: Vec<flash_hud::Value>) {
        self.pending_panel_events.push((event, args));
    }

    /// Closes the panels the galaxy map covers, those of OpenHero and those of
    /// the movie. The movie shuts its own windows as the map opens, without
    /// telling the host. Nothing else may cover the map, so every window that
    /// the Escape key closes goes too.
    fn close_panels_for_galaxy_map(&mut self) {
        sheet_ui::set_open(self, sheet_ui::Which::Character, false);
        sheet_ui::set_open(self, sheet_ui::Which::Inventory, false);
        game_windows::set_open(self, game_windows::Win::Abilities, false);
        let others: Vec<String> = self
            .windows
            .iter_entries()
            .filter(|w| w.open && w.closes_on_escape)
            // Preferences stay. They lie above the map, and their key opens
            // them there too.
            .filter(|w| w.id != preferences_ui::PREFERENCES_ID)
            .map(|w| w.id.clone())
            .collect();
        for id in others {
            self.windows.toggle(&id, &self.thread);
        }
        for (open, event) in [
            (&mut self.mission_log_open, "onChangedMissionLogEnabled"),
            (&mut self.map_open, "showWorldMap"),
            (&mut self.ship_open, "onChangedShipSheetEnabled"),
            (&mut self.crew_skills_open, "onChangedGuiCrewSkillsEnabled"),
        ] {
            if std::mem::take(open) {
                self.thread
                    .invoke(event, vec![flash_hud::Value::Bool(false)]);
            }
        }
    }

    /// Send the panel events that were waiting for their data.
    pub(super) fn flush_panel_events(&mut self) {
        for (event, args) in std::mem::take(&mut self.pending_panel_events) {
            self.thread.invoke(event, args);
        }
    }
}

/// SWTOR's window frame and interface font for an app that is not the game:
/// no HUD movies, no overlay and no Ruffle.
pub(crate) struct StandaloneFramePlugin;

impl Plugin for StandaloneFramePlugin {
    fn build(&self, app: &mut App) {
        app.add_plugins(retail_ui::RetailUiPlugin);
        app.init_resource::<GameUiFont>()
            .init_resource::<render::GameUiFontBold>()
            .init_resource::<FontLibrarySwf>()
            .init_resource::<window_frame::RustWindowFrames>()
            .add_systems(Startup, render::load_game_ui_font)
            .add_systems(Update, window_frame::sync_rust_window_frames);
    }
}

pub struct FlashHudPlugin;

impl Plugin for FlashHudPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<GameUiFont>()
            .init_resource::<render::GameUiFontBold>()
            .init_resource::<FontLibrarySwf>()
            .init_resource::<SharedRenderGpu>()
            .init_resource::<SharedHudGpuBridge>()
            .init_resource::<flytext_ui::FlytextState>()
            .add_systems(
                Startup,
                (
                    render::load_game_ui_font,
                    flytext_ui::setup_flytext.after(render::load_game_ui_font),
                ),
            )
            .add_systems(
                PostUpdate,
                flytext_ui::update_flytext
                    .after(bevy::transform::TransformSystems::Propagate)
                    .in_set(FlashSet),
            )
            .add_systems(PostUpdate, apply_game_ui_font)
            .add_systems(
                PostUpdate,
                new_letters::make_pictures
                    .after(bevy::ui::widget::measure_text_system)
                    .before(bevy::ui::widget::text_system),
            )
            .add_systems(Last, old_letters::forget)
            .add_systems(
                Update,
                (
                    tactical_picker::update,
                    tactical_ui::update,
                    ability_wheel::update,
                )
                    .chain()
                    .in_set(viewer::Stage::Hud)
                    .after(FlashSet),
            );
        app.add_plugins(retail_ui::RetailUiPlugin);
        if render::flash_hud_disabled() {
            return;
        }
        crate::story::set_flash_hud_active(true);
        app.add_systems(
            Update,
            note_saves_held
                .after(crate::story::follow_conversations)
                .before(FlashSet),
        );
        worn_look::install_filter();
        built_saber::install();
        custom_menus::register_builtin_custom_menus();
        bevy::asset::embedded_asset!(app, "premultiplied_hud.wgsl");
        let mut mod_hot_reload = mod_hot_reload::ModHotReloadState::default();
        if mod_hot_reload.enabled
            && let Some(mods_dir) = tor_vfs::overrides::default_dir()
        {
            mod_hot_reload.discover_mod_packages(&mods_dir);
        }
        app.add_plugins((
            unit_frames::material::FrameKitPlugin,
            unit_frames::cast_bar::CastBarPlugin,
            unit_frames::nameplates::NameplatePlugin,
            unit_frames::trace::TracePlugin,
        ));
        app.add_plugins(reply_ball::ReplyBallPlugin);
        app.add_plugins(galaxy_map::GalaxyMapPlugin);
        app.add_plugins(UiMaterialPlugin::<render::PremultipliedHudMaterial>::default())
            .init_resource::<Feed>()
            .init_resource::<inventory_ui::PlayerInventory>()
            .init_resource::<vendor::VendorSession>()
            .init_resource::<currencies::Purse>()
            .init_resource::<gifts::Giving>()
            .add_systems(Update, gifts::run.after(FlashSet))
            .init_resource::<codex::Codex>()
            .add_systems(Update, codex::run.after(FlashSet))
            .add_systems(
                Update,
                companion_ui::regain_lost.after(FlashSet).run_if(
                    bevy::time::common_conditions::on_timer(std::time::Duration::from_secs(1)),
                ),
            )
            .init_resource::<mission_reward::PendingRewards>()
            .init_resource::<outfitter::Outfits>()
            .init_resource::<wardrobe::Collection>()
            .init_resource::<wardrobe_ui::WardrobeState>()
            .init_resource::<preferences_ui::PreferencesState>()
            .init_resource::<saber_bench::SaberBench>()
            .init_resource::<sheet_ui::SheetState>()
            .init_resource::<game_windows::WindowsState>()
            .init_resource::<menubar_ui::MenubarState>()
            .init_resource::<galaxy_map_ui::GalaxyMapState>()
            .init_resource::<custom_menus::CustomMenusState>()
            .init_resource::<size_bar::SizeBars>()
            .init_resource::<window_frame::RustWindowFrames>()
            .insert_resource(mod_hot_reload)
            .init_resource::<portraits::PortraitState>()
            .init_resource::<unit_frames::layout::FrameLayout>()
            .init_resource::<unit_frames::data::UnitFrameData>()
            .add_systems(
                Update,
                unit_frames::data::update_unit_frame_data
                    .in_set(viewer::Stage::Hud)
                    .before(FlashSet),
            )
            .add_systems(
                Update,
                unit_frames::layout::follow_profile
                    .in_set(FlashSet),
            )
            .add_systems(
                Startup,
                (
                    render::start.after(render::load_game_ui_font),
                    portraits::setup_portraits,
                ),
            )
            // Escape acts in the frame it is pressed, before the movie can
            // report closing a window of its own on the same key.
            .add_systems(
                Update,
                (input::escape, input::window_open)
                    .chain()
                    .after(crate::read_input)
                    .run_if(resource_exists::<Overlay>),
            )
            .add_systems(
                Update,
                input::map_keys
                    .after(crate::combat_flash::sync_flash_input_state)
                    .before(crate::read_input)
                    .run_if(resource_exists::<Overlay>),
            )
            .add_systems(
                Update,
                reply_stick::update
                    .before(crate::read_input)
                    .run_if(resource_exists::<Overlay>),
            )
            .add_systems(
                PreUpdate,
                (
                    (input::pointer, input::map_pointer).chain(),
                    input::forward_keyboard,
                )
                    .after(bevy::input::InputSystems)
                    .after(crate::menu_focus::MenuFocusSet::Read)
                    .run_if(resource_exists::<Overlay>),
            )
            .add_systems(
                Update,
                (
                    render::resize.before(render::show),
                    (
                        sync::send.before(panels_sync::sync_panels),
                        panels_sync::sync_panels,
                        galaxy_map_ui::drive,
                        custom_menus::sync_and_drain,
                        window_frame::sync_rust_window_frames.after(custom_menus::sync_and_drain),
                        window_frame::bevy_button_rollover_sound,
                        mod_hot_reload::poll_mod_hot_reload,
                        death_window::sync,
                        holocom::sync,
                        loot_ui::sync,
                        vendor::sync,
                        currencies::sync,
                        mission_reward::sync,
                        portraits::update_portraits,
                    )
                        .before(render::show),
                    render::show,
                    (docks::char_select_play_dock, docks::step_aside).after(render::show),
                )
                    .in_set(FlashSet),
            )
            // The size bars. A window that is dragged by its bar has its new
            // size in the frame it is drawn in.
            .add_systems(
                Update,
                size_bar::drag
                    .after(window_frame::sync_rust_window_frames)
                    .before(render::show)
                    .run_if(resource_exists::<Overlay>)
                    .in_set(FlashSet),
            )
            .add_systems(
                Update,
                (window_frame::follow_size, size_bar::show)
                    .after(wardrobe_ui::update)
                    .after(preferences_ui::update)
                    .after(saber_bench::update)
                    .after(sheet_ui::update)
                    .after(game_windows::update)
                    .run_if(resource_exists::<Overlay>)
                    .in_set(FlashSet),
            )
            // The Outfitter, and the body wearing the gear or the outfit.
            .add_systems(
                Update,
                (
                    wardrobe::drive,
                    wardrobe_ui::update.after(wardrobe::drive),
                    preferences_ui::update,
                    saber_bench::update,
                    sheet_ui::update,
                    // A drop on the bag needs the slot that the sheet found.
                    game_windows::update.after(sheet_ui::update),
                    outfitter::sync,
                    worn_look::redress.after(outfitter::sync),
                )
                    .after(panels_sync::sync_panels)
                    // Laid out from the HUD frame `show` takes.
                    .after(render::show)
                    .after(crate::read_input)
                    .in_set(FlashSet),
            );
    }

    fn finish(&self, app: &mut App) {
        if render::flash_hud_disabled() || force_cpu_readback() {
            return;
        }
        let bridge = app.world().resource::<SharedHudGpuBridge>().clone();
        let Some(render_app) = app.get_sub_app_mut(RenderApp) else {
            return;
        };
        let shared_gpu = {
            let rw = render_app.world();
            let (Some(instance), Some(adapter), Some(device), Some(queue)) = (
                rw.get_resource::<RenderInstance>(),
                rw.get_resource::<RenderAdapter>(),
                rw.get_resource::<RenderDevice>(),
                rw.get_resource::<RenderQueue>(),
            ) else {
                return;
            };
            flash_hud::SharedGpu {
                instance: (**instance.0).clone(),
                adapter: (**adapter.0).clone(),
                device: device.wgpu_device().clone(),
                queue: (**queue.0).clone(),
            }
        };
        render_app
            .insert_resource(bridge)
            .add_systems(ExtractSchedule, render::extract_hud_frame)
            .add_systems(
                Render,
                render::swap_hud_gpu_texture
                    .in_set(RenderSystems::PrepareAssets)
                    .after(
                        bevy::render::render_asset::prepare_assets::<
                            bevy::render::texture::GpuImage,
                        >,
                    )
                    .before(
                        bevy::render::render_asset::prepare_assets::<
                            bevy::ui_render::PreparedUiMaterial<render::PremultipliedHudMaterial>,
                        >,
                    ),
            );
        app.world_mut().resource_mut::<render::SharedRenderGpu>().0 = Some(shared_gpu);
    }
}
