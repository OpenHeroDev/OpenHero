//! Docked Bevy UI for the Preferences window (`openhero_preferences`).
//!
//! Replaces SWTOR's Flash `PreferencesWindow` and the standalone Addon Manager
//! window with a unified, responsive two-pane Bevy panel inside a `DockedPanel`
//! shell. The window's frame has the titlebar, the dragging and the `X` close
//! button; this module renders all tabs, categories, controls, keybindings,
//! embedded Menubar Customizer, embedded Addons page, and `OptionPageProvider`
//! pages.

pub mod addons_page;
mod draw;
pub mod model;

use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::sync::atomic::{AtomicBool, Ordering};

use bevy::ecs::system::SystemParam;
use bevy::input::ButtonState;
use bevy::input::gamepad::{Gamepad, GamepadButton};
use bevy::input::keyboard::KeyboardInput;
use bevy::input::mouse::MouseScrollUnit;
use bevy::prelude::*;
use bevy::window::PrimaryWindow;
use flash_hud::Value;
use flash_hud::options::OptionControlKind;
use input::Binding;
use input::options::{self as opts, WantedSize};
use openhero_state::menu_pad::ButtonChanges;
use viewer::display::Display;

use crate::Game;
use crate::addon_runtime::{AddonCatalog, AddonRescanRequest, AddonToggleRequest};
use crate::menu_focus::{
    Layer, MenuAct, MenuFocusSettings, MenuHand, MenuTarget, OpenWindow, Symbols, TargetId,
    WindowTraits, symbols,
};

use super::docks::{modern_window_dock_frac, rust_frame_spec_at};
use super::menubar_ui::{self, MenubarState};
use super::render::GameUiFont;
use super::retail_ui::RetailScroll;
use super::size_bar::SizeRange;
use super::window_frame::{
    FrameMenus, RustFrameChrome, RustFrameSpec, RustWindowFrames, scrolled_into_view, steady,
};
use super::{Overlay, inventory_ui, sheet_ui};
use addons_page::{AddonAction, AddonsPageState};
use model::{
    FeatureCategory, GameCategory, KeyBindCapture, KeyBindProfileKind, PadCatch, PreferencesDraft,
    PreferencesSnapshot, PrefsTab, SidebarItem, assign_keybind, build_resolution_choices,
    capture_key_binding, capture_mouse_binding, clear_keybind_slot, dispatch_custom_option_change,
    held_on, reset_action_to_default, sidebar_items, start_cancels, window_mode_from_name,
    window_mode_name,
};

/// Custom Flash menu ID for the Preferences window.
pub const PREFERENCES_ID: &str = "openhero_preferences";

/// The window's inside at 100%. Its controls and texts have the sizes that they
/// have in SWTOR. SWTOR's window is larger (1220 by 697), but it would fill a
/// screen with 720 lines and leave the HUD scale nothing to change there.
const DESIGN_BODY: Vec2 = Vec2::new(1050.0, 600.0);
const MIN_BODY: Vec2 = Vec2::new(520.0, 340.0);
const SCROLL_STEP_PX: f32 = 34.0;
/// A scroll position past the end of any page. The layout stops at the end.
const SCROLL_END: f32 = 100_000.0;

// ---------------------------------------------------------------------------
// The parts of the window for the shared menu focus
// ---------------------------------------------------------------------------

/// A control of the open page. All of them are in one list, so the D-pad goes
/// through the whole page, also the rows out of view, before it leaves it.
pub(super) fn page_target(id: TargetId) -> MenuTarget {
    MenuTarget::new(PREFERENCES_ID, id).in_list("page")
}

pub(super) fn sidebar_target_id(item: &SidebarItem) -> TargetId {
    TargetId::of("sidebar", format!("{item:?}"))
}

pub(super) fn tab_target_id(tab: PrefsTab) -> TargetId {
    TargetId::of("tabs", tab.label())
}

pub(super) fn slider_target_id(id: &SliderId) -> TargetId {
    TargetId::of("slider", format!("{id:?}"))
}

/// An open drop-down list is a window of its own.
pub(super) fn dropdown_window(id: &DropdownId) -> String {
    format!("{PREFERENCES_ID}/{id:?}")
}

/// So is the question whether the page should be reset.
pub(super) fn default_question() -> String {
    format!("{PREFERENCES_ID}/default")
}

/// So is the question whether a button's hold or its press is meant.
pub(super) fn hold_question() -> String {
    format!("{PREFERENCES_ID}/hold")
}

/// What is open above the page. Only one of them can be open.
fn above(state: &PreferencesState) -> Option<OpenWindow> {
    if state.confirm_default {
        return Some(OpenWindow::question(&default_question()));
    }
    if state.held_button().is_some() {
        return Some(OpenWindow::question(&hold_question()));
    }
    let id = state.open_dropdown.as_ref()?;
    Some(OpenWindow::new(&dropdown_window(id)).layer(Layer::List))
}

/// The entry `by` places after `now`, or `None` at the end of the list.
fn neighbour<T: PartialEq + Clone>(all: &[T], now: &T, by: i32) -> Option<T> {
    let at = all.iter().position(|x| x == now)?;
    all.get(at.checked_add_signed(by as isize)?).cloned()
}

/// Where the focus goes when another page opens. A focus in the sidebar or on
/// the tabs stays there, on the entry that is open now. In the page itself the
/// focus goes to where it was on that page before.
fn focus_after_turn(focused: &str, tab: PrefsTab, sidebar: &SidebarItem) -> Option<TargetId> {
    match focused.split_once('/')?.0 {
        "sidebar" => Some(sidebar_target_id(sidebar)),
        "tabs" => Some(tab_target_id(tab)),
        _ => None,
    }
}

// ---------------------------------------------------------------------------
// The options of the Gamepad page, as the shared menu focus reads them
// ---------------------------------------------------------------------------

/// The saved options as the menu focus reads them.
pub(crate) fn menu_focus_settings(saved: &opts::GamepadMenus) -> MenuFocusSettings {
    MenuFocusSettings {
        enabled: saved.enabled,
        repeat_delay: saved.repeat_delay,
        repeat_speed: saved.repeat_speed,
        free_pointer_speed: saved.free_pointer_speed,
        symbols: match saved.symbols {
            opts::PadSymbols::Automatic => Symbols::Automatic,
            opts::PadSymbols::Xbox => Symbols::Xbox,
            opts::PadSymbols::PlayStation => Symbols::PlayStation,
            opts::PadSymbols::Nintendo => Symbols::Nintendo,
            opts::PadSymbols::SteamDeck => Symbols::SteamDeck,
        },
        swap_a_and_b: saved.swap_a_and_b,
        hint_bar: saved.hint_bar,
        conversation_hints: saved.conversation_hints,
        window_ring: saved.window_ring,
        hold_time: saved.hold_time,
        ..default()
    }
}

/// The settings for the next frame. `needed` says that a screen is open which
/// always works with a gamepad, so that nobody can lock themselves out.
/// `held` says that A or B is down. The two trade places only after both are
/// up, because a press has to end as the button it began as.
fn next_menu_settings(
    saved: &opts::GamepadMenus,
    needed: bool,
    held: bool,
    now: &MenuFocusSettings,
) -> MenuFocusSettings {
    let mut next = menu_focus_settings(saved);
    next.enabled |= needed;
    if held {
        next.swap_a_and_b = now.swap_a_and_b;
    }
    next
}

/// Whether a screen is open that works with a gamepad even while the menu
/// focus is switched off. They lead to the option that switches it on again,
/// and the game itself has no use for the gamepad on the others.
fn needs_menu_focus(overlay: Option<&Overlay>) -> bool {
    crate::charselect::active()
        || crate::ccs::active()
        || overlay.is_some_and(|o| {
            o.windows.is_open(PREFERENCES_ID)
                || o.windows.is_open(super::game_windows::ESCAPE_ID)
                || o.death_window_open
        })
}

static ADDONS_TAB_WANTED: AtomicBool = AtomicBool::new(false);

/// Builds the [`RustFrameSpec`] for `openhero_preferences`.
pub(crate) fn frame_spec(saved_position: Option<[f32; 2]>) -> RustFrameSpec {
    let (size, _) = frame_size(Vec2::new(1920.0, 1080.0), 1.0.into());
    rust_frame_spec_at(
        PREFERENCES_ID,
        "PREFERENCES",
        RustFrameChrome::Standard,
        size.to_array(),
        saved_position,
    )
}

/// The size of the window's frame on a stage of `stage` pixels, and what its
/// size bar goes over.
pub(crate) fn frame_size(stage: Vec2, wanted: WantedSize) -> (Vec2, SizeRange) {
    let [left, top, right, bottom] = super::docks::insets(PREFERENCES_ID);
    let border = Vec2::new(left + right, top + bottom);
    let max_fit = (stage - Vec2::new(24.0, 24.0)).max(Vec2::new(320.0, 240.0));
    let max_body = (max_fit - border).max(Vec2::new(240.0, 160.0));
    let range = SizeRange::new(
        wanted,
        (stage.y / 1080.0).clamp(1.0, 2.5),
        (max_body / DESIGN_BODY).min_element(),
        (MIN_BODY / DESIGN_BODY).min_element(),
    );
    let body = (DESIGN_BODY * range.pixels()).max(MIN_BODY.min(max_body));
    ((body + border).round().min(max_fit), range)
}

/// The scale of the window's content. It stays the same while the window moves,
/// so the content is not drawn anew for that.
pub(crate) fn compute_ui_scale(logical_win: Vec2, ui_scale: f32, place: [f32; 4]) -> f32 {
    let ui = ui_scale.max(0.1);
    let inside = (logical_win / ui)
        * Vec2::new(
            (place[2] - place[0]).max(0.001),
            (place[3] - place[1]).max(0.001),
        );
    let scale = (inside.x / DESIGN_BODY.x).min(inside.y / DESIGN_BODY.y);
    steady(scale.clamp(0.35, 2.0))
}

fn fit(rust_frames: &mut RustWindowFrames, stage: Vec2, wanted: WantedSize) {
    let (size, range) = frame_size(stage, wanted);
    rust_frames.fit(PREFERENCES_ID, size, range, stage);
}

/// Returns whether the Preferences window is currently open.
pub fn is_open(o: &Overlay) -> bool {
    o.windows.is_open(PREFERENCES_ID)
}

/// Whether the Preferences window, or the question about the look, is open on
/// character select. It then has the mouse and the keys to itself, and the
/// screen behind it gets neither.
pub(super) fn covers_select(game: &Game) -> bool {
    (game.flash_prefs_open || crate::look_choice::is_open()) && crate::charselect::active()
}

/// Opens or closes the Preferences window through one unified path.
pub fn set_open(o: &mut Overlay, game: &mut Game, want_open: bool) {
    let was_open = is_open(o);
    if want_open {
        if crate::charselect::active() {
            // The two windows of this screen are not open together.
            o.windows.set_open(super::custom_menus::LOAD_GAME_ID, false);
        }
        super::custom_menus::register_builtins(o);
        super::custom_menus::open_builtin_menu(o, PREFERENCES_ID);
    } else if was_open {
        super::custom_menus::toggle_builtin_menu(o, PREFERENCES_ID);
    } else {
        o.windows.set_open(PREFERENCES_ID, false);
    }
    let now_open = is_open(o);
    o.prefs_open = now_open;
    game.flash_prefs_open = now_open;
}

/// Opens the Preferences window.
pub fn open(o: &mut Overlay, game: &mut Game) {
    set_open(o, game, true);
}

/// Closes the Preferences window.
pub fn close(o: &mut Overlay, game: &mut Game) {
    set_open(o, game, false);
}

/// Toggles the Preferences window open or closed.
pub fn toggle(o: &mut Overlay, game: &mut Game) {
    set_open(o, game, !is_open(o));
}

/// Opens the Preferences window directly to the `Addons` -> `Installed Addons` page.
pub fn open_addons(o: &mut Overlay, game: &mut Game) {
    ADDONS_TAB_WANTED.store(true, Ordering::Relaxed);
    set_open(o, game, true);
}

#[derive(Resource)]
pub(crate) struct PreferencesState {
    pub root: Option<Entity>,
    pub tab: PrefsTab,
    pub sidebar: SidebarItem,
    pub kb_profile: KeyBindProfileKind,
    pub draft: Option<PreferencesDraft>,
    pub addons: AddonsPageState,
    pub scroll_y: f32,
    pub sidebar_scroll_y: f32,
    /// What the two scroll bars show.
    pub page_bar: RetailScroll,
    pub sidebar_bar: RetailScroll,
    /// The scroll bar that the mouse drags, and where on its thumb the mouse
    /// holds it, as a part of the track.
    pub held_bar: Option<(Pane, f32)>,
    pub window_size: Option<UVec2>,
    pub open_dropdown: Option<DropdownId>,
    pub confirm_default: bool,
    pub capture: Option<KeyBindCapture>,
    /// The gamepad button that the player holds down for it.
    pub catch: PadCatch,
    pub keybind_warning: Option<String>,
    pub active_slider: Option<SliderId>,
    pub drawn: u64,
    pub was_hidden: bool,
    pub last_place_scale: Option<([f32; 4], f32)>,
    /// How many windows have a size of their own.
    pub own_sizes: usize,
}

impl PreferencesState {
    /// Whether the window waits for a new binding, and if so, whether the
    /// Start button leaves that.
    pub(crate) fn waits_for_binding(&self) -> Option<bool> {
        self.capturing().map(start_cancels)
    }

    /// The row that waits for a new binding.
    fn capturing(&self) -> Option<&KeyBindCapture> {
        self.capture.as_ref().filter(|c| c.held.is_none())
    }

    /// The gamepad button that the player held down for a row, and the row.
    /// The game asks whether a hold or a press is meant.
    fn held_button(&self) -> Option<(&KeyBindCapture, &Binding)> {
        let capture = self.capture.as_ref()?;
        Some((capture, capture.held.as_ref()?))
    }
}

impl Default for PreferencesState {
    fn default() -> Self {
        Self {
            root: None,
            tab: PrefsTab::Game,
            sidebar: SidebarItem::Game(GameCategory::Graphics),
            kb_profile: KeyBindProfileKind::KeyboardMouse,
            draft: None,
            addons: AddonsPageState::default(),
            scroll_y: 0.0,
            sidebar_scroll_y: 0.0,
            page_bar: RetailScroll::FITS,
            sidebar_bar: RetailScroll::FITS,
            held_bar: None,
            window_size: None,
            open_dropdown: None,
            confirm_default: false,
            capture: None,
            catch: PadCatch::default(),
            keybind_warning: None,
            active_slider: None,
            drawn: 0,
            was_hidden: true,
            last_place_scale: None,
            own_sizes: 0,
        }
    }
}

#[derive(Component)]
pub(super) struct PrefsRoot;

#[derive(Component)]
pub(super) struct PrefsContentScroll;

#[derive(Component)]
pub(super) struct PrefsSidebarScroll;

/// One of the two parts of the window that scroll.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Pane {
    Sidebar,
    Page,
}

/// The panel around a part that scrolls. The mouse wheel works on all of it.
#[derive(Component)]
pub(super) struct PrefsPanel(pub Pane);

#[derive(Component)]
pub(super) struct PrefsScrollBar(pub Pane);

/// The most that a node can be scrolled, in the units of its `ScrollPosition`.
fn most_scroll(node: &ComputedNode) -> f32 {
    ((node.content_size().y - node.size().y) * node.inverse_scale_factor()).max(0.0)
}

/// What the scroll bar of a node shows, or `None` before its first layout.
fn bar_of(scroll: f32, node: &ComputedNode) -> Option<RetailScroll> {
    let (all, window) = (node.content_size().y, node.size().y);
    let most = most_scroll(node);
    (window > 0.0).then(|| RetailScroll {
        at: if most > 0.0 {
            (scroll / most).clamp(0.0, 1.0)
        } else {
            0.0
        },
        shown: window / all.max(window),
    })
}

#[derive(Component, Clone)]
pub(super) struct SliderTrack {
    pub id: SliderId,
    pub min: f32,
    pub max: f32,
    pub step: f32,
}

/// The entries of the Action Style page's preset list.
pub(crate) const ACTION_PRESETS: [opts::ActionPreset; 3] = [
    opts::ActionPreset::Camera,
    opts::ActionPreset::AllExtras,
    opts::ActionPreset::Custom,
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum BoolId {
    Vsync,
    Bloom,
    GroundClutter,
    SaberMarks,
    BlasterMarks,
    SaberSmear,
    RoundSabers,
    HideOpenPhaseWalls,
    Dismemberment,
    Decapitation,
    AnimatedDeaths,
    AmbientOcclusion,
    SmoothShadows,
    DynamicResolution,
    ConversationDepthOfField,
    BendingGrass,
    CuttableGrass,
    ShorelineFoam,
    MoreEffectLights,
    BoltLights,
    MinspecShaders,
    ClothPhysics,
    NpcCloth,
    ConversationCloth,
    ShowPerfOverlay,
    SmartCamera,
    AutoFaceTarget,
    AutoTargetClosest,
    /// The windows have a scale of their own, apart from the HUD's.
    OwnMenuScale,
    /// Every window except the Options menu shows a size bar beside its close button.
    WindowSizeBars,
    RandomFlurry,
    BoltJolts,
    LootBeams,
    ReplyHighlight,
    ReplySigns,
    RoundBolts,
    TacticalAutoAttack,
    TacticalQuickbars,
    TacticalSwapCorners,
    AbilitiesByLevel,
    AbilityWheel,
    AbilityWheelSlow,
    InvertY,
    /// One of the action style's extra combat rules.
    ActionRule(opts::ActionRule),
    ActionGroundOnTarget,
    ActionShoulderLeft,
    ActionDynamicFov,
    ActionFreeOrbitOoc,
    FirstPerson,
    ActionDoubleTapDodge,
    ActionOneSwingPerPress,
    ActionOneShotPerPress,
    ActionDirectionalSwings,
    ActionBladeSweep,
    ActionCrosshairAlways,
    ActionInteractPrompt,
    ActionInteractCovers,
    ActionMinimalHud,
    ActionTopCompass,
    FlytextEnabled,
    SubtitlesAbove,
    NameplateShowSelf,
    NameplateShowFriendlyNpcs,
    NameplateShowEnemyNpcs,
    NameplateShowCompanion,
    NameplateAlwaysShow,
    NameplateScaleWithDistance,
    NameplateFriendlyHealthBar,
    NameplateEnemyHealthBar,
    NameplateHealthOnlyDamaged,
    GodMode,
    Autoplay,
    UnlockAllAppearances,
    MenuFocus,
    MenuSwapAAndB,
    MenuHintBar,
    ConversationHints,
    Custom(String),
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) enum SliderId {
    FrameLimit,
    Gamma,
    UpscaleSharpness,
    DynamicResolutionFps,
    ShadowCascades,
    ShadowDistance,
    GrassDistance,
    DismembermentRate,
    WeaponDamage,
    PowerDamage,
    EnemyDamage,
    CompanionDamage,
    AbilityQueueMs,
    MouseSpeed,
    StickSpeed,
    DeadZone,
    ActionShoulderOffset,
    ActionVerticalOffset,
    CameraSideOffset,
    CameraVerticalOffset,
    FirstPersonFov,
    FirstPersonBob,
    ActionReticleOpacity,
    HudScale,
    MenuScale,
    FlytextScale,
    SubtitleScale,
    SubtitleBackground,
    FxLimit,
    MenuRepeatDelay,
    ButtonHoldTime,
    MenuRepeatSpeed,
    MenuPointerSpeed,
    Custom(String),
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) enum DropdownId {
    WindowMode,
    Resolution,
    VsyncMode,
    GraphicsPreset,
    AntiAliasing,
    Upscaler,
    UpscaleQuality,
    Anisotropy,
    Colorblind,
    ShadowQuality,
    ShadowMapSize,
    ViewDistance,
    PropDetail,
    GrassQuality,
    SkinNormalStrength,
    CombatStyle,
    Difficulty,
    ActionPreset,
    QuickCastGround,
    ActionBarStyle,
    HudProfile,
    /// The interface layout of one combat style.
    StyleProfile(opts::CombatStyle),
    SpeakerColour,
    Loadout,
    Discipline,
    PlayerModel,
    SimPop,
    FxQuality,
    MenuSymbols,
    MenuWindowRing,
    Custom(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum TestingAction {
    CharacterCreator,
    SpawnEnemy,
    RemoveEnemies,
    MapPicker,
    TestArea,
    GrantStarterCompanion,
    ResetControls,
    RestartEsseles,
    RestartBlackTalon,
    RestartTython,
    StartFallenEmpire,
    WipeFlashpoints,
    ReportIssue,
    StoryClass(&'static str),
}

impl TestingAction {
    /// Whether the tool works on a character in the world, so character select
    /// greys it out.
    pub(super) fn needs_character(self) -> bool {
        !matches!(self, Self::ResetControls | Self::ReportIssue)
    }
}

#[derive(Component, Clone)]
pub(super) enum PrefAction {
    SelectTab(PrefsTab),
    SelectSidebar(SidebarItem),
    ToggleBool(BoolId),
    StepSlider(SliderId, f32),
    ToggleDropdown(DropdownId),
    SelectDropdown(DropdownId, usize),
    SelectKeyBindProfile(KeyBindProfileKind),
    BeginKeyBindCapture {
        action: input::Action,
        slot: usize,
    },
    ClearKeyBindSlot {
        action: input::Action,
        slot: usize,
    },
    ResetKeyBindRow(input::Action),
    /// The action gets a hold of the button that the player held down, or a
    /// press of it.
    TakeHeldButton {
        hold: bool,
    },
    DropHeldButton,
    Testing(TestingAction),
    /// Take their own sizes from the windows that have one.
    OneWindowSize,
    FooterCancel,
    FooterDefault,
    FooterConfirmDefaultYes,
    FooterConfirmDefaultNo,
    FooterOk,
    FooterApply,
}

#[derive(SystemParam)]
pub(super) struct PrefsEnv<'w, 's> {
    pub overlay: Option<ResMut<'w, Overlay>>,
    pub game: ResMut<'w, Game>,
    pub display: ResMut<'w, Display>,
    pub inventory: ResMut<'w, inventory_ui::PlayerInventory>,
    pub catalog: Option<Res<'w, AddonCatalog>>,
    pub menubar: ResMut<'w, MenubarState>,
    pub state: ResMut<'w, PreferencesState>,
    pub ui_scale: Res<'w, UiScale>,
    pub font: Option<Res<'w, GameUiFont>>,
    pub bold: Option<Res<'w, super::render::GameUiFontBold>>,
    pub keys: Res<'w, ButtonInput<KeyCode>>,
    /// The real mouse, for a capture of its buttons only.
    pub mouse: Res<'w, ButtonInput<MouseButton>>,
    pub hand: MenuHand<'w, 's>,
    pub menus: FrameMenus<'w, 's>,
    pub windows: Query<'w, 's, &'static Window, With<PrimaryWindow>>,
    /// The gamepads themselves, for a capture of their buttons only.
    pub gamepads: Query<'w, 's, &'static Gamepad>,
    pub time: Res<'w, Time<Real>>,
    pub rust_frames: ResMut<'w, RustWindowFrames>,
    pub menu_settings: Option<ResMut<'w, MenuFocusSettings>>,
}

impl PrefsEnv<'_, '_> {
    /// Gives the menu focus the player's options. This runs in every frame,
    /// so it covers the start of the program, the Apply button and any other
    /// code that changes the saved options.
    fn sync_menu_settings(&mut self) {
        let needed = needs_menu_focus(self.overlay.as_deref());
        let held = self
            .gamepads
            .iter()
            .any(|pad| pad.any_pressed([GamepadButton::South, GamepadButton::East]));
        if let Some(settings) = self.menu_settings.as_mut() {
            let saved = &self.game.menu.gameplay.gamepad_menus;
            let mut next = next_menu_settings(saved, needed, held, settings);
            if let Some(pad) = self.game.mapper.profiles.get(opts::PAD) {
                next.ring_buttons = pad.ring_buttons();
            }
            settings.set_if_neq(next);
        }
    }
}

#[derive(SystemParam)]
pub(super) struct PrefsQueries<'w, 's> {
    pub typed: MessageReader<'w, 's, KeyboardInput>,
    pub root_q: Query<
        'w,
        's,
        (
            &'static mut Node,
            &'static mut Visibility,
            &'static mut GlobalZIndex,
        ),
        With<PrefsRoot>,
    >,
    pub scroll_q: Query<
        'w,
        's,
        (
            &'static mut ScrollPosition,
            &'static ComputedNode,
            &'static UiGlobalTransform,
        ),
        (With<PrefsContentScroll>, Without<PrefsSidebarScroll>),
    >,
    pub sidebar_scroll_q: Query<
        'w,
        's,
        (
            &'static mut ScrollPosition,
            &'static ComputedNode,
            &'static UiGlobalTransform,
        ),
        (With<PrefsSidebarScroll>, Without<PrefsContentScroll>),
    >,
    pub panels: Query<
        'w,
        's,
        (
            &'static PrefsPanel,
            &'static ComputedNode,
            &'static UiGlobalTransform,
        ),
    >,
    pub bars: Query<
        'w,
        's,
        (
            &'static PrefsScrollBar,
            &'static mut RetailScroll,
            &'static mut Node,
            &'static ComputedNode,
            &'static UiGlobalTransform,
        ),
        (Without<PrefsRoot>, Without<menubar_ui::MenubarDragGhost>),
    >,
    pub pref_btns: Query<'w, 's, (&'static Interaction, &'static PrefAction), Changed<Interaction>>,
    pub addon_btns:
        Query<'w, 's, (&'static Interaction, &'static AddonAction), Changed<Interaction>>,
    pub slider_tracks: Query<
        'w,
        's,
        (
            &'static Interaction,
            &'static SliderTrack,
            &'static ComputedNode,
            &'static UiGlobalTransform,
        ),
    >,
    pub ghost_q: Query<
        'w,
        's,
        (&'static mut Node, &'static mut Visibility),
        (With<menubar_ui::MenubarDragGhost>, Without<PrefsRoot>),
    >,
    pub mb_toggles: Query<
        'w,
        's,
        (
            Ref<'static, Interaction>,
            &'static menubar_ui::CategoryToggle,
        ),
    >,
    pub mb_hide_btns: Query<
        'w,
        's,
        (&'static Interaction, &'static menubar_ui::ItemHideBtn),
        Changed<Interaction>,
    >,
    pub mb_resets:
        Query<'w, 's, &'static Interaction, (With<menubar_ui::ResetBtn>, Changed<Interaction>)>,
    pub mb_rows: Query<'w, 's, (&'static Interaction, &'static menubar_ui::ItemRow)>,
    pub mb_cols: Query<'w, 's, (&'static Interaction, &'static menubar_ui::CategoryColumn)>,
    pub toggle_writer: MessageWriter<'w, AddonToggleRequest>,
    pub rescan_writer: MessageWriter<'w, AddonRescanRequest>,
}

/// Whether an open window has to close: the interface is hidden, one of the
/// `scenes` that have no room for the window is on, or the player has left the
/// screen it was opened on (`opened_at_select` is `None` on its first frame).
fn has_to_close(
    shown: bool,
    opened_at_select: Option<bool>,
    at_select: bool,
    scenes: &[bool],
) -> bool {
    !shown || scenes.contains(&true) || opened_at_select.is_some_and(|was| was != at_select)
}

/// Bevy system that synchronizes Preferences state, handles all UI interactions,
/// and rebuilds the docked Preferences panel only when state or layout changes.
pub(super) fn update(mut commands: Commands, mut env: PrefsEnv, mut q: PrefsQueries) {
    env.sync_menu_settings();
    let Some(mut overlay) = env.overlay.take() else {
        return;
    };

    menubar_ui::sync_startup(&mut overlay, &mut env.menubar);

    if ADDONS_TAB_WANTED.swap(false, Ordering::Relaxed) {
        env.state.tab = PrefsTab::Addons;
        env.state.sidebar = SidebarItem::AddonsInstalled;
        env.state.scroll_y = 0.0;
        // It is the last entry of the sidebar.
        env.state.sidebar_scroll_y = SCROLL_END;
        env.state.confirm_default = false;
        env.state.open_dropdown = None;
        env.state.capture = None;
    }

    let mut open_now = is_open(&overlay);
    let at_select = crate::charselect::active();
    if open_now
        && has_to_close(
            overlay.shown,
            env.state.draft.as_ref().map(|d| d.at_select),
            at_select,
            &[
                env.game.talk.is_some(),
                env.game.creating,
                crate::ccs::active(),
            ],
        )
    {
        set_open(&mut overlay, &mut env.game, false);
        open_now = false;
    } else {
        overlay.prefs_open = open_now;
        env.game.flash_prefs_open = open_now;
    }

    if !open_now {
        overlay.prefs_open = false;
        env.game.flash_prefs_open = false;
        q.typed.clear();
        env.menus.set_above(PREFERENCES_ID, None);
        env.menus.clear();
        if let Some(root) = env.state.root.take() {
            commands.entity(root).despawn();
            env.state.last_place_scale = None;
        }
        menubar_ui::clear_drag(&mut env.menubar, &mut q.ghost_q);
        env.state.draft = None;
        env.state.capture = None;
        env.state.active_slider = None;
        env.state.open_dropdown = None;
        env.state.confirm_default = false;
        env.state.keybind_warning = None;
        env.state.addons.typing = false;
        env.state.was_hidden = true;
        env.state.scroll_y = 0.0;
        env.state.sidebar_scroll_y = 0.0;
        env.state.held_bar = None;
        overlay.prefs_typing = false;
        return;
    }

    let win_size = env
        .windows
        .single()
        .ok()
        .map(|w| UVec2::new(w.physical_width(), w.physical_height()));
    env.state.window_size = win_size;
    if env.state.draft.is_none() {
        env.state.draft = Some(PreferencesDraft::capture(&env.game, &env.display, win_size));
    }

    // Keep the Rust frame sized to the current stage and HUD scale.
    let stage_size = env
        .windows
        .single()
        .map(|w| Vec2::new(w.width().max(1.0), w.height().max(1.0)))
        .unwrap_or_else(|_| sheet_ui::stage(&overlay));
    fit(
        &mut env.rust_frames,
        stage_size,
        env.game.menu.window_size(PREFERENCES_ID),
    );

    let root = *env
        .state
        .root
        .get_or_insert_with(|| draw::spawn_root(&mut commands));

    let dock = (!overlay.modal_open())
        .then(|| modern_window_dock_frac(&env.rust_frames, stage_size, PREFERENCES_ID))
        .flatten();
    let Some(place) = dock else {
        if let Ok((_, mut vis, _)) = q.root_q.get_mut(root)
            && *vis != Visibility::Hidden
        {
            *vis = Visibility::Hidden;
        }
        menubar_ui::clear_drag(&mut env.menubar, &mut q.ghost_q);
        env.state.addons.typing = false;
        env.state.capture = None;
        env.state.active_slider = None;
        env.state.held_bar = None;
        env.state.was_hidden = true;
        overlay.prefs_typing = false;
        q.typed.clear();
        env.menus.set_above(PREFERENCES_ID, None);
        env.menus.clear();
        return;
    };

    let logical_win = env
        .windows
        .single()
        .map(|w| Vec2::new(w.width(), w.height()))
        .unwrap_or(stage_size);
    let ui = env.ui_scale.0.max(0.1);
    let scale = compute_ui_scale(logical_win, ui, place);

    if let Ok((mut node, mut vis, mut z)) = q.root_q.get_mut(root) {
        if env.state.last_place_scale != Some((place, scale)) {
            env.state.last_place_scale = Some((place, scale));
            node.left = Val::Percent(place[0] * 100.0);
            node.top = Val::Percent(place[1] * 100.0);
            node.width = Val::Percent((place[2] - place[0]).max(0.001) * 100.0);
            node.height = Val::Percent((place[3] - place[1]).max(0.001) * 100.0);
            node.padding = draw::root_padding(scale);
        }
        z.set_if_neq(GlobalZIndex(
            env.rust_frames.content_z_index(PREFERENCES_ID),
        ));
        if *vis != Visibility::Visible {
            *vis = Visibility::Visible;
        }
    }

    let font_handle = env.font.as_deref().and_then(|f| f.0.clone());
    let bold_handle = env.bold.as_deref().and_then(|f| f.0.clone());

    // The bars on the windows work while this one is open.
    let own_sizes = env.game.menu.window_sizes.len();
    let mut force_rebuild = env.state.own_sizes != own_sizes;
    env.state.own_sizes = own_sizes;

    // 1. Keybind capture mode intercepts key/mouse/gamepad input before normal UI.
    if let Some(capture) = env.state.capturing().cloned() {
        let mut captured_binding = None;
        let mut held_button = None;
        let mut cancelled = false;
        let shift = env
            .keys
            .any_pressed([KeyCode::ShiftLeft, KeyCode::ShiftRight]);
        let alt = env.keys.any_pressed([KeyCode::AltLeft, KeyCode::AltRight]);
        let ctrl = env
            .keys
            .any_pressed([KeyCode::ControlLeft, KeyCode::ControlRight]);

        for ev in q.typed.read() {
            if ev.state != ButtonState::Pressed {
                continue;
            }
            if ev.key_code == KeyCode::Escape {
                cancelled = true;
                break;
            }
            if capture.profile == KeyBindProfileKind::KeyboardMouse
                && let Some(b) = capture_key_binding(ev.key_code, shift, alt, ctrl)
            {
                captured_binding = Some(b);
                break;
            }
        }

        // A gamepad has no Escape key, so its Start button leaves the capture.
        let start = |pad: &Gamepad| pad.just_pressed(GamepadButton::Start);
        cancelled |= start_cancels(&capture) && env.gamepads.iter().any(start);

        if !cancelled
            && captured_binding.is_none()
            && capture.profile == KeyBindProfileKind::KeyboardMouse
        {
            for btn in env.mouse.get_just_pressed() {
                if *btn == MouseButton::Left {
                    continue;
                }
                if let Some(b) = capture_mouse_binding(*btn) {
                    captured_binding = Some(b);
                    break;
                }
            }
        }

        if !cancelled
            && captured_binding.is_none()
            && capture.profile == KeyBindProfileKind::Gamepad
        {
            let changes = ButtonChanges::read(env.gamepads);
            let held = held_on(env.gamepads);
            let seconds = env.time.delta_secs().min(0.25);
            let state = &mut *env.state;
            let caught = state.draft.as_ref().and_then(|draft| {
                let pad = &draft.draft.pad_profile;
                state.catch.step(&changes, held, pad, seconds)
            });
            match caught {
                Some(caught) if caught.long => held_button = Some(caught.press),
                Some(caught) => captured_binding = Some(caught.press),
                None => {}
            }
        }

        if cancelled {
            env.state.capture = None;
            force_rebuild = true;
        } else if held_button.is_some() {
            env.state.capture = Some(KeyBindCapture {
                held: held_button,
                ..capture
            });
            force_rebuild = true;
        } else if let Some(binding) = captured_binding {
            let mut warning = None;
            if let Some(draft) = env.state.draft.as_mut() {
                let style = draft.draft.style;
                let target = match capture.profile {
                    KeyBindProfileKind::KeyboardMouse => &mut draft.draft.kb_profile,
                    KeyBindProfileKind::Gamepad => &mut draft.draft.pad_profile,
                };
                warning = assign_keybind(target, style, capture.action, capture.slot, binding);
                draft.recompute_dirty();
            }
            env.state.keybind_warning = warning;
            env.state.capture = None;
            force_rebuild = true;
        }
    } else if env.state.sidebar == SidebarItem::AddonsInstalled {
        for key in q.typed.read() {
            if addons_page::handle_typing(&mut env.state.addons, key) {
                env.state.scroll_y = 0.0;
                force_rebuild = true;
            }
        }
    } else {
        q.typed.clear();
    }

    // The gamepad's buttons that are not clicks. None arrive during a capture.
    let mut pref_actions = Vec::new();
    for press in env.menus.presses(PREFERENCES_ID) {
        let in_page = press.is_for(PREFERENCES_ID);
        match press.act {
            // The list or a question. The window itself closes as with the
            // Escape key.
            MenuAct::Close if !in_page => {
                env.state.open_dropdown = None;
                env.state.confirm_default = false;
                env.state.capture = None;
                force_rebuild = true;
            }
            MenuAct::LeaveText => {
                env.state.addons.typing = false;
                force_rebuild = true;
            }
            MenuAct::Tab(by) if in_page => {
                let pages = env.state.draft.as_ref().map(|d| &d.draft.custom_pages);
                let items = sidebar_items(env.state.tab, pages.map_or(&[][..], |p| p));
                let next = neighbour(&items, &env.state.sidebar, by);
                pref_actions.extend(next.map(PrefAction::SelectSidebar));
            }
            MenuAct::Page(by) if in_page => {
                let next = neighbour(&PrefsTab::ALL, &env.state.tab, by);
                pref_actions.extend(next.map(PrefAction::SelectTab));
            }
            MenuAct::Adjust(dir) => {
                let track = q
                    .slider_tracks
                    .iter()
                    .find(|(_, track, ..)| Some(slider_target_id(&track.id)) == press.target);
                pref_actions.extend(
                    track.map(|(_, t, ..)| PrefAction::StepSlider(t.id.clone(), dir.sign() as f32)),
                );
            }
            _ => {}
        }
    }

    // 2. Embedded Menubar Customizer interactions.
    if env.state.sidebar == SidebarItem::Feature(FeatureCategory::Menubar) {
        if menubar_ui::update_embedded(
            &mut commands,
            &mut env.menubar,
            &env.hand,
            &env.menus,
            &env.windows,
            &mut q.ghost_q,
            &q.mb_toggles,
            &q.mb_hide_btns,
            &q.mb_resets,
            &q.mb_rows,
            &q.mb_cols,
            font_handle.as_ref(),
            scale,
        ) {
            overlay.thread.set_menubar(env.menubar.config.clone());
            force_rebuild = true;
        }
    } else {
        menubar_ui::clear_drag(&mut env.menubar, &mut q.ghost_q);
    }

    // 3. Embedded Addons page actions.
    let mut addon_actions = Vec::new();
    for (inter, action) in &q.addon_btns {
        if *inter == Interaction::Pressed {
            addon_actions.push(action.clone());
        }
    }
    let focus_search_clicked = addon_actions
        .iter()
        .any(|a| matches!(a, AddonAction::FocusSearch));
    if env.hand.just_pressed(MouseButton::Left)
        && !focus_search_clicked
        && !env.menus.keyboard_open()
    {
        env.state.addons.typing = false;
    }
    for action in addon_actions {
        crate::ui_sound::request("play_gui_interface_buttonclick");
        if addons_page::handle_action(
            &mut env.state.addons,
            action,
            &mut q.toggle_writer,
            &mut q.rescan_writer,
        ) {
            env.state.scroll_y = 0.0;
            force_rebuild = true;
        }
    }

    // 4. Slider track drag / click.
    if !env.hand.pressed(MouseButton::Left) {
        env.state.active_slider = None;
    }
    if env.hand.just_pressed(MouseButton::Left) {
        for (inter, track, _, _) in &q.slider_tracks {
            if *inter == Interaction::Pressed {
                env.state.active_slider = Some(track.id.clone());
                break;
            }
        }
    }
    if let Some(active_id) = env.state.active_slider.clone()
        && let Some(cursor) = env.hand.cursor_physical()
    {
        for (_, track, computed, transform) in &q.slider_tracks {
            if track.id != active_id {
                continue;
            }
            // The knob's middle moves between the insides of the track's ends.
            let ends = computed.content_inset();
            let left_x = transform.translation.x - computed.size().x * 0.5 + ends.min_inset.x;
            let width = computed.size().x - ends.min_inset.x - ends.max_inset.x;
            let t = ((cursor.x - left_x) / width.max(1.0)).clamp(0.0, 1.0);
            let raw = track.min + t * (track.max - track.min);
            let snapped = if track.step > 0.0 {
                (raw / track.step).round() * track.step
            } else {
                raw
            }
            .clamp(track.min, track.max);
            if let Some(draft) = env.state.draft.as_mut() {
                let prev = get_slider(&draft.draft, &track.id);
                set_slider(&mut draft.draft, &track.id, snapped);
                let next = get_slider(&draft.draft, &track.id);
                if (next - prev).abs() > 1e-6 {
                    draft.recompute_dirty();
                    force_rebuild = true;
                }
            }
            break;
        }
    }

    // 5. Preferences buttons & controls.
    for (inter, action) in &q.pref_btns {
        if *inter == Interaction::Pressed {
            pref_actions.push(action.clone());
        }
    }

    let focused = env.menus.focused(PREFERENCES_ID);
    let focused = focused.map(|id| id.as_str().to_string());
    let page_before = (env.state.tab, env.state.sidebar.clone());
    for action in pref_actions {
        let sound = match &action {
            PrefAction::SelectTab(_) | PrefAction::SelectSidebar(_) => {
                "play_gui_interface_windowtab"
            }
            PrefAction::ToggleDropdown(id) => {
                if env.state.open_dropdown.as_ref() == Some(id) {
                    "play_gui_interface_dropdown_deactivate"
                } else {
                    "play_gui_interface_dropdown"
                }
            }
            PrefAction::SelectDropdown(_, _) => "play_gui_interface_dropdown_deactivate",
            _ => "play_gui_interface_buttonclick",
        };
        crate::ui_sound::request(sound);
        match action {
            PrefAction::SelectTab(tab) => {
                if env.state.tab != tab {
                    env.state.tab = tab;
                    let custom_pages = env
                        .state
                        .draft
                        .as_ref()
                        .map_or(&[][..], |d| &d.draft.custom_pages);
                    if let Some(first) = sidebar_items(tab, custom_pages).into_iter().next() {
                        env.state.sidebar = first;
                    }
                    env.state.scroll_y = 0.0;
                    env.state.sidebar_scroll_y = 0.0;
                    env.state.open_dropdown = None;
                    env.state.confirm_default = false;
                    env.state.capture = None;
                    env.state.addons.typing = false;
                    force_rebuild = true;
                }
            }
            PrefAction::SelectSidebar(item) => {
                if env.state.sidebar != item {
                    env.state.sidebar = item;
                    env.state.scroll_y = 0.0;
                    env.state.open_dropdown = None;
                    env.state.confirm_default = false;
                    env.state.capture = None;
                    env.state.addons.typing = false;
                    force_rebuild = true;
                }
            }
            PrefAction::ToggleBool(id) => {
                env.state.open_dropdown = None;
                if let Some(draft) = env.state.draft.as_mut() {
                    toggle_bool(&mut draft.draft, &id);
                    draft.recompute_dirty();
                    force_rebuild = true;
                }
            }
            PrefAction::StepSlider(id, delta) => {
                env.state.open_dropdown = None;
                if let Some(draft) = env.state.draft.as_mut() {
                    step_slider(&mut draft.draft, &id, delta);
                    draft.recompute_dirty();
                    force_rebuild = true;
                }
            }
            PrefAction::ToggleDropdown(id) => {
                env.state.open_dropdown = if env.state.open_dropdown.as_ref() == Some(&id) {
                    None
                } else {
                    Some(id)
                };
                force_rebuild = true;
            }
            PrefAction::SelectDropdown(id, idx) => {
                env.state.open_dropdown = None;
                let window_size = env.state.window_size;
                if let Some(draft) = env.state.draft.as_mut() {
                    select_dropdown(&mut draft.draft, &id, idx, window_size);
                    draft.recompute_dirty();
                    force_rebuild = true;
                }
            }
            PrefAction::SelectKeyBindProfile(kind) => {
                if env.state.kb_profile != kind {
                    env.state.kb_profile = kind;
                    env.state.capture = None;
                    env.state.keybind_warning = None;
                    env.state.scroll_y = 0.0;
                    env.state.sidebar_scroll_y = 0.0;
                    force_rebuild = true;
                }
            }
            PrefAction::BeginKeyBindCapture { action, slot } => {
                env.state.capture = Some(KeyBindCapture {
                    profile: env.state.kb_profile,
                    action,
                    slot,
                    held: None,
                });
                env.state.catch = PadCatch::default();
                force_rebuild = true;
            }
            PrefAction::TakeHeldButton { hold } => {
                let state = &mut *env.state;
                if let Some(capture) = state.capture.take()
                    && let Some(press) = capture.held
                    && let Some(draft) = state.draft.as_mut()
                {
                    let held = press.held().filter(|_| hold);
                    let style = draft.draft.style;
                    let pad = &mut draft.draft.pad_profile;
                    let binding = held.unwrap_or(press);
                    state.keybind_warning =
                        assign_keybind(pad, style, capture.action, capture.slot, binding);
                    draft.recompute_dirty();
                }
                force_rebuild = true;
            }
            PrefAction::DropHeldButton => {
                env.state.capture = None;
                force_rebuild = true;
            }
            PrefAction::ClearKeyBindSlot { action, slot } => {
                let kb_profile = env.state.kb_profile;
                if let Some(draft) = env.state.draft.as_mut() {
                    let target = match kb_profile {
                        KeyBindProfileKind::KeyboardMouse => &mut draft.draft.kb_profile,
                        KeyBindProfileKind::Gamepad => &mut draft.draft.pad_profile,
                    };
                    clear_keybind_slot(target, action, slot);
                    draft.recompute_dirty();
                    force_rebuild = true;
                }
            }
            PrefAction::ResetKeyBindRow(action) => {
                let kb_profile = env.state.kb_profile;
                if let Some(draft) = env.state.draft.as_mut() {
                    let (def_kb, def_pad) = opts::defaults(draft.draft.style);
                    match kb_profile {
                        KeyBindProfileKind::KeyboardMouse => {
                            reset_action_to_default(&mut draft.draft.kb_profile, &def_kb, action);
                        }
                        KeyBindProfileKind::Gamepad => {
                            reset_action_to_default(&mut draft.draft.pad_profile, &def_pad, action);
                        }
                    }
                    draft.recompute_dirty();
                    force_rebuild = true;
                }
            }
            PrefAction::OneWindowSize => {
                if let Some(draft) = env.state.draft.as_mut() {
                    draft.draft.one_window_size = true;
                    draft.recompute_dirty();
                    force_rebuild = true;
                }
            }
            PrefAction::Testing(act) if at_select && act.needs_character() => {}
            PrefAction::Testing(act) => {
                handle_testing_action(act, &mut overlay, &mut env.game, env.state.draft.as_mut());
                force_rebuild = true;
            }
            PrefAction::FooterCancel => {
                if let Some(draft) = env.state.draft.as_mut() {
                    draft.cancel();
                }
                set_open(&mut overlay, &mut env.game, false);
                overlay.prefs_typing = false;
                if let Ok((_, mut vis, _)) = q.root_q.get_mut(root) {
                    *vis = Visibility::Hidden;
                }
                return;
            }
            PrefAction::FooterDefault => {
                env.state.confirm_default = true;
                force_rebuild = true;
            }
            PrefAction::FooterConfirmDefaultYes => {
                env.state.confirm_default = false;
                let sidebar = env.state.sidebar.clone();
                let kb_profile = env.state.kb_profile;
                if let Some(draft) = env.state.draft.as_mut() {
                    draft.reset_page(&sidebar, kb_profile);
                }
                force_rebuild = true;
            }
            PrefAction::FooterConfirmDefaultNo => {
                env.state.confirm_default = false;
                force_rebuild = true;
            }
            PrefAction::FooterApply => {
                if let Some(draft) = env.state.draft.as_mut()
                    && draft.dirty
                {
                    draft.apply(
                        &mut commands,
                        &mut overlay,
                        &mut env.game,
                        &mut env.display,
                        &mut env.inventory,
                    );
                    let stage_size = env
                        .windows
                        .single()
                        .map(|w| Vec2::new(w.width().max(1.0), w.height().max(1.0)))
                        .unwrap_or_else(|_| sheet_ui::stage(&overlay));
                    fit(
                        &mut env.rust_frames,
                        stage_size,
                        env.game.menu.window_size(PREFERENCES_ID),
                    );
                    crate::ui_sound::request("play_gui_interface_applysettings");
                    force_rebuild = true;
                }
            }
            PrefAction::FooterOk => {
                if let Some(draft) = env.state.draft.as_mut()
                    && draft.dirty
                {
                    draft.apply(
                        &mut commands,
                        &mut overlay,
                        &mut env.game,
                        &mut env.display,
                        &mut env.inventory,
                    );
                    crate::ui_sound::request("play_gui_interface_applysettings");
                }
                set_open(&mut overlay, &mut env.game, false);
                overlay.prefs_typing = false;
                if let Ok((_, mut vis, _)) = q.root_q.get_mut(root) {
                    *vis = Visibility::Hidden;
                }
                return;
            }
        }
    }

    overlay.prefs_typing = env.state.addons.typing || env.state.capturing().is_some();

    if page_before != (env.state.tab, env.state.sidebar.clone())
        && let Some(id) =
            focused.and_then(|id| focus_after_turn(&id, env.state.tab, &env.state.sidebar))
    {
        env.menus.go_to(PREFERENCES_ID, id);
    }

    // 6. Scroll wheel on hovered scroll container (sidebar or right content pane).
    let wheel = env.hand.scroll();
    if wheel.delta.y != 0.0
        && let Some(cursor) = env.hand.cursor_physical()
    {
        let delta_px = match wheel.unit {
            MouseScrollUnit::Pixel => wheel.delta.y / ui,
            MouseScrollUnit::Line => wheel.delta.y * SCROLL_STEP_PX * scale,
        };
        let over = |pane: Pane| {
            q.panels
                .iter()
                .any(|(panel, node, at)| panel.0 == pane && node.contains_point(*at, cursor))
        };
        // Some pages have only text. The right stick scrolls those while the
        // focus is in a sidebar that has nothing to scroll.
        let fits = |node: &ComputedNode| node.content_size().y <= node.size().y;
        let from_sidebar = env.menus.is_pad()
            && over(Pane::Sidebar)
            && q.sidebar_scroll_q
                .single()
                .is_ok_and(|(_, node, _)| fits(node));
        if !from_sidebar
            && over(Pane::Sidebar)
            && let Ok((mut scroll, computed, _)) = q.sidebar_scroll_q.single_mut()
        {
            let most = most_scroll(computed);
            scroll.y = (scroll.y.min(most) - delta_px).clamp(0.0, most);
            env.state.sidebar_scroll_y = scroll.y;
        } else if (from_sidebar || over(Pane::Page))
            && let Ok((mut scroll, computed, _)) = q.scroll_q.single_mut()
        {
            let most = most_scroll(computed);
            scroll.y = (scroll.y.min(most) - delta_px).clamp(0.0, most);
            env.state.scroll_y = scroll.y;
        }
    }

    // The scroll bars can be dragged, as in SWTOR.
    if !env.hand.pressed(MouseButton::Left) {
        env.state.held_bar = None;
    }
    if let Some(cursor) = env.hand.cursor_physical() {
        let pressed = env.hand.just_pressed(MouseButton::Left);
        for (pane, bar, _, node, at) in &q.bars {
            let y = (cursor.y - at.translation.y) / node.size().y.max(1.0) + 0.5;
            if pressed && node.contains_point(*at, cursor) {
                env.state.held_bar = Some((pane.0, bar.hold(y)));
            }
            let Some((_, held)) = env.state.held_bar.filter(|(held, _)| *held == pane.0) else {
                continue;
            };
            let to = bar.dragged(held, y);
            match pane.0 {
                Pane::Sidebar => {
                    if let Ok((mut scroll, node, _)) = q.sidebar_scroll_q.single_mut() {
                        scroll.y = to * most_scroll(node);
                        env.state.sidebar_scroll_y = scroll.y;
                    }
                }
                Pane::Page => {
                    if let Ok((mut scroll, node, _)) = q.scroll_q.single_mut() {
                        scroll.y = to * most_scroll(node);
                        env.state.scroll_y = scroll.y;
                    }
                }
            }
        }
    }

    for (target, by) in env.menus.into_view(PREFERENCES_ID) {
        if target.as_str().starts_with("sidebar/") {
            if let Ok((mut scroll, node, _)) = q.sidebar_scroll_q.single_mut() {
                scroll.y = scrolled_into_view(scroll.y, by.y, node);
                env.state.sidebar_scroll_y = scroll.y;
            }
        } else if let Ok((mut scroll, node, _)) = q.scroll_q.single_mut() {
            scroll.y = scrolled_into_view(scroll.y, by.y, node);
            env.state.scroll_y = scroll.y;
        }
    }

    // The bars follow every way of scrolling, and the length of the page.
    if let Ok((scroll, node, _)) = q.scroll_q.single()
        && let Some(bar) = bar_of(scroll.y, node)
    {
        env.state.page_bar = bar;
    }
    if let Ok((scroll, node, _)) = q.sidebar_scroll_q.single()
        && let Some(bar) = bar_of(scroll.y, node)
    {
        env.state.sidebar_bar = bar;
    }
    for (pane, mut bar, mut node, ..) in &mut q.bars {
        match pane.0 {
            Pane::Page => {
                bar.set_if_neq(env.state.page_bar);
            }
            Pane::Sidebar => {
                bar.set_if_neq(env.state.sidebar_bar);
                // SWTOR's list of categories shows no bar while all of it fits.
                let display = if env.state.sidebar_bar.shown < 1.0 {
                    bevy::ui::Display::Flex
                } else {
                    bevy::ui::Display::None
                };
                if node.display != display {
                    node.display = display;
                }
            }
        }
    }

    env.menus.set_above(PREFERENCES_ID, above(&env.state));
    let traits = WindowTraits {
        page: Some(format!("{:?}", env.state.sidebar).into()),
        has_tabs: true,
        has_pages: true,
        ..default()
    };
    env.menus.set_traits(PREFERENCES_ID, traits);

    // 7. Rebuild UI only when state, layout, or catalog changes.
    let fp = compute_fingerprint(
        &env.state,
        env.catalog.as_deref(),
        &env.menubar,
        scale,
        font_handle.is_some(),
    );
    if force_rebuild || env.state.was_hidden || env.state.drawn != fp {
        env.state.drawn = fp;
        env.state.was_hidden = false;
        draw::rebuild(
            &mut commands,
            root,
            &env.state,
            env.catalog.as_deref(),
            &env.menubar.config,
            font_handle.as_ref(),
            bold_handle.as_ref(),
            scale,
            1.0 / ui,
        );
    }
}

fn compute_fingerprint(
    state: &PreferencesState,
    catalog: Option<&AddonCatalog>,
    menubar: &MenubarState,
    scale: f32,
    has_font: bool,
) -> u64 {
    let mut h = DefaultHasher::new();
    state.tab.hash(&mut h);
    state.sidebar.hash(&mut h);
    state.kb_profile.hash(&mut h);
    state.open_dropdown.hash(&mut h);
    state.confirm_default.hash(&mut h);
    state.capture.is_some().hash(&mut h);
    if let Some(c) = &state.capture {
        c.action.hash(&mut h);
        c.slot.hash(&mut h);
        c.held.is_some().hash(&mut h);
    }
    state.keybind_warning.hash(&mut h);
    // The Key Bindings page names the buttons of the gamepad in use.
    symbols::family_in_words().hash(&mut h);
    if let Some(d) = &state.draft {
        d.dirty.hash(&mut h);
    }
    addons_page::compute_fingerprint(catalog, &state.addons, has_font).hash(&mut h);
    menubar.config.enabled.hash(&mut h);
    menubar.config.items.hash(&mut h);
    ((scale * 1000.0).round() as i32).hash(&mut h);
    has_font.hash(&mut h);
    h.finish()
}

fn handle_testing_action(
    act: TestingAction,
    overlay: &mut Overlay,
    game: &mut Game,
    draft: Option<&mut PreferencesDraft>,
) {
    if act == TestingAction::ReportIssue {
        menubar_ui::open_issue_reporter();
        return;
    }
    if act == TestingAction::ResetControls {
        if let Some(d) = draft {
            let (def_kb, def_pad) = opts::defaults(d.draft.style);
            d.draft.kb_profile = def_kb.clone();
            d.draft.pad_profile = def_pad.clone();
            d.original.kb_profile = def_kb;
            d.original.pad_profile = def_pad;
            d.recompute_dirty();
        }
        overlay.local_commands.push((
            "cmdSetOptionValue".to_string(),
            vec![
                Value::String("openhero_reset_controls".to_string()),
                Value::String("true".to_string()),
            ],
        ));
        return;
    }
    let (cmd, id, val) = match act {
        TestingAction::CharacterCreator => (
            "cmdOptionPreChangeCallback",
            "openhero_char_creator",
            "true",
        ),
        TestingAction::SpawnEnemy => ("cmdOptionPreChangeCallback", "openhero_spawn_enemy", "true"),
        TestingAction::RemoveEnemies => (
            "cmdOptionPreChangeCallback",
            "openhero_remove_enemies",
            "true",
        ),
        TestingAction::MapPicker => ("cmdOptionPreChangeCallback", "openhero_map_picker", "true"),
        TestingAction::TestArea => ("cmdOptionPreChangeCallback", "openhero_test_area", "true"),
        TestingAction::GrantStarterCompanion => (
            "cmdOptionPreChangeCallback",
            "OpenHero_Testing_GrantStarterCompanion",
            "true",
        ),
        TestingAction::RestartEsseles => (
            "cmdOptionPreChangeCallback",
            "openhero_restart_esseles",
            "true",
        ),
        TestingAction::RestartBlackTalon => (
            "cmdOptionPreChangeCallback",
            "openhero_restart_black_talon",
            "true",
        ),
        TestingAction::RestartTython => (
            "cmdOptionPreChangeCallback",
            "openhero_restart_assault_on_tython",
            "true",
        ),
        TestingAction::StartFallenEmpire => (
            "cmdOptionPreChangeCallback",
            "openhero_start_fallen_empire",
            "true",
        ),
        TestingAction::WipeFlashpoints => (
            "cmdOptionPreChangeCallback",
            "openhero_wipe_flashpoints",
            "true",
        ),
        TestingAction::StoryClass(class_label) => {
            ("cmdSetOptionValue", "openhero_story_class", class_label)
        }
        TestingAction::ResetControls | TestingAction::ReportIssue => unreachable!(),
    };
    let _ = game;
    overlay.local_commands.push((
        cmd.to_string(),
        vec![
            Value::String(id.to_string()),
            Value::String(val.to_string()),
        ],
    ));
}

pub(super) fn get_bool(s: &PreferencesSnapshot, id: &BoolId) -> bool {
    let gp = &s.gameplay;
    let gr = &gp.graphics;
    match id {
        BoolId::Vsync => s.display.vsync,
        BoolId::Bloom => gr.bloom,
        BoolId::GroundClutter => gr.ground_clutter,
        BoolId::SaberMarks => gr.saber_marks,
        BoolId::BlasterMarks => gr.blaster_marks,
        BoolId::SaberSmear => gr.saber_smear,
        BoolId::RoundSabers => gr.round_sabers,
        BoolId::HideOpenPhaseWalls => gr.hide_open_phase_walls,
        BoolId::Dismemberment => gr.dismemberment,
        BoolId::Decapitation => gr.decapitation,
        BoolId::AnimatedDeaths => gr.animated_deaths,
        BoolId::AmbientOcclusion => gr.ambient_occlusion,
        BoolId::SmoothShadows => gr.smooth_shadows,
        BoolId::DynamicResolution => gr.dynamic_resolution,
        BoolId::ConversationDepthOfField => gr.conversation_depth_of_field,
        BoolId::BendingGrass => gr.bending_grass,
        BoolId::CuttableGrass => gr.cuttable_grass,
        BoolId::ShorelineFoam => gr.shoreline_foam,
        BoolId::MoreEffectLights => gr.more_effect_lights,
        BoolId::BoltLights => gr.bolt_lights,
        BoolId::MinspecShaders => gr.minspec_shaders,
        BoolId::ClothPhysics => gp.cloth_physics,
        BoolId::NpcCloth => gr.npc_cloth_simulation,
        BoolId::ConversationCloth => gr.conversation_cloth_simulation,
        BoolId::ShowPerfOverlay => gr.show_perf_overlay,
        BoolId::SmartCamera => gp.smart_camera,
        BoolId::OwnMenuScale => gp.menu_scale != 0,
        BoolId::WindowSizeBars => gp.window_size_bars,
        BoolId::AutoFaceTarget => gp.auto_face_target,
        BoolId::AutoTargetClosest => gp.auto_target_closest,
        BoolId::RandomFlurry => gp.random_flurry,
        BoolId::BoltJolts => gp.bolt_jolts,
        BoolId::LootBeams => gp.loot_beams,
        BoolId::ReplyHighlight => gp.reply_highlight,
        BoolId::ReplySigns => gp.reply_signs,
        BoolId::RoundBolts => gp.round_bolts,
        BoolId::TacticalAutoAttack => gp.tactical_auto_attack,
        BoolId::TacticalQuickbars => gp.tactical_quickbars,
        BoolId::TacticalSwapCorners => gp.tactical_swap_corners,
        BoolId::AbilitiesByLevel => gp.abilities_by_level,
        BoolId::AbilityWheel => gp.ability_wheel,
        BoolId::AbilityWheelSlow => gp.ability_wheel_slow,
        BoolId::InvertY => s.kb_profile.invert_y,
        BoolId::ActionRule(rule) => gp.action_rule(*rule),
        BoolId::ActionGroundOnTarget => gp.action_ground_on_target,
        BoolId::ActionShoulderLeft => gp.action_shoulder_left,
        BoolId::ActionDynamicFov => gp.action_dynamic_fov,
        BoolId::ActionFreeOrbitOoc => gp.action_free_orbit_ooc,
        BoolId::FirstPerson => gp.first_person,
        BoolId::ActionDoubleTapDodge => gp.action_double_tap_dodge,
        BoolId::ActionOneSwingPerPress => gp.action_one_swing_per_press,
        BoolId::ActionOneShotPerPress => gp.action_one_shot_per_press,
        BoolId::ActionCrosshairAlways => gp.action_crosshair_always,
        BoolId::ActionDirectionalSwings => gp.action_directional_swings,
        BoolId::ActionBladeSweep => gp.action_blade_sweep,
        BoolId::ActionInteractPrompt => gp.action_interact_prompt,
        BoolId::ActionInteractCovers => gp.action_interact_covers,
        BoolId::ActionMinimalHud => gp.action_minimal_hud,
        BoolId::ActionTopCompass => gp.action_top_compass,
        BoolId::FlytextEnabled => gp.flytext,
        BoolId::SubtitlesAbove => s.subtitle.above,
        BoolId::NameplateShowSelf => gp.nameplate_show_self,
        BoolId::NameplateShowFriendlyNpcs => gp.nameplate_show_friendly_npcs,
        BoolId::NameplateShowEnemyNpcs => gp.nameplate_show_enemy_npcs,
        BoolId::NameplateShowCompanion => gp.nameplate_show_companion,
        BoolId::NameplateAlwaysShow => gp.nameplate_always_show,
        BoolId::NameplateScaleWithDistance => gp.nameplate_scale_with_distance,
        BoolId::NameplateFriendlyHealthBar => gp.nameplate_friendly_health_bar,
        BoolId::NameplateEnemyHealthBar => gp.nameplate_enemy_health_bar,
        BoolId::NameplateHealthOnlyDamaged => gp.nameplate_health_only_damaged,
        BoolId::GodMode => gp.god_mode,
        BoolId::Autoplay => gp.autoplay,
        BoolId::UnlockAllAppearances => gp.unlock_all_appearances,
        BoolId::MenuFocus => gp.gamepad_menus.enabled,
        BoolId::MenuSwapAAndB => gp.gamepad_menus.swap_a_and_b,
        BoolId::MenuHintBar => gp.gamepad_menus.hint_bar,
        BoolId::ConversationHints => gp.gamepad_menus.conversation_hints,
        BoolId::Custom(key) => matches!(
            s.custom_values.get(key),
            Some(OptionControlKind::Bool {
                current_val: true,
                ..
            })
        ),
    }
}

fn toggle_bool(s: &mut PreferencesSnapshot, id: &BoolId) {
    let next = !get_bool(s, id);
    let mut preset_owned = false;
    match id {
        BoolId::Vsync => s.display.set_vsync_mode(if next {
            viewer::display::VsyncMode::On
        } else {
            viewer::display::VsyncMode::Off
        }),
        BoolId::Bloom => {
            s.gameplay.graphics.bloom = next;
            preset_owned = true;
        }
        BoolId::GroundClutter => {
            s.gameplay.graphics.ground_clutter = next;
            preset_owned = true;
        }
        BoolId::SaberMarks => s.gameplay.graphics.saber_marks = next,
        BoolId::BlasterMarks => s.gameplay.graphics.blaster_marks = next,
        BoolId::SaberSmear => s.gameplay.graphics.saber_smear = next,
        BoolId::RoundSabers => s.gameplay.graphics.round_sabers = next,
        BoolId::HideOpenPhaseWalls => {
            s.gameplay.graphics.hide_open_phase_walls = next;
        }
        BoolId::Dismemberment => s.gameplay.graphics.dismemberment = next,
        BoolId::Decapitation => s.gameplay.graphics.decapitation = next,
        BoolId::AnimatedDeaths => s.gameplay.graphics.animated_deaths = next,
        BoolId::AmbientOcclusion => {
            s.gameplay.graphics.ambient_occlusion = next;
            preset_owned = true;
        }
        BoolId::SmoothShadows => s.gameplay.graphics.smooth_shadows = next,
        BoolId::DynamicResolution => s.gameplay.graphics.dynamic_resolution = next,
        BoolId::MinspecShaders => {
            s.gameplay.graphics.minspec_shaders = next;
            preset_owned = true;
        }
        BoolId::ClothPhysics => s.gameplay.cloth_physics = next,
        BoolId::NpcCloth => s.gameplay.graphics.npc_cloth_simulation = next,
        BoolId::ConversationCloth => {
            s.gameplay.graphics.conversation_cloth_simulation = next;
        }
        BoolId::ConversationDepthOfField => {
            s.gameplay.graphics.conversation_depth_of_field = next;
        }
        BoolId::BendingGrass => s.gameplay.graphics.bending_grass = next,
        BoolId::CuttableGrass => s.gameplay.graphics.cuttable_grass = next,
        BoolId::ShorelineFoam => s.gameplay.graphics.shoreline_foam = next,
        BoolId::MoreEffectLights => s.gameplay.graphics.more_effect_lights = next,
        BoolId::BoltLights => s.gameplay.graphics.bolt_lights = next,
        BoolId::ShowPerfOverlay => s.gameplay.graphics.show_perf_overlay = next,
        BoolId::SmartCamera => s.gameplay.smart_camera = next,
        // It starts where the windows are now.
        BoolId::OwnMenuScale => {
            s.gameplay.menu_scale = if next {
                opts::menu_scale(s.hud_scale * 100.0)
            } else {
                0
            };
        }
        BoolId::WindowSizeBars => s.gameplay.window_size_bars = next,
        BoolId::AutoFaceTarget => s.gameplay.auto_face_target = next,
        BoolId::AutoTargetClosest => s.gameplay.auto_target_closest = next,
        BoolId::RandomFlurry => s.gameplay.random_flurry = next,
        BoolId::BoltJolts => s.gameplay.bolt_jolts = next,
        BoolId::LootBeams => s.gameplay.loot_beams = next,
        BoolId::ReplyHighlight => s.gameplay.reply_highlight = next,
        BoolId::ReplySigns => s.gameplay.reply_signs = next,
        BoolId::RoundBolts => s.gameplay.round_bolts = next,
        BoolId::TacticalAutoAttack => s.gameplay.tactical_auto_attack = next,
        BoolId::TacticalQuickbars => s.gameplay.tactical_quickbars = next,
        BoolId::TacticalSwapCorners => s.gameplay.tactical_swap_corners = next,
        BoolId::AbilitiesByLevel => s.gameplay.abilities_by_level = next,
        BoolId::AbilityWheel => {
            s.gameplay.ability_wheel = next;
            if next {
                s.kb_profile.add_wheel_key();
                s.pad_profile.add_wheel_key();
            }
        }
        BoolId::AbilityWheelSlow => s.gameplay.ability_wheel_slow = next,
        BoolId::InvertY => {
            s.kb_profile.invert_y = next;
            s.pad_profile.invert_y = next;
        }
        BoolId::ActionRule(rule) => s.gameplay.set_action_rule(*rule, next),
        BoolId::ActionGroundOnTarget => s.gameplay.action_ground_on_target = next,
        BoolId::ActionShoulderLeft => s.gameplay.action_shoulder_left = next,
        BoolId::ActionDynamicFov => s.gameplay.action_dynamic_fov = next,
        BoolId::ActionFreeOrbitOoc => s.gameplay.action_free_orbit_ooc = next,
        BoolId::FirstPerson => s.gameplay.first_person = next,
        BoolId::ActionDoubleTapDodge => s.gameplay.action_double_tap_dodge = next,
        BoolId::ActionOneSwingPerPress => s.gameplay.action_one_swing_per_press = next,
        BoolId::ActionOneShotPerPress => s.gameplay.action_one_shot_per_press = next,
        BoolId::ActionCrosshairAlways => s.gameplay.action_crosshair_always = next,
        BoolId::ActionDirectionalSwings => s.gameplay.action_directional_swings = next,
        BoolId::ActionBladeSweep => s.gameplay.action_blade_sweep = next,
        BoolId::ActionInteractPrompt => s.gameplay.action_interact_prompt = next,
        BoolId::ActionInteractCovers => s.gameplay.action_interact_covers = next,
        BoolId::ActionMinimalHud => s.gameplay.action_minimal_hud = next,
        BoolId::ActionTopCompass => s.gameplay.action_top_compass = next,
        BoolId::FlytextEnabled => s.gameplay.flytext = next,
        BoolId::SubtitlesAbove => s.subtitle.above = next,
        BoolId::NameplateShowSelf => s.gameplay.nameplate_show_self = next,
        BoolId::NameplateShowFriendlyNpcs => s.gameplay.nameplate_show_friendly_npcs = next,
        BoolId::NameplateShowEnemyNpcs => s.gameplay.nameplate_show_enemy_npcs = next,
        BoolId::NameplateShowCompanion => s.gameplay.nameplate_show_companion = next,
        BoolId::NameplateAlwaysShow => s.gameplay.nameplate_always_show = next,
        BoolId::NameplateScaleWithDistance => s.gameplay.nameplate_scale_with_distance = next,
        BoolId::NameplateFriendlyHealthBar => s.gameplay.nameplate_friendly_health_bar = next,
        BoolId::NameplateEnemyHealthBar => s.gameplay.nameplate_enemy_health_bar = next,
        BoolId::NameplateHealthOnlyDamaged => s.gameplay.nameplate_health_only_damaged = next,
        BoolId::GodMode => s.gameplay.god_mode = next,
        BoolId::Autoplay => s.gameplay.autoplay = next,
        BoolId::UnlockAllAppearances => s.gameplay.unlock_all_appearances = next,
        BoolId::MenuFocus => s.gameplay.gamepad_menus.enabled = next,
        BoolId::MenuSwapAAndB => s.gameplay.gamepad_menus.swap_a_and_b = next,
        BoolId::MenuHintBar => s.gameplay.gamepad_menus.hint_bar = next,
        BoolId::ConversationHints => s.gameplay.gamepad_menus.conversation_hints = next,
        BoolId::Custom(key) => {
            if let Some(OptionControlKind::Bool { current_val, .. }) = s.custom_values.get_mut(key)
            {
                *current_val = next;
            }
            if let Some(kind) = s.custom_values.get(key) {
                dispatch_custom_option_change(true, key, kind);
            }
        }
    }
    if preset_owned {
        s.gameplay.graphics_customised();
    }
}

pub(super) fn slider_spec(s: &PreferencesSnapshot, id: &SliderId) -> (f32, f32, f32) {
    match id {
        SliderId::FrameLimit => (0.0, 240.0, 5.0),
        SliderId::Gamma => (opts::GAMMA_MIN, opts::GAMMA_MAX, 0.05),
        SliderId::UpscaleSharpness => (0.0, 1.0, 0.05),
        SliderId::DynamicResolutionFps => (
            0.0,
            opts::DYNAMIC_RESOLUTION_FPS_MAX as f32,
            opts::DYNAMIC_RESOLUTION_FPS_STEP as f32,
        ),
        SliderId::ShadowCascades => (1.0, opts::MAX_SHADOW_CASCADES as f32, 1.0),
        SliderId::ShadowDistance => (
            opts::SHADOW_DISTANCE_MIN as f32,
            opts::SHADOW_DISTANCE_MAX as f32,
            10.0,
        ),
        SliderId::GrassDistance => (
            opts::GRASS_DISTANCE_MIN as f32,
            opts::GRASS_DISTANCE_MAX as f32,
            5.0,
        ),
        SliderId::DismembermentRate => (
            opts::DISMEMBERMENT_RATE_MIN as f32,
            opts::DISMEMBERMENT_RATE_MAX as f32,
            1.0,
        ),
        SliderId::WeaponDamage
        | SliderId::PowerDamage
        | SliderId::EnemyDamage
        | SliderId::CompanionDamage => (
            opts::DAMAGE_SHARE_MIN as f32,
            opts::DAMAGE_SHARE_MAX as f32,
            opts::DAMAGE_SHARE_STEP as f32,
        ),
        SliderId::AbilityQueueMs => (0.0, 1000.0, 250.0),
        SliderId::MouseSpeed => (0.1, 5.0, 0.1),
        SliderId::StickSpeed => (0.5, 8.0, 0.1),
        SliderId::DeadZone => (0.0, 0.5, 0.02),
        SliderId::ActionShoulderOffset => (0.0, 1.0, 0.05),
        SliderId::ActionVerticalOffset | SliderId::CameraVerticalOffset => (-0.5, 0.5, 0.05),
        SliderId::CameraSideOffset => (-1.0, 1.0, 0.05),
        SliderId::FirstPersonFov => (opts::FIRST_PERSON_FOV.0, opts::FIRST_PERSON_FOV.1, 5.0),
        SliderId::FirstPersonBob => (opts::FIRST_PERSON_BOB.0, opts::FIRST_PERSON_BOB.1, 0.1),
        SliderId::ActionReticleOpacity => (0.1, 1.0, 0.05),
        SliderId::HudScale => (0.5, 1.5, 0.05),
        SliderId::MenuScale => (
            opts::MENU_SCALE_MIN as f32 / 100.0,
            opts::MENU_SCALE_MAX as f32 / 100.0,
            0.05,
        ),
        SliderId::FlytextScale => (0.5, 2.0, 0.05),
        SliderId::SubtitleScale => (0.8, 1.6, 0.05),
        SliderId::SubtitleBackground => (0.0, 0.8, 0.05),
        SliderId::FxLimit => (5.0, 50.0, 1.0),
        SliderId::MenuRepeatDelay => (opts::MENU_REPEAT_DELAY.0, opts::MENU_REPEAT_DELAY.1, 0.05),
        SliderId::ButtonHoldTime => (opts::BUTTON_HOLD_TIME.0, opts::BUTTON_HOLD_TIME.1, 0.01),
        SliderId::MenuRepeatSpeed => (opts::MENU_REPEAT_SPEED.0, opts::MENU_REPEAT_SPEED.1, 1.0),
        SliderId::MenuPointerSpeed => (opts::MENU_POINTER_SPEED.0, opts::MENU_POINTER_SPEED.1, 0.1),
        SliderId::Custom(key) => {
            if let Some(OptionControlKind::Float {
                min_val,
                max_val,
                step,
                ..
            }) = s.custom_values.get(key)
            {
                (*min_val as f32, *max_val as f32, (*step as f32).max(0.01))
            } else {
                (0.0, 1.0, 0.1)
            }
        }
    }
}

pub(super) fn get_slider(s: &PreferencesSnapshot, id: &SliderId) -> f32 {
    let gp = &s.gameplay;
    let gr = &gp.graphics;
    match id {
        SliderId::FrameLimit => s.display.frame_limit.unwrap_or(0) as f32,
        SliderId::Gamma => gr.gamma(),
        SliderId::UpscaleSharpness => gr.upscale_sharpness(),
        SliderId::DynamicResolutionFps => gr.dynamic_resolution_fps().unwrap_or(0) as f32,
        SliderId::ShadowCascades => gr.shadow_cascades() as f32,
        SliderId::ShadowDistance => gp.shadow_distance as f32,
        SliderId::GrassDistance => gr.grass_distance() as f32,
        SliderId::DismembermentRate => gr.dismemberment_rate() as f32,
        SliderId::WeaponDamage => gp.weapon_damage as f32,
        SliderId::PowerDamage => gp.power_damage as f32,
        SliderId::EnemyDamage => gp.enemy_damage as f32,
        SliderId::CompanionDamage => gp.companion_damage as f32,
        SliderId::AbilityQueueMs => gp.ability_queue_ms as f32,
        SliderId::MouseSpeed => s.kb_profile.mouse_speed,
        SliderId::StickSpeed => s.pad_profile.look_speed,
        SliderId::DeadZone => s.pad_profile.dead_zone,
        SliderId::ActionShoulderOffset => gp.action_shoulder_offset,
        SliderId::ActionVerticalOffset => gp.action_vertical_offset,
        SliderId::CameraSideOffset => gp.camera_side_offset,
        SliderId::CameraVerticalOffset => gp.camera_vertical_offset,
        SliderId::FirstPersonFov => gp.first_person_fov,
        SliderId::FirstPersonBob => gp.first_person_bob,
        SliderId::ActionReticleOpacity => gp.action_reticle_opacity,
        SliderId::HudScale => s.hud_scale,
        SliderId::MenuScale if gp.menu_scale == 0 => s.hud_scale,
        SliderId::MenuScale => gp.menu_scale as f32 / 100.0,
        SliderId::FlytextScale => s.gameplay.flytext_scale,
        SliderId::SubtitleScale => s.subtitle.scale,
        SliderId::SubtitleBackground => s.subtitle.background,
        SliderId::FxLimit => gp.fx_limit as f32,
        SliderId::MenuRepeatDelay => gp.gamepad_menus.repeat_delay,
        SliderId::ButtonHoldTime => gp.gamepad_menus.hold_time,
        SliderId::MenuRepeatSpeed => gp.gamepad_menus.repeat_speed,
        SliderId::MenuPointerSpeed => gp.gamepad_menus.free_pointer_speed,
        SliderId::Custom(key) => match s.custom_values.get(key) {
            Some(OptionControlKind::Float { current_val, .. }) => *current_val as f32,
            _ => 0.0,
        },
    }
}

pub(super) fn format_slider(id: &SliderId, val: f32) -> String {
    match id {
        SliderId::FrameLimit => {
            let v = val.round() as u32;
            if v == 0 {
                "Unlimited".to_string()
            } else {
                format!("{v} FPS")
            }
        }
        SliderId::DynamicResolutionFps => {
            let v = val.round() as u32;
            if v == 0 {
                "Auto".to_string()
            } else {
                format!("{v} FPS")
            }
        }
        SliderId::ShadowCascades => format!("{}", val.round() as usize),
        SliderId::ShadowDistance | SliderId::GrassDistance => format!("{} m", val.round() as u32),
        SliderId::DismembermentRate
        | SliderId::WeaponDamage
        | SliderId::PowerDamage
        | SliderId::EnemyDamage
        | SliderId::CompanionDamage => format!("{}%", val.round() as u32),
        SliderId::AbilityQueueMs => format!("{} ms", val.round() as u32),
        SliderId::ActionShoulderOffset
        | SliderId::ActionVerticalOffset
        | SliderId::CameraSideOffset
        | SliderId::CameraVerticalOffset => format!("{val:.2} m"),
        SliderId::FirstPersonFov => format!("{} degrees", val.round() as i32),
        SliderId::FirstPersonBob => format!("{}%", (val * 100.0).round() as i32),
        SliderId::ActionReticleOpacity
        | SliderId::HudScale
        | SliderId::MenuScale
        | SliderId::FlytextScale
        | SliderId::MenuPointerSpeed
        | SliderId::UpscaleSharpness => {
            format!("{}%", (val * 100.0).round() as i32)
        }
        SliderId::SubtitleBackground => format!("{}%", (val * 100.0).round() as i32),
        SliderId::FxLimit => format!("{}", val.round() as i32),
        SliderId::MenuRepeatDelay => format!("{val:.2} seconds"),
        SliderId::ButtonHoldTime => format!("{} ms", (val * 1000.0).round() as i32),
        SliderId::MenuRepeatSpeed => format!("{} per second", val.round() as i32),
        _ => format!("{val:.2}"),
    }
}

fn set_slider(s: &mut PreferencesSnapshot, id: &SliderId, val: f32) {
    let (min, max, _) = slider_spec(s, id);
    let v = val.clamp(min, max);
    let mut preset_owned = false;
    match id {
        SliderId::FrameLimit => {
            let n = (v.round() as u32).min(240);
            s.display.frame_limit = (n > 0).then_some(n);
        }
        SliderId::Gamma => s.gameplay.graphics.gamma = v,
        SliderId::UpscaleSharpness => s.gameplay.graphics.upscale_sharpness = v,
        SliderId::DynamicResolutionFps => {
            s.gameplay.graphics.dynamic_resolution_fps = opts::snap_dynamic_resolution_fps(v);
        }
        SliderId::ShadowCascades => {
            s.gameplay.graphics.shadow_cascades =
                (v.round() as usize).clamp(1, opts::MAX_SHADOW_CASCADES);
            preset_owned = true;
        }
        SliderId::ShadowDistance => {
            s.gameplay.shadow_distance =
                (v.round() as u32).clamp(opts::SHADOW_DISTANCE_MIN, opts::SHADOW_DISTANCE_MAX);
            preset_owned = true;
        }
        SliderId::GrassDistance => {
            s.gameplay.graphics.grass_distance =
                (v.round() as u32).clamp(opts::GRASS_DISTANCE_MIN, opts::GRASS_DISTANCE_MAX);
            preset_owned = true;
        }
        SliderId::DismembermentRate => {
            s.gameplay.graphics.dismemberment_rate = (v.round() as u32)
                .clamp(opts::DISMEMBERMENT_RATE_MIN, opts::DISMEMBERMENT_RATE_MAX);
        }
        SliderId::WeaponDamage => s.gameplay.weapon_damage = opts::damage_share(v),
        SliderId::PowerDamage => s.gameplay.power_damage = opts::damage_share(v),
        SliderId::EnemyDamage => s.gameplay.enemy_damage = opts::damage_share(v),
        SliderId::CompanionDamage => s.gameplay.companion_damage = opts::damage_share(v),
        SliderId::AbilityQueueMs => {
            s.gameplay.ability_queue_ms = (((v.round() as u32) + 125) / 250 * 250).min(1000);
        }
        SliderId::MouseSpeed => s.kb_profile.mouse_speed = (v * 10.0).round() / 10.0,
        SliderId::StickSpeed => s.pad_profile.look_speed = (v * 10.0).round() / 10.0,
        SliderId::DeadZone => s.pad_profile.dead_zone = (v * 100.0).round() / 100.0,
        SliderId::ActionShoulderOffset => {
            s.gameplay.action_shoulder_offset = (v * 100.0).round() / 100.0;
        }
        SliderId::ActionVerticalOffset => {
            s.gameplay.action_vertical_offset = (v * 100.0).round() / 100.0;
        }
        SliderId::CameraSideOffset => {
            s.gameplay.camera_side_offset = (v * 100.0).round() / 100.0;
        }
        SliderId::CameraVerticalOffset => {
            s.gameplay.camera_vertical_offset = (v * 100.0).round() / 100.0;
        }
        SliderId::FirstPersonFov => s.gameplay.first_person_fov = opts::first_person_fov(v),
        SliderId::FirstPersonBob => {
            s.gameplay.first_person_bob = opts::menu_number(v, opts::FIRST_PERSON_BOB);
        }
        SliderId::ActionReticleOpacity => {
            s.gameplay.action_reticle_opacity = (v * 100.0).round() / 100.0;
        }
        SliderId::HudScale => s.hud_scale = (v * 100.0).round() / 100.0,
        SliderId::MenuScale => s.gameplay.menu_scale = opts::menu_scale(v * 100.0),
        SliderId::FlytextScale => s.gameplay.flytext_scale = (v * 100.0).round() / 100.0,
        SliderId::SubtitleScale => s.subtitle.scale = (v * 100.0).round() / 100.0,
        SliderId::SubtitleBackground => s.subtitle.background = (v * 100.0).round() / 100.0,
        SliderId::FxLimit => s.gameplay.fx_limit = (v.round() as i32).clamp(5, 50),
        SliderId::MenuRepeatDelay => {
            s.gameplay.gamepad_menus.repeat_delay = opts::menu_number(v, opts::MENU_REPEAT_DELAY);
        }
        SliderId::ButtonHoldTime => {
            s.gameplay.gamepad_menus.hold_time = opts::menu_number(v, opts::BUTTON_HOLD_TIME);
        }
        SliderId::MenuRepeatSpeed => {
            s.gameplay.gamepad_menus.repeat_speed =
                opts::menu_number(v.round(), opts::MENU_REPEAT_SPEED);
        }
        SliderId::MenuPointerSpeed => {
            s.gameplay.gamepad_menus.free_pointer_speed =
                opts::menu_number(v, opts::MENU_POINTER_SPEED);
        }
        SliderId::Custom(key) => {
            if let Some(OptionControlKind::Float { current_val, .. }) = s.custom_values.get_mut(key)
            {
                *current_val = f64::from(v);
            }
            if let Some(kind) = s.custom_values.get(key) {
                dispatch_custom_option_change(true, key, kind);
            }
        }
    }
    if preset_owned {
        s.gameplay.graphics_customised();
    }
}

fn step_slider(s: &mut PreferencesSnapshot, id: &SliderId, dir: f32) {
    let (_, _, step) = slider_spec(s, id);
    let cur = get_slider(s, id);
    let lowest = opts::DYNAMIC_RESOLUTION_FPS_MIN as f32;
    let next = match id {
        // One step joins Auto (0) and 20, because no value lies between them.
        SliderId::DynamicResolutionFps if dir > 0.0 && cur < lowest => lowest,
        SliderId::DynamicResolutionFps if dir < 0.0 && cur <= lowest => 0.0,
        _ => cur + step * dir,
    };
    set_slider(s, id, next);
}

/// What a combat style can have instead of an interface layout of its own.
fn style_defaults(style: opts::CombatStyle) -> Vec<String> {
    if style == opts::CombatStyle::Tactical {
        super::tactical_layout::TACTICAL_DEFAULTS
            .map(String::from)
            .into()
    } else {
        vec!["Same as HUD Layout Profile".to_string()]
    }
}

/// Whether the tactical style shows one of its default presets. One also stands
/// in for a layout that is missing.
fn has_tactical_default(s: &PreferencesSnapshot) -> bool {
    s.hud_style_profiles
        .get(&opts::CombatStyle::Tactical.key())
        .is_none_or(|name| !s.hud_profiles.iter().any(|n| n.eq_ignore_ascii_case(name)))
}

pub(super) fn dropdown_options(
    s: &PreferencesSnapshot,
    id: &DropdownId,
    window_size: Option<UVec2>,
) -> (usize, Vec<String>) {
    let gp = &s.gameplay;
    let gr = &gp.graphics;
    match id {
        DropdownId::WindowMode => {
            let items = vec![
                "Windowed".to_string(),
                "Fullscreen (Windowed)".to_string(),
                "Fullscreen".to_string(),
            ];
            let cur_name = window_mode_name(s.display.mode);
            let idx = items.iter().position(|x| x == cur_name).unwrap_or(0);
            (idx, items)
        }
        DropdownId::Resolution => {
            let choices = if s.available_resolutions.is_empty() {
                build_resolution_choices(s.display.size)
            } else {
                s.available_resolutions.clone()
            };
            let cur = s
                .display
                .size
                .or(window_size)
                .map(|sz| format!("{}x{}", sz.x, sz.y))
                .unwrap_or_else(|| "1920x1080".to_string());
            let idx = choices.iter().position(|x| *x == cur).unwrap_or(0);
            (idx, choices)
        }
        DropdownId::VsyncMode => {
            let idx = match s.display.vsync_mode() {
                viewer::display::VsyncMode::Off => 0,
                viewer::display::VsyncMode::Mailbox => 1,
                viewer::display::VsyncMode::On => 2,
            };
            (
                idx,
                vec!["Off".to_string(), "Mailbox".to_string(), "On".to_string()],
            )
        }
        DropdownId::GraphicsPreset => (
            gr.preset.min(opts::GRAPHICS_PRESETS.len() - 1),
            opts::GRAPHICS_PRESETS
                .iter()
                .map(|x| (*x).to_string())
                .collect(),
        ),
        DropdownId::AntiAliasing => (
            gr.anti_aliasing.min(opts::ANTI_ALIASING.len() - 1),
            opts::ANTI_ALIASING
                .iter()
                .map(|x| (*x).to_string())
                .collect(),
        ),
        DropdownId::Upscaler => (
            gr.upscaler.min(opts::UPSCALERS.len() - 1),
            opts::UPSCALERS
                .iter()
                .map(|x| {
                    if *x == "DLSS" && !s.dlss_available {
                        "DLSS (Unavailable)".to_string()
                    } else {
                        (*x).to_string()
                    }
                })
                .collect(),
        ),
        DropdownId::UpscaleQuality => (
            gr.upscale_quality.min(opts::UPSCALE_QUALITY.len() - 1),
            opts::UPSCALE_QUALITY
                .iter()
                .map(|(n, _)| (*n).to_string())
                .collect(),
        ),
        DropdownId::Anisotropy => (
            gr.anisotropy.min(opts::ANISOTROPY.len() - 1),
            opts::ANISOTROPY
                .iter()
                .map(|(n, _)| (*n).to_string())
                .collect(),
        ),
        DropdownId::Colorblind => (
            gr.colorblind.min(opts::COLORBLIND.len() - 1),
            opts::COLORBLIND.iter().map(|x| (*x).to_string()).collect(),
        ),
        DropdownId::ShadowQuality => {
            let items = vec![
                "Off".to_string(),
                "Low".to_string(),
                "Medium".to_string(),
                "High".to_string(),
            ];
            let idx = if !gr.shadows {
                0
            } else {
                (gp.shadow_quality + 1).min(3)
            };
            (idx, items)
        }
        DropdownId::ShadowMapSize => {
            let items: Vec<String> = opts::SHADOW_MAP_SIZES
                .iter()
                .map(|sz| format!("{sz}px"))
                .collect();
            let cur = gr.shadow_map_size();
            let idx = opts::SHADOW_MAP_SIZES
                .iter()
                .position(|&sz| sz == cur)
                .unwrap_or(1);
            (idx, items)
        }
        DropdownId::ViewDistance => (
            gr.view_distance.min(opts::VIEW_DISTANCE.len() - 1),
            opts::VIEW_DISTANCE
                .iter()
                .map(|(n, _)| (*n).to_string())
                .collect(),
        ),
        DropdownId::PropDetail => (
            gp.prop_detail.min(opts::PROP_DETAIL.len() - 1),
            opts::PROP_DETAIL
                .iter()
                .map(|(_, n, _)| (*n).to_string())
                .collect(),
        ),
        DropdownId::GrassQuality => (
            gr.grass_quality.min(opts::GRASS_QUALITY.len() - 1),
            opts::GRASS_QUALITY
                .iter()
                .map(|(n, _)| (*n).to_string())
                .collect(),
        ),
        DropdownId::SkinNormalStrength => (
            s.subtitle
                .skin_normal_strength
                .min(opts::SKIN_NORMAL_STRENGTH.len() - 1),
            opts::SKIN_NORMAL_STRENGTH
                .iter()
                .map(|(n, _)| (*n).to_string())
                .collect(),
        ),
        DropdownId::CombatStyle => (
            opts::CombatStyle::ALL
                .iter()
                .position(|c| *c == s.style)
                .unwrap_or(0),
            opts::CombatStyle::ALL
                .iter()
                .map(|c| c.name().to_string())
                .collect(),
        ),
        DropdownId::Difficulty => {
            let now = gp.difficulty();
            (
                opts::Difficulty::ALL
                    .iter()
                    .position(|d| *d == now)
                    .unwrap_or(0),
                opts::Difficulty::ALL
                    .iter()
                    .map(|d| d.name().to_string())
                    .collect(),
            )
        }
        DropdownId::ActionPreset => {
            let now = gp.action_preset();
            (
                ACTION_PRESETS.iter().position(|p| *p == now).unwrap_or(0),
                ACTION_PRESETS
                    .iter()
                    .map(|p| p.name().to_string())
                    .collect(),
            )
        }
        DropdownId::QuickCastGround => {
            let items = vec!["Off".to_string(), "Automatic".to_string(), "On".to_string()];
            let idx = match gp.quick_cast_ground {
                opts::QuickCastGround::Off => 0,
                opts::QuickCastGround::Automatic => 1,
                opts::QuickCastGround::On => 2,
            };
            (idx, items)
        }
        DropdownId::ActionBarStyle => {
            let items = vec![
                "Full SWTOR Bars".to_string(),
                "ESO Dual 5+1 Bars".to_string(),
            ];
            let idx = match gp.action_bar_style {
                opts::ActionBarStyle::FullSwtor => 0,
                opts::ActionBarStyle::EsoDual5Plus1 => 1,
            };
            (idx, items)
        }
        DropdownId::HudProfile => {
            let items = if s.hud_profiles.is_empty() {
                vec!["Default".to_string()]
            } else {
                s.hud_profiles.clone()
            };
            (s.hud_profile.min(items.len() - 1), items)
        }
        DropdownId::StyleProfile(style) => {
            let mut items = style_defaults(*style);
            let defaults = items.len();
            items.extend(s.hud_profiles.iter().cloned());
            let at = match s.hud_style_profiles.get(&style.key()) {
                // The tactical style has two, and the other styles one.
                None => usize::from(gp.tactical_swap_corners).min(defaults - 1),
                Some(name) => {
                    let named = |n: &String| n.eq_ignore_ascii_case(name);
                    let at = s.hud_profiles.iter().position(named);
                    at.map_or_else(
                        || {
                            items.push(format!("{name} (missing)"));
                            items.len() - 1
                        },
                        |at| at + defaults,
                    )
                }
            };
            (at, items)
        }
        DropdownId::SpeakerColour => (
            s.subtitle.speaker.min(opts::SPEAKER_COLOURS.len() - 1),
            opts::SPEAKER_COLOURS
                .iter()
                .map(|(n, _)| {
                    let mut chars = n.chars();
                    match chars.next() {
                        Some(first) => first.to_ascii_uppercase().to_string() + chars.as_str(),
                        None => String::new(),
                    }
                })
                .collect(),
        ),
        DropdownId::Loadout => {
            let items: Vec<String> = opts::loadouts()
                .iter()
                .map(|(_, n)| (*n).to_string())
                .collect();
            (gp.loadout.min(items.len().saturating_sub(1)), items)
        }
        DropdownId::Discipline => {
            let items: Vec<String> = opts::disciplines_for(gp.loadout)
                .iter()
                .map(|d| format!("{} ({})", d.name, d.advanced_name))
                .collect();
            (gp.discipline.min(items.len().saturating_sub(1)), items)
        }
        DropdownId::PlayerModel => {
            let items = if s.player_models.is_empty() {
                vec!["Default".to_string()]
            } else {
                s.player_models.clone()
            };
            (s.player_model.min(items.len() - 1), items)
        }
        DropdownId::SimPop => (
            gp.sim_pop.min(opts::SIM_POP.len() - 1),
            opts::SIM_POP
                .iter()
                .map(|(_, n)| (*n).to_string())
                .collect(),
        ),
        DropdownId::FxQuality => {
            let items = vec![
                "Unlimited".to_string(),
                "Very Low".to_string(),
                "Low".to_string(),
                "High".to_string(),
                "Very High".to_string(),
            ];
            (gp.fx_quality.min(4), items)
        }
        DropdownId::MenuSymbols => {
            let now = gp.gamepad_menus.symbols;
            let all = opts::PadSymbols::ALL;
            (
                all.iter().position(|s| *s == now).unwrap_or(0),
                all.iter().map(|s| s.name().to_string()).collect(),
            )
        }
        DropdownId::MenuWindowRing => {
            let now = gp.gamepad_menus.window_ring;
            let all = opts::WindowRingStyle::ALL;
            (
                all.iter().position(|s| *s == now).unwrap_or(0),
                all.iter().map(|s| s.name().to_string()).collect(),
            )
        }
        DropdownId::Custom(key) => {
            if let Some(OptionControlKind::Enum {
                current_val, items, ..
            }) = s.custom_values.get(key)
            {
                let idx = items.iter().position(|x| x == current_val).unwrap_or(0);
                (idx, items.clone())
            } else {
                (0, vec!["Default".to_string()])
            }
        }
    }
}

fn select_dropdown(
    s: &mut PreferencesSnapshot,
    id: &DropdownId,
    idx: usize,
    window_size: Option<UVec2>,
) {
    let (_, items) = dropdown_options(s, id, window_size);
    let mut preset_owned = false;
    match id {
        DropdownId::WindowMode => {
            if let Some(name) = items.get(idx)
                && let Some(mode) = window_mode_from_name(name)
            {
                s.display.mode = mode;
            }
        }
        DropdownId::Resolution => {
            if let Some(label) = items.get(idx)
                && let Some(size) = viewer::display::size_named(label)
            {
                s.display.size = Some(size);
            }
        }
        DropdownId::VsyncMode => {
            let mode = match idx {
                0 => viewer::display::VsyncMode::Off,
                1 => viewer::display::VsyncMode::Mailbox,
                _ => viewer::display::VsyncMode::On,
            };
            s.display.set_vsync_mode(mode);
        }
        DropdownId::GraphicsPreset => {
            s.gameplay.apply_graphics_preset(idx);
        }
        DropdownId::AntiAliasing => {
            s.gameplay.graphics.anti_aliasing = idx.min(opts::ANTI_ALIASING.len() - 1);
            preset_owned = true;
        }
        DropdownId::Upscaler => {
            let chosen = idx.min(opts::UPSCALERS.len() - 1);
            if opts::UPSCALERS.get(chosen) == Some(&"DLSS") && !s.dlss_available {
                return;
            }
            s.gameplay.graphics.upscaler = chosen;
        }
        DropdownId::UpscaleQuality => {
            s.gameplay.graphics.upscale_quality = idx.min(opts::UPSCALE_QUALITY.len() - 1);
        }
        DropdownId::Anisotropy => {
            s.gameplay.graphics.anisotropy = idx.min(opts::ANISOTROPY.len() - 1);
            preset_owned = true;
        }
        DropdownId::Colorblind => {
            s.gameplay.graphics.colorblind = idx.min(opts::COLORBLIND.len() - 1);
        }
        DropdownId::ShadowQuality => {
            if idx == 0 {
                s.gameplay.graphics.shadows = false;
            } else {
                s.gameplay.graphics.shadows = true;
                if idx - 1 != s.gameplay.shadow_quality {
                    s.gameplay.set_shadow_quality(idx - 1);
                }
            }
            preset_owned = true;
        }
        DropdownId::ShadowMapSize => {
            if let Some(&sz) = opts::SHADOW_MAP_SIZES.get(idx) {
                s.gameplay.graphics.shadow_map_size = sz;
                preset_owned = true;
            }
        }
        DropdownId::ViewDistance => {
            s.gameplay.graphics.view_distance = idx.min(opts::VIEW_DISTANCE.len() - 1);
            preset_owned = true;
        }
        DropdownId::PropDetail => {
            s.gameplay.prop_detail = idx.min(opts::PROP_DETAIL.len() - 1);
            preset_owned = true;
        }
        DropdownId::GrassQuality => {
            s.gameplay.graphics.grass_quality = idx.min(opts::GRASS_QUALITY.len() - 1);
            preset_owned = true;
        }
        DropdownId::SkinNormalStrength => {
            s.subtitle.skin_normal_strength = idx.min(opts::SKIN_NORMAL_STRENGTH.len() - 1);
        }
        DropdownId::CombatStyle => {
            s.style = opts::CombatStyle::ALL.get(idx).copied().unwrap_or_default();
        }
        // Custom is what the list shows for any other choice of rules. Picking
        // it changes none of them.
        DropdownId::Difficulty => {
            if let Some(difficulty) = opts::Difficulty::ALL.get(idx) {
                s.gameplay.set_difficulty(*difficulty);
            }
        }
        DropdownId::ActionPreset => {
            if let Some(preset) = ACTION_PRESETS.get(idx) {
                s.gameplay.set_action_preset(*preset);
            }
        }
        DropdownId::QuickCastGround => {
            s.gameplay.quick_cast_ground = match idx {
                1 => opts::QuickCastGround::Automatic,
                2 => opts::QuickCastGround::On,
                _ => opts::QuickCastGround::Off,
            };
        }
        DropdownId::ActionBarStyle => {
            s.gameplay.action_bar_style = if idx == 1 {
                opts::ActionBarStyle::EsoDual5Plus1
            } else {
                opts::ActionBarStyle::FullSwtor
            };
        }
        DropdownId::HudProfile => {
            s.hud_profile = idx.min(s.hud_profiles.len().saturating_sub(1));
        }
        DropdownId::StyleProfile(style) => {
            let defaults = style_defaults(*style).len();
            if idx < defaults {
                s.hud_style_profiles.remove(&style.key());
                if *style == opts::CombatStyle::Tactical {
                    s.gameplay.tactical_swap_corners = idx == 1;
                }
            } else if let Some(name) = s.hud_profiles.get(idx - defaults) {
                s.hud_style_profiles.insert(style.key(), name.clone());
            }
        }
        DropdownId::SpeakerColour => {
            s.subtitle.speaker = idx.min(opts::SPEAKER_COLOURS.len() - 1);
        }
        DropdownId::Loadout => {
            let max = opts::loadouts().len().saturating_sub(1);
            s.gameplay.loadout = idx.min(max);
            s.gameplay.discipline = 0;
        }
        DropdownId::Discipline => {
            let max = opts::disciplines_for(s.gameplay.loadout)
                .len()
                .saturating_sub(1);
            s.gameplay.discipline = idx.min(max);
        }
        DropdownId::PlayerModel => {
            s.player_model = idx.min(s.player_models.len().saturating_sub(1));
        }
        DropdownId::SimPop => {
            s.gameplay.sim_pop = idx.min(opts::SIM_POP.len() - 1);
        }
        DropdownId::FxQuality => {
            s.gameplay.fx_quality = idx.min(4);
        }
        DropdownId::MenuSymbols => {
            if let Some(symbols) = opts::PadSymbols::ALL.get(idx) {
                s.gameplay.gamepad_menus.symbols = *symbols;
            }
        }
        DropdownId::MenuWindowRing => {
            if let Some(style) = opts::WindowRingStyle::ALL.get(idx) {
                s.gameplay.gamepad_menus.window_ring = *style;
            }
        }
        DropdownId::Custom(key) => {
            if let Some(OptionControlKind::Enum {
                current_val, items, ..
            }) = s.custom_values.get_mut(key)
                && let Some(chosen) = items.get(idx)
            {
                *current_val = chosen.clone();
            }
            if let Some(kind) = s.custom_values.get(key) {
                dispatch_custom_option_change(true, key, kind);
            }
        }
    }
    if preset_owned {
        s.gameplay.graphics_customised();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_window_stays_open_on_character_select_until_the_player_leaves_it() {
        let quiet = [false; 3];
        // On its first frame, and on the ones after it.
        assert!(!has_to_close(true, None, true, &quiet));
        assert!(!has_to_close(true, Some(true), true, &quiet));
        // Play and a loaded save lead into the world, and Log Out back.
        assert!(has_to_close(true, Some(true), false, &quiet));
        assert!(has_to_close(true, Some(false), true, &quiet));
        assert!(!has_to_close(true, Some(false), false, &quiet));
        // Conversations and the character creator still close it.
        for scene in 0..3 {
            let mut scenes = quiet;
            scenes[scene] = true;
            for at_select in [false, true] {
                assert!(has_to_close(true, Some(at_select), at_select, &scenes));
            }
        }
        assert!(
            has_to_close(false, Some(true), true, &quiet),
            "no interface"
        );
    }

    #[test]
    fn the_saved_options_reach_the_menu_focus() {
        // Both sides have the same defaults.
        let saved = opts::GamepadMenus::default();
        assert_eq!(menu_focus_settings(&saved), MenuFocusSettings::default());
        for (symbols, shown) in [
            (opts::PadSymbols::Automatic, Symbols::Automatic),
            (opts::PadSymbols::Xbox, Symbols::Xbox),
            (opts::PadSymbols::PlayStation, Symbols::PlayStation),
            (opts::PadSymbols::Nintendo, Symbols::Nintendo),
            (opts::PadSymbols::SteamDeck, Symbols::SteamDeck),
        ] {
            let saved = opts::GamepadMenus {
                enabled: false,
                repeat_delay: 0.5,
                hold_time: 0.2,
                repeat_speed: 20.0,
                free_pointer_speed: 1.5,
                symbols,
                swap_a_and_b: true,
                hint_bar: false,
                conversation_hints: false,
                window_ring: opts::WindowRingStyle::HoldAndRelease,
            };
            let expected = MenuFocusSettings {
                enabled: false,
                repeat_delay: 0.5,
                hold_time: 0.2,
                repeat_speed: 20.0,
                free_pointer_speed: 1.5,
                symbols: shown,
                swap_a_and_b: true,
                hint_bar: false,
                conversation_hints: false,
                window_ring: opts::WindowRingStyle::HoldAndRelease,
                ..default()
            };
            assert_eq!(menu_focus_settings(&saved), expected);
        }
    }

    #[test]
    fn switching_the_menu_focus_off_locks_nobody_out() {
        let now = MenuFocusSettings::default();
        let off = opts::GamepadMenus {
            enabled: false,
            swap_a_and_b: true,
            ..Default::default()
        };
        // Preferences, the Escape menu and the like keep it.
        assert!(next_menu_settings(&off, true, false, &now).enabled);
        assert!(!next_menu_settings(&off, false, false, &now).enabled);
        // A and B trade places once both are up.
        assert!(!next_menu_settings(&off, true, true, &now).swap_a_and_b);
        assert!(next_menu_settings(&off, true, false, &now).swap_a_and_b);
    }

    #[test]
    fn only_two_test_tools_work_without_a_character() {
        for act in [TestingAction::ResetControls, TestingAction::ReportIssue] {
            assert!(!act.needs_character(), "{act:?}");
        }
        for act in [
            TestingAction::CharacterCreator,
            TestingAction::SpawnEnemy,
            TestingAction::RemoveEnemies,
            TestingAction::MapPicker,
            TestingAction::TestArea,
            TestingAction::GrantStarterCompanion,
            TestingAction::RestartEsseles,
            TestingAction::RestartBlackTalon,
            TestingAction::RestartTython,
            TestingAction::StartFallenEmpire,
            TestingAction::WipeFlashpoints,
            TestingAction::StoryClass("Jedi Knight"),
        ] {
            assert!(act.needs_character(), "{act:?}");
        }
    }

    #[test]
    fn frame_size_scales_with_hud_scale_and_fits_every_stage() {
        for (w, h) in [
            (1280.0, 720.0),
            (1920.0, 1080.0),
            (2560.0, 1440.0),
            (3840.0, 2160.0),
        ] {
            let stage = Vec2::new(w, h);
            let s_small = frame_size(stage, 0.5.into()).0;
            let s_mid = frame_size(stage, 1.0.into()).0;
            let s_large = frame_size(stage, 1.5.into()).0;
            for sz in [s_small, s_mid, s_large] {
                assert!(sz.x <= w && sz.y <= h, "{sz} overflowed {stage}");
            }
            assert!(
                s_small.x < s_mid.x && s_small.y < s_mid.y,
                "expected 0.5x ({s_small}) < 1.0x ({s_mid}) on {stage}"
            );
            assert!(
                s_mid.x < s_large.x && s_mid.y < s_large.y,
                "expected 1.0x ({s_mid}) < 1.5x ({s_large}) on {stage}"
            );
        }
    }

    #[test]
    fn the_hud_scale_moves_the_window_on_a_steam_deck() {
        let stage = Vec2::new(1280.0, 800.0);
        let sizes = [0.7, 0.8, 0.9, 1.0, 1.1].map(|hud| frame_size(stage, hud.into()).0);
        for pair in sizes.windows(2) {
            assert!(pair[0].x < pair[1].x && pair[0].y < pair[1].y, "{pair:?}");
        }
    }

    #[test]
    fn compute_ui_scale_divides_out_bevy_ui_scale() {
        let stage = Vec2::new(1920.0, 1080.0);
        let frame = frame_size(stage, 1.0.into()).0;
        let [l, t, r, b] = super::super::docks::insets(PREFERENCES_ID);
        let body = frame - Vec2::new(l + r, t + b);
        let place = [0.0, 0.0, body.x / stage.x, body.y / stage.y];
        let ui_scale = viewer_hud::hud_scale(stage.x, stage.y); // 1.5 at 1080p
        let s = compute_ui_scale(stage, ui_scale, place);
        // Effective screen pixel multiplier = s * ui_scale should equal ~1.0 at 1080p 100% HUD scale.
        assert!(
            ((s * ui_scale) - 1.0).abs() < 0.02,
            "expected effective scale ~1.0, got {} (s={s}, ui_scale={ui_scale})",
            s * ui_scale
        );

        let frame_125 = frame_size(stage, 1.25.into()).0;
        let body_125 = frame_125 - Vec2::new(l + r, t + b);
        let place_125 = [0.0, 0.0, body_125.x / stage.x, body_125.y / stage.y];
        let s_125 = compute_ui_scale(stage, ui_scale, place_125);
        assert!(
            ((s_125 * ui_scale) - 1.25).abs() < 0.02,
            "expected effective scale ~1.25, got {}",
            s_125 * ui_scale
        );
    }

    #[test]
    fn moving_the_window_does_not_draw_its_content_anew() {
        let state = PreferencesState::default();
        let menubar = MenubarState {
            config: Default::default(),
            dragging: None,
            dirty: false,
            ghost: None,
            applied_once: false,
        };
        let stage = Vec2::new(1920.0, 1080.0);
        let ui_scale = viewer_hud::hud_scale(stage.x, stage.y);
        let insets = super::super::docks::insets(PREFERENCES_ID);
        for hud in [0.8, 1.0, 1.25] {
            let size = frame_size(stage, hud.into()).0;
            let at = |x: f32, y: f32| {
                let mut frames = RustWindowFrames::default();
                let chrome = RustFrameChrome::Standard;
                let size = size.to_array();
                let spec = rust_frame_spec_at(PREFERENCES_ID, "", chrome, size, None);
                frames.register(spec);
                frames.open(PREFERENCES_ID, stage);
                frames.set_position(PREFERENCES_ID, x, y, stage);
                let place = frames.content_frac(PREFERENCES_ID, stage, insets);
                let scale = compute_ui_scale(stage, ui_scale, place.unwrap());
                let drawn = compute_fingerprint(&state, None, &menubar, scale, true);
                (scale.to_bits(), drawn)
            };
            let first = at(0.0, 0.0);
            for step in 0..400 {
                let step = step as f32;
                let (x, y) = (step * 0.37, step * 0.11);
                assert_eq!(at(x, y), first, "{hud}: {x} {y}");
            }
        }
    }

    #[test]
    fn a_scroll_bar_goes_where_the_mouse_takes_it() {
        let bar = RetailScroll {
            at: 0.5,
            shown: 0.2,
        };
        // The thumb covers the track from 0.4 to 0.6.
        let held = bar.hold(0.45);
        assert!((held - 0.05).abs() < 1e-5);
        assert!((bar.dragged(held, 0.45) - bar.at).abs() < 1e-5);
        assert!((bar.dragged(held, 0.85) - 1.0).abs() < 1e-5);
        assert_eq!(bar.dragged(held, -3.0), 0.0);
        // A press beside it moves its middle there.
        let held = bar.hold(0.9);
        assert!((held - 0.1).abs() < 1e-5);
        assert!((bar.dragged(held, 0.1)).abs() < 1e-5);
        // A page that fits stays at its top.
        assert_eq!(RetailScroll::FITS.dragged(0.5, 1.0), 0.0);
    }
}
