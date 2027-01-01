//! Pure-Rust Bevy UI window frame backer for OpenHero's docked panels.
//!
//! Replaces the Ruffle `window_small` (`DockedPanel`) and `window`
//! (`ModernWindow`) Flash shells with native Bevy UI nodes using the exact
//! embedded `DefineBitsLossless2` bitmaps, `scale9Grid` insets, typography,
//! close-button states, header dragging, and UI sounds from SWTOR's
//! `bwaui_lib_containers.gfx`, `bwaui_lib_buttons.gfx`, and
//! `bwaui_lib_icons.gfx`.

use std::collections::HashMap;

use bevy::asset::RenderAssetUsages;
use bevy::ecs::system::SystemParam;
use bevy::prelude::*;
use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat};
use bevy::sprite::{BorderRect, SliceScaleMode, TextureSlicer};
use bevy::ui::FocusPolicy;
use bevy::window::PrimaryWindow;

use super::GameUiFontBold;
use super::size_bar::SizeRange;
use crate::menu_focus::{
    Layer, MenuFocus, MenuHand, MenuPointer, MenuPress, MenuScroll, MenuTarget, MenuTargets,
    MenuWindows, OpenWindow, ScrollBy, TargetId, TargetKey, WindowTraits,
};

// ---------------------------------------------------------------------------
// Archive paths and embedded SWF bitmap IDs
// ---------------------------------------------------------------------------

const CONTAINERS_GFX: &str = "/resources/gfx/gfx_production/bwaui_lib_containers.gfx";
const BUTTONS_GFX: &str = "/resources/gfx/gfx_production/bwaui_lib_buttons.gfx";
const ICONS_GFX: &str = "/resources/gfx/gfx_production/bwaui_lib_icons.gfx";

const BITMAP_WINDOW_BG: u16 = 19; // 634x727
const BITMAP_HEADER_STRIP: u16 = 186; // 161x50
const BITMAP_BTN_FRAME: u16 = 28; // 29x29
const BITMAP_BTN_HIGHLIGHT: u16 = 18; // 20x22
const BITMAP_BTN_ICON_X: u16 = 89; // 26x26

const MAX_INFLATED_BYTES: usize = 32 << 20;

// ---------------------------------------------------------------------------
// Public(crate) API contract
// ---------------------------------------------------------------------------

/// Visual chrome variant matching SWTOR's `bwaui_lib_containers` symbols.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum RustFrameChrome {
    /// SWTOR `window_small` with `contentBackground = 0`.
    DockedPanel,
    /// SWTOR `window` with dark `backgroundHeader` tab strip.
    ModernWindow,
}

/// Initial placement anchor for a [`RustFrameSpec`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum RustFrameAnchor {
    /// Centered on the logical stage.
    Center,
    /// Centered on the logical stage with an explicit `(dx, dy)` offset.
    CenterOffset(f32, f32),
    /// Explicit logical-pixel top-left position.
    TopLeft(f32, f32),
}

/// Declarative specification for a Rust-backed docked window frame.
#[derive(Clone, Debug)]
pub(crate) struct RustFrameSpec {
    pub id: String,
    pub title: String,
    pub chrome: RustFrameChrome,
    pub width: f32,
    pub height: f32,
    pub anchor: RustFrameAnchor,
    #[allow(dead_code)]
    pub close_on_escape: bool,
}

#[derive(Clone, Debug)]
struct FrameEntry {
    spec: RustFrameSpec,
    open: bool,
    pos: Option<[f32; 2]>,
    user_moved: bool,
    /// What the bar that sizes the window goes over, once the window has been
    /// fitted to the screen. A window without a bar never has it.
    range: Option<SizeRange>,
}

/// An open window as its size bar needs it.
pub(crate) struct FramedWindow<'a> {
    pub id: &'a str,
    pub range: SizeRange,
    /// The frame's left, top, right and bottom edge, in logical pixels.
    pub rect: [f32; 4],
}

#[derive(Clone, Debug)]
struct DragState {
    id: String,
    grab_offset: Vec2,
}

/// Resource owning open state, positions, focus order, and pending events for
/// all pure-Rust docked window frames.
#[derive(Resource, Default)]
pub(crate) struct RustWindowFrames {
    entries: HashMap<String, FrameEntry>,
    /// Back-to-front focus stack of currently open window IDs.
    focus_order: Vec<String>,
    dragging: Option<DragState>,
    /// The window that is being sized. It keeps its upper right corner, where
    /// the size bar is, so that the bar stays under the mouse.
    sizing: Option<String>,
    closed_events: Vec<String>,
    moved_events: Vec<(String, [f32; 2])>,
    focused_events: Vec<String>,
}

impl RustWindowFrames {
    /// Registers or updates a frame specification while preserving its open
    /// state and any user-dragged position.
    pub(crate) fn register(&mut self, spec: RustFrameSpec) {
        let id = spec.id.clone();
        if let Some(entry) = self.entries.get_mut(&id) {
            if entry.pos.is_none()
                && let RustFrameAnchor::TopLeft(x, y) = spec.anchor
            {
                entry.pos = Some([x, y]);
                entry.user_moved = true;
            }
            entry.spec = spec;
        } else {
            let (pos, user_moved) = match spec.anchor {
                RustFrameAnchor::TopLeft(x, y) => (Some([x, y]), true),
                RustFrameAnchor::Center | RustFrameAnchor::CenterOffset(_, _) => (None, false),
            };
            self.entries.insert(
                id,
                FrameEntry {
                    spec,
                    open: false,
                    pos,
                    user_moved,
                    range: None,
                },
            );
        }
    }

    /// Opens a registered frame, computing and clamping its position to `stage`.
    pub(crate) fn open(&mut self, id: &str, stage: Vec2) {
        let Some(entry) = self.entries.get_mut(id) else {
            return;
        };
        let w = entry.spec.width.max(32.0);
        let h = entry.spec.height.max(32.0);
        let raw = entry
            .pos
            .filter(|_| entry.user_moved)
            .unwrap_or_else(|| initial_pos(entry.spec.anchor, w, h, stage));
        entry.pos = Some(clamp_to_stage(raw[0], raw[1], w, h, stage));
        entry.open = true;
        self.bring_to_front(id);
    }

    /// Closes a frame if it is open. Returns `true` if its state changed.
    pub(crate) fn close(&mut self, id: &str) -> bool {
        let Some(entry) = self.entries.get_mut(id) else {
            return false;
        };
        if !entry.open {
            return false;
        }
        entry.open = false;
        self.focus_order.retain(|x| x != id);
        if self.dragging.as_ref().is_some_and(|d| d.id == id) {
            self.dragging = None;
        }
        true
    }

    /// Toggles a frame open or closed and returns its new open state.
    #[allow(dead_code)]
    pub(crate) fn toggle(&mut self, id: &str, stage: Vec2) -> bool {
        if self.is_open(id) {
            self.close(id);
            false
        } else {
            self.open(id, stage);
            true
        }
    }

    /// Returns whether `id` is currently open.
    pub(crate) fn is_open(&self, id: &str) -> bool {
        self.entries.get(id).is_some_and(|e| e.open)
    }

    /// Returns `true` when at least one Rust frame is open.
    pub(crate) fn any_open(&self) -> bool {
        self.entries.values().any(|e| e.open)
    }

    /// Updates the title of a registered frame.
    pub(crate) fn set_title(&mut self, id: &str, title: impl Into<String>) {
        if let Some(entry) = self.entries.get_mut(id) {
            entry.spec.title = title.into();
        }
    }

    /// Gives a window the size it has on this screen, and its size bar what it
    /// goes over.
    pub(crate) fn fit(&mut self, id: &str, size: Vec2, range: SizeRange, stage: Vec2) {
        self.set_size(id, size.x, size.y, stage);
        if let Some(entry) = self.entries.get_mut(id) {
            entry.range = Some(range);
        }
    }

    /// The open windows that can be sized, from the back to the front.
    pub(crate) fn sizable(&self) -> impl Iterator<Item = FramedWindow<'_>> {
        self.focus_order.iter().filter_map(|id| {
            Some(FramedWindow {
                id,
                range: self.entries.get(id)?.range?,
                rect: self.outer_rect(id)?,
            })
        })
    }

    /// Says which window is being sized, if any. The one that was keeps its
    /// place.
    pub(crate) fn set_sizing(&mut self, id: Option<&str>) {
        if self.sizing.as_deref() == id {
            return;
        }
        if let Some(was) = self.sizing.take()
            && let Some(pos) = self.entries.get(&was).and_then(|e| e.pos)
        {
            self.moved_events.push((was, pos));
        }
        self.sizing = id.map(str::to_string);
        if let Some(entry) = id.and_then(|id| self.entries.get_mut(id)) {
            entry.user_moved = true;
        }
    }

    /// Updates the size of a registered frame and clamps its position to `stage`.
    pub(crate) fn set_size(&mut self, id: &str, width: f32, height: f32, stage: Vec2) {
        let Some(entry) = self.entries.get_mut(id) else {
            return;
        };
        let was = entry.spec.width;
        entry.spec.width = width.max(32.0);
        entry.spec.height = height.max(32.0);
        if self.sizing.as_deref() == Some(id)
            && let Some([x, _]) = &mut entry.pos
        {
            *x += was - entry.spec.width;
        }
        if entry.user_moved {
            if let Some([x, y]) = entry.pos {
                entry.pos = Some(clamp_to_stage(
                    x,
                    y,
                    entry.spec.width,
                    entry.spec.height,
                    stage,
                ));
            }
        } else if entry.pos.is_some() {
            let [x, y] = initial_pos(entry.spec.anchor, entry.spec.width, entry.spec.height, stage);
            entry.pos = Some(clamp_to_stage(
                x,
                y,
                entry.spec.width,
                entry.spec.height,
                stage,
            ));
        }
    }

    /// Sets the top-left position of a registered frame, clamped to `stage`.
    pub(crate) fn set_position(&mut self, id: &str, x: f32, y: f32, stage: Vec2) {
        let Some(entry) = self.entries.get_mut(id) else {
            return;
        };
        entry.user_moved = true;
        entry.pos = Some(clamp_to_stage(
            x,
            y,
            entry.spec.width,
            entry.spec.height,
            stage,
        ));
    }

    /// Moves `id` to the top of the focus stack.
    pub(crate) fn bring_to_front(&mut self, id: &str) {
        if !self.is_open(id) {
            return;
        }
        self.focus_order.retain(|x| x != id);
        self.focus_order.push(id.to_string());
    }

    /// Closes and returns the topmost open frame with `close_on_escape == true`.
    #[allow(dead_code)]
    pub(crate) fn pop_topmost_escape(&mut self) -> Option<String> {
        let target = self
            .focus_order
            .iter()
            .rev()
            .find(|id| {
                self.entries
                    .get(*id)
                    .is_some_and(|e| e.open && e.spec.close_on_escape)
            })
            .cloned()?;
        self.close(&target);
        Some(target)
    }

    /// Returns `[x0, y0, x1, y1]` in logical pixels for an open frame.
    pub(crate) fn outer_rect(&self, id: &str) -> Option<[f32; 4]> {
        let entry = self.entries.get(id)?;
        if !entry.open {
            return None;
        }
        let [x, y] = entry.pos?;
        Some([x, y, x + entry.spec.width, y + entry.spec.height])
    }

    /// Returns the normalized `[left, top, right, bottom]` (`0.0..=1.0`)
    /// interior content rectangle after subtracting `insets` `[l, t, r, b]`.
    pub(crate) fn content_frac(
        &self,
        id: &str,
        stage: Vec2,
        insets: [f32; 4],
    ) -> Option<[f32; 4]> {
        let [x0, y0, x1, y1] = self.outer_rect(id)?;
        let sw = stage.x.max(1.0);
        let sh = stage.y.max(1.0);
        let cx0 = x0 + insets[0];
        let cy0 = y0 + insets[1];
        let cx1 = (x1 - insets[2]).max(cx0 + 1.0);
        let cy1 = (y1 - insets[3]).max(cy0 + 1.0);
        Some([
            (cx0 / sw).clamp(0.0, 1.0),
            (cy0 / sh).clamp(0.0, 1.0),
            (cx1 / sw).clamp(0.0, 1.0),
            (cy1 / sh).clamp(0.0, 1.0),
        ])
    }

    /// Returns `true` if logical cursor position `pos` falls inside any open frame.
    #[allow(dead_code)]
    pub(crate) fn covers_point(&self, pos: Vec2) -> bool {
        self.covers_point_visible(pos, false)
    }

    /// Returns `true` if logical cursor position `pos` falls inside any visible
    /// open frame (respecting `modal_open`, where only `openhero_escape` is visible).
    pub(crate) fn covers_point_visible(&self, pos: Vec2, modal_open: bool) -> bool {
        self.topmost_at_visible(pos, modal_open).is_some()
    }

    /// Returns the topmost open frame ID covering logical point `pos`.
    #[allow(dead_code)]
    pub(crate) fn topmost_at(&self, pos: Vec2) -> Option<&str> {
        self.topmost_at_visible(pos, false)
    }

    /// Returns the topmost visible open frame ID covering logical point `pos`.
    pub(crate) fn topmost_at_visible(&self, pos: Vec2, modal_open: bool) -> Option<&str> {
        if self.is_open("openhero_escape")
            && let Some([x0, y0, x1, y1]) = self.outer_rect("openhero_escape")
            && (x0..=x1).contains(&pos.x)
            && (y0..=y1).contains(&pos.y)
        {
            return Some("openhero_escape");
        }
        if modal_open {
            return None;
        }
        for id in self.focus_order.iter().rev() {
            if let Some([x0, y0, x1, y1]) = self.outer_rect(id)
                && (x0..=x1).contains(&pos.x)
                && (y0..=y1).contains(&pos.y)
            {
                return Some(id.as_str());
            }
        }
        None
    }

    /// Returns `true` while a frame header drag is active.
    pub(crate) fn is_dragging(&self) -> bool {
        self.dragging.is_some()
    }

    /// Returns the `GlobalZIndex` for the docked Bevy content panel of `id`.
    /// The frame itself renders at `content_z_index(id) - 1`.
    pub(crate) fn content_z_index(&self, id: &str) -> i32 {
        if id == "openhero_escape" {
            return 29;
        }
        let pos = self
            .focus_order
            .iter()
            .filter(|k| k.as_str() != "openhero_escape")
            .position(|k| k == id)
            .unwrap_or(0);
        (10 + (pos as i32) * 2).min(26)
    }

    /// Drains IDs of frames closed via their `X` button since the last drain.
    pub(crate) fn drain_closed(&mut self) -> Vec<String> {
        std::mem::take(&mut self.closed_events)
    }

    /// Drains `(id, [x, y])` pairs for frames finished dragging since the last drain.
    pub(crate) fn drain_moved(&mut self) -> Vec<(String, [f32; 2])> {
        std::mem::take(&mut self.moved_events)
    }

    /// Drains IDs of frames brought to front by user click since the last drain.
    pub(crate) fn drain_focused(&mut self) -> Vec<String> {
        std::mem::take(&mut self.focused_events)
    }
}

fn initial_pos(anchor: RustFrameAnchor, w: f32, h: f32, stage: Vec2) -> [f32; 2] {
    match anchor {
        RustFrameAnchor::Center => [(stage.x - w) * 0.5, (stage.y - h) * 0.5],
        RustFrameAnchor::CenterOffset(dx, dy) => {
            [(stage.x - w) * 0.5 + dx, (stage.y - h) * 0.5 + dy]
        }
        RustFrameAnchor::TopLeft(x, y) => [x, y],
    }
}

fn clamp_to_stage(x: f32, y: f32, w: f32, h: f32, stage: Vec2) -> [f32; 2] {
    let max_x = (stage.x - w).max(0.0);
    let max_y = (stage.y - h).max(0.0);
    [x.clamp(0.0, max_x), y.clamp(0.0, max_y)]
}

// ---------------------------------------------------------------------------
// Cached SWTOR frame art
// ---------------------------------------------------------------------------

/// Cached GPU textures extracted from SWTOR's `.gfx` library movies.
#[derive(Resource, Default)]
pub(crate) struct RustWindowArt {
    attempted: bool,
    window_bg: Option<Handle<Image>>,
    header_strip: Option<Handle<Image>>,
    btn_frame: Option<Handle<Image>>,
    btn_highlight: Option<Handle<Image>>,
    btn_icon_x: Option<Handle<Image>>,
}

impl RustWindowArt {
    fn ensure_loaded(
        &mut self,
        shared: Option<&viewer::SharedInstall>,
        images: &mut Assets<Image>,
    ) {
        if self.attempted {
            return;
        }
        self.attempted = true;

        let owned;
        let install: &tor_vfs::Install = if let Some(s) = shared {
            &s.0
        } else {
            let Some(root) = tor_vfs::Install::find() else {
                return;
            };
            let Ok(opened) = tor_vfs::Install::open(&root) else {
                return;
            };
            owned = opened;
            &owned
        };

        if let Ok(bmps) = extract_gfx_regions_from_install(
            install,
            CONTAINERS_GFX,
            &[BITMAP_WINDOW_BG, BITMAP_HEADER_STRIP],
        ) {
            if let Some((w, h, rgba)) = bmps.get(&BITMAP_WINDOW_BG) {
                let (cw, ch, crgba) = compact_window_bg_9slice(*w, *h, rgba);
                self.window_bg = Some(add_srgb_image(images, cw, ch, crgba));
            }
            if let Some((w, h, rgba)) = bmps.get(&BITMAP_HEADER_STRIP) {
                self.header_strip = Some(add_srgb_image(images, *w, *h, rgba.clone()));
            }
        }

        if let Ok(bmps) = extract_gfx_regions_from_install(
            install,
            BUTTONS_GFX,
            &[BITMAP_BTN_FRAME, BITMAP_BTN_HIGHLIGHT],
        ) {
            if let Some((w, h, rgba)) = bmps.get(&BITMAP_BTN_FRAME) {
                self.btn_frame = Some(add_srgb_image(images, *w, *h, rgba.clone()));
            }
            if let Some((w, h, rgba)) = bmps.get(&BITMAP_BTN_HIGHLIGHT) {
                self.btn_highlight = Some(add_srgb_image(images, *w, *h, rgba.clone()));
            }
        }

        if let Ok(bmps) =
            extract_gfx_regions_from_install(install, ICONS_GFX, &[BITMAP_BTN_ICON_X])
            && let Some((w, h, rgba)) = bmps.get(&BITMAP_BTN_ICON_X)
        {
            self.btn_icon_x = Some(add_srgb_image(images, *w, *h, rgba.clone()));
        }
    }
}

/// Compacts Bitmap 19 (`634x727`) by removing its redundant uniform center
/// band so Bevy's `TextureSlicer` never shrinks the four corners on smaller
/// windows (e.g. Escape menu), keeping `min_coef == inv_ui` at all sizes.
fn compact_window_bg_9slice(w: u32, h: u32, rgba: &[u8]) -> (u32, u32, Vec<u8>) {
    if w != 634 || h != 727 || rgba.len() != (634 * 727 * 4) {
        return (w, h, rgba.to_vec());
    }
    const X_RANGES: [(u32, u32); 3] = [(0, 44), (260, 276), (454, 634)];
    const Y_RANGES: [(u32, u32); 4] = [(0, 314), (314, 330), (560, 605), (655, 727)];
    let cw: u32 = X_RANGES.iter().map(|(a, b)| b - a).sum(); // 240
    let ch: u32 = Y_RANGES.iter().map(|(a, b)| b - a).sum(); // 447
    let mut out = Vec::with_capacity((cw * ch * 4) as usize);
    for (y0, y1) in Y_RANGES {
        for y in y0..y1 {
            let row = (y * w * 4) as usize;
            for (x0, x1) in X_RANGES {
                out.extend_from_slice(&rgba[row + (x0 * 4) as usize..row + (x1 * 4) as usize]);
            }
        }
    }
    (cw, ch, out)
}

fn add_srgb_image(images: &mut Assets<Image>, width: u32, height: u32, rgba: Vec<u8>) -> Handle<Image> {
    images.add(Image::new(
        Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
        TextureDimension::D2,
        rgba,
        TextureFormat::Rgba8UnormSrgb,
        RenderAssetUsages::default(),
    ))
}

// ---------------------------------------------------------------------------
// Bevy UI entity components & sync system
// ---------------------------------------------------------------------------

#[derive(Component)]
pub(crate) struct RustFrameRoot {
    id: String,
    chrome: RustFrameChrome,
}

#[derive(Component)]
pub(crate) struct RustFrameHeaderStrip;

#[derive(Component)]
pub(crate) struct RustFrameDragZone {
    id: String,
}

#[derive(Component)]
pub(crate) struct RustFrameTitleGroup {
    last_title: String,
    last_inv_ui: f32,
}

#[derive(Component)]
pub(crate) struct RustFrameCloseButton {
    id: String,
    prev: Interaction,
}

#[derive(Component)]
pub(crate) struct RustFrameCloseVisual;

#[derive(Component)]
pub(crate) struct RustFrameCloseIcon;

#[derive(Component)]
pub(crate) struct RustFrameCloseHighlight;

#[derive(SystemParam)]
pub(crate) struct CloseLayerQueries<'w, 's> {
    btns: Query<
        'w,
        's,
        (
            Entity,
            &'static ChildOf,
            &'static mut RustFrameCloseButton,
            &'static mut Node,
            &'static Interaction,
            &'static Children,
        ),
        (
            Without<RustFrameRoot>,
            Without<RustFrameHeaderStrip>,
            Without<RustFrameDragZone>,
        ),
    >,
    visuals: Query<
        'w,
        's,
        (&'static mut Node, &'static mut ImageNode),
        (
            With<RustFrameCloseVisual>,
            Without<RustFrameRoot>,
            Without<RustFrameHeaderStrip>,
            Without<RustFrameDragZone>,
            Without<RustFrameCloseButton>,
            Without<RustFrameTitleGroup>,
            Without<RustFrameCloseIcon>,
            Without<RustFrameCloseHighlight>,
        ),
    >,
    icons: Query<
        'w,
        's,
        &'static mut Node,
        (
            With<RustFrameCloseIcon>,
            Without<RustFrameRoot>,
            Without<RustFrameHeaderStrip>,
            Without<RustFrameDragZone>,
            Without<RustFrameCloseButton>,
            Without<RustFrameTitleGroup>,
            Without<RustFrameCloseVisual>,
            Without<RustFrameCloseHighlight>,
        ),
    >,
    highlights: Query<
        'w,
        's,
        (&'static mut Node, &'static mut ImageNode),
        (
            With<RustFrameCloseHighlight>,
            Without<RustFrameRoot>,
            Without<RustFrameHeaderStrip>,
            Without<RustFrameDragZone>,
            Without<RustFrameCloseButton>,
            Without<RustFrameTitleGroup>,
            Without<RustFrameCloseVisual>,
            Without<RustFrameCloseIcon>,
        ),
    >,
}

/// Plays the standard SWTOR hover sound once when any Bevy `Button` enters `Hovered`.
pub(crate) fn bevy_button_rollover_sound(
    q: Query<&Interaction, (Changed<Interaction>, With<Button>)>,
) {
    if q.iter().any(|i| *i == Interaction::Hovered) {
        crate::ui_sound::request("play_gui_interface_rollover");
    }
}

/// The close button of a frame, for the menu focus. The title bar beside it is
/// no target, because only the mouse moves a window.
fn close_target(id: &str) -> MenuTarget {
    MenuTarget::new(id, "close")
        .in_list("frame")
        .click("Close window")
}

/// The shared menu focus, as a window inside one of these frames uses it. A
/// drop-down list or a question of the window is a window of its own, and its
/// name begins with the window's name and a slash.
#[derive(SystemParam)]
pub(crate) struct FrameMenus<'w, 's> {
    windows: Option<ResMut<'w, MenuWindows>>,
    targets: Option<ResMut<'w, MenuTargets>>,
    focus: Option<ResMut<'w, MenuFocus>>,
    pointer: Option<Res<'w, MenuPointer>>,
    presses: MessageReader<'w, 's, MenuPress>,
    scrolls: MessageReader<'w, 's, MenuScroll>,
    /// The list or question that each window has open.
    above: Local<'s, HashMap<&'static str, String>>,
}

/// Whether `name` is `window` or a list or question of it.
fn belongs_to(name: &str, window: &str) -> bool {
    name.strip_prefix(window)
        .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
}

impl FrameMenus<'_, '_> {
    /// Reports the one list or question that is open above `window`, and takes
    /// back the one before it.
    pub(crate) fn set_above(&mut self, window: &'static str, now: Option<OpenWindow>) {
        let Some(windows) = self.windows.as_deref_mut() else {
            return;
        };
        let name = now.as_ref().map(|w| w.id.as_str().to_string());
        if self.above.get(window) != name.as_ref()
            && let Some(old) = self.above.remove(window)
        {
            windows.close(&old);
        }
        if let (Some(now), Some(name)) = (now, name) {
            windows.open(now);
            self.above.insert(window, name);
        }
    }

    /// The presses of this frame for `window` and what is open above it.
    pub(crate) fn presses(&mut self, window: &str) -> Vec<MenuPress> {
        let mine = |p: &&MenuPress| {
            let name = p.window.as_ref().map(|w| w.as_str());
            name.is_some_and(|name| belongs_to(name, window))
        };
        self.presses.read().filter(mine).cloned().collect()
    }

    /// How far the content of `window` has to move for a target to be in
    /// view, in physical pixels. A positive `y` lowers the scroll position.
    pub(crate) fn into_view(&mut self, window: &str) -> Vec<(TargetId, Vec2)> {
        self.scrolls
            .read()
            .filter(|s| belongs_to(s.window.as_str(), window))
            .filter_map(|s| match &s.by {
                ScrollBy::IntoView { target, by } => Some((target.clone(), *by)),
                ScrollBy::Row { .. } => None,
            })
            .collect()
    }

    /// Forgets what arrived for a window that is not open.
    pub(crate) fn clear(&mut self) {
        self.presses.clear();
        self.scrolls.clear();
    }

    /// Whether the gamepad has the pointer.
    pub(crate) fn is_pad(&self) -> bool {
        self.pointer.as_deref().is_some_and(MenuPointer::is_pad)
    }

    /// Whether B has just put a carried item back.
    pub(crate) fn was_cancelled(&self) -> bool {
        self.pointer
            .as_deref()
            .is_some_and(MenuPointer::was_cancelled)
    }

    /// Whether the on-screen keyboard is up. Its clicks must not end the
    /// typing they are for.
    pub(crate) fn keyboard_open(&self) -> bool {
        let top = self.windows.as_deref().and_then(MenuWindows::top);
        top.is_some_and(|w| w.layer == Layer::Keyboard)
    }

    /// The target of `window` that has the focus of a gamepad.
    pub(crate) fn focused(&self, window: &str) -> Option<&TargetId> {
        let target = self.focus.as_deref().filter(|_| self.is_pad())?.target()?;
        (target.window == *window).then_some(&target.id)
    }

    /// Moves the focus of a gamepad to a target of `window`.
    pub(crate) fn go_to(&mut self, window: &str, id: TargetId) {
        if self.is_pad()
            && let Some(focus) = self.focus.as_deref_mut()
        {
            focus.go_to(TargetKey {
                window: window.into(),
                id,
            });
        }
    }

    pub(crate) fn set_traits(&mut self, window: &str, traits: WindowTraits) {
        if let Some(targets) = self.targets.as_deref_mut() {
            targets.set_traits(window, traits);
        }
    }
}

/// Where a scrolled node has to stand for a target to be in view. `by` is the
/// distance of [`FrameMenus::into_view`].
pub(crate) fn scrolled_into_view(now: f32, by: f32, node: &ComputedNode) -> f32 {
    let scale = node.inverse_scale_factor();
    let most = ((node.content_size().y - node.size().y) * scale).max(0.0);
    (now.min(most) - by * scale).clamp(0.0, most)
}

/// Spawns, updates, and despawns pure-Rust window frame entities, and handles
/// close-button interactions, header dragging, focus-on-click, and stage clamping.
#[allow(clippy::too_many_arguments, clippy::type_complexity)]
pub(crate) fn sync_rust_window_frames(
    mut commands: Commands,
    mut frames: ResMut<RustWindowFrames>,
    mut art: ResMut<RustWindowArt>,
    overlay: Option<Res<super::Overlay>>,
    shared: Option<Res<viewer::SharedInstall>>,
    mut images: ResMut<Assets<Image>>,
    font: Option<Res<GameUiFontBold>>,
    ui_scale: Res<UiScale>,
    windows: Query<&Window, With<PrimaryWindow>>,
    hand: MenuHand,
    mut roots: Query<(
        Entity,
        &RustFrameRoot,
        &mut Node,
        &mut GlobalZIndex,
        &mut Visibility,
        &Interaction,
        Option<&mut ImageNode>,
    )>,
    mut header_strips: Query<
        (&ChildOf, &mut Node, Option<&mut ImageNode>),
        (With<RustFrameHeaderStrip>, Without<RustFrameRoot>, Without<RustFrameDragZone>, Without<RustFrameCloseButton>, Without<RustFrameTitleGroup>, Without<RustFrameCloseVisual>, Without<RustFrameCloseIcon>, Without<RustFrameCloseHighlight>),
    >,
    mut drag_zones: Query<
        (&ChildOf, &RustFrameDragZone, &mut Node, &Interaction),
        (Without<RustFrameRoot>, Without<RustFrameHeaderStrip>, Without<RustFrameCloseButton>, Without<RustFrameTitleGroup>, Without<RustFrameCloseVisual>, Without<RustFrameCloseIcon>, Without<RustFrameCloseHighlight>),
    >,
    mut close: CloseLayerQueries,
    mut title_groups: Query<
        (Entity, &ChildOf, &mut RustFrameTitleGroup, &mut Node),
        (Without<RustFrameRoot>, Without<RustFrameHeaderStrip>, Without<RustFrameDragZone>, Without<RustFrameCloseButton>, Without<RustFrameCloseVisual>, Without<RustFrameCloseIcon>, Without<RustFrameCloseHighlight>),
    >,
) {
    let inv_ui = 1.0 / ui_scale.0.max(0.1);
    let stage = windows
        .single()
        .map(|w| Vec2::new(w.width().max(1.0), w.height().max(1.0)))
        .unwrap_or(Vec2::new(1920.0, 1080.0));
    let cursor = hand.cursor_logical();
    let hud_hidden = overlay.as_ref().is_some_and(|o| !o.shown);
    let modal_open = overlay.as_ref().is_some_and(|o| o.modal_open());
    let is_visible_id = |id: &str| !hud_hidden && (!modal_open || id == "openhero_escape");

    // Clamp all open windows to current stage dimensions (and keep unmoved
    // Center/CenterOffset windows centered on stage resize).
    let open_ids: Vec<String> = frames
        .entries
        .iter()
        .filter_map(|(id, e)| e.open.then(|| id.clone()))
        .collect();
    for id in &open_ids {
        if let Some(entry) = frames.entries.get_mut(id)
            && let Some([x, y]) = entry.pos
        {
            let [rx, ry] = if entry.user_moved {
                [x, y]
            } else {
                initial_pos(entry.spec.anchor, entry.spec.width, entry.spec.height, stage)
            };
            entry.pos = Some(clamp_to_stage(
                rx,
                ry,
                entry.spec.width,
                entry.spec.height,
                stage,
            ));
        }
    }

    // Cancel drag if the dragged frame became hidden.
    if let Some(drag) = &frames.dragging
        && !is_visible_id(&drag.id)
    {
        frames.dragging = None;
    }

    // Handle active header drag.
    if let Some(drag) = frames.dragging.clone() {
        if hand.pressed(MouseButton::Left) {
            if let Some(cur) = cursor {
                let target = cur - drag.grab_offset;
                frames.set_position(&drag.id, target.x, target.y, stage);
            }
        } else {
            frames.dragging = None;
            if let Some(pos) = frames.entries.get(&drag.id).and_then(|e| e.pos) {
                frames.moved_events.push((drag.id, pos));
            }
        }
    }

    // Handle focus-on-click (including clicks on Bevy content widgets) and drag-start.
    let mut focus_target: Option<String> = None;
    if !hud_hidden {
        if hand.just_pressed(MouseButton::Left)
            && let Some(cur) = cursor
            && let Some(top_id) = frames.topmost_at_visible(cur, modal_open).map(str::to_string)
            && is_visible_id(&top_id)
        {
            focus_target = Some(top_id);
        }
        if frames.dragging.is_none() && hand.just_pressed(MouseButton::Left) {
            for (_, dz, _, interaction) in &drag_zones {
                if *interaction == Interaction::Pressed
                    && is_visible_id(&dz.id)
                    && focus_target.as_deref() == Some(dz.id.as_str())
                    && let Some(cur) = cursor
                    && let Some(pos) = frames.entries.get(&dz.id).and_then(|e| e.pos)
                {
                    if let Some(entry) = frames.entries.get_mut(&dz.id) {
                        entry.user_moved = true;
                    }
                    frames.dragging = Some(DragState {
                        id: dz.id.clone(),
                        grab_offset: cur - Vec2::new(pos[0], pos[1]),
                    });
                    break;
                }
            }
        }
    }
    if let Some(id) = focus_target {
        frames.bring_to_front(&id);
        if !frames.focused_events.contains(&id) {
            frames.focused_events.push(id);
        }
    }

    // Handle close button hover/press visuals, sounds, and clicks.
    let mut to_close: Vec<String> = Vec::new();
    for (_, _, mut btn, _, interaction, children) in &mut close.btns {
        if !is_visible_id(&btn.id) {
            btn.prev = Interaction::None;
            continue;
        }
        if *interaction == Interaction::Hovered && btn.prev == Interaction::None {
            crate::ui_sound::request("play_gui_interface_rollover");
        }
        let clicked = *interaction == Interaction::Hovered
            && btn.prev == Interaction::Pressed
            && !hand.pressed(MouseButton::Left);
        let pressed_now =
            *interaction == Interaction::Pressed && btn.prev != Interaction::Pressed;
        if pressed_now {
            crate::ui_sound::request("play_gui_interface_buttonclick");
        }
        if clicked {
            to_close.push(btn.id.clone());
        }
        btn.prev = *interaction;

        let (scale, tint, hl_alpha) = match *interaction {
            Interaction::Pressed => (0.75, Color::srgb(0.50, 0.50, 0.50), 0.29),
            Interaction::Hovered => (1.032, Color::srgb(1.0, 1.0, 1.0), 0.676),
            Interaction::None => (1.0, Color::WHITE, 0.0),
        };
        for child in children.iter() {
            if let Ok((mut vnode, mut vimg)) = close.visuals.get_mut(child) {
                let side = 26.7 * scale * inv_ui;
                let off = (36.0 * inv_ui - side) * 0.5;
                vnode.left = Val::Px(off);
                vnode.top = Val::Px(off);
                vnode.width = Val::Px(side);
                vnode.height = Val::Px(side);
                vimg.color = tint;
            }
            if let Ok(mut inode) = close.icons.get_mut(child) {
                let icon_side = 24.0 * inv_ui;
                let icon_off = (36.0 * inv_ui - icon_side) * 0.5;
                inode.left = Val::Px(icon_off);
                inode.top = Val::Px(icon_off);
                inode.width = Val::Px(icon_side);
                inode.height = Val::Px(icon_side);
            }
            if let Ok((mut hnode, mut himg)) = close.highlights.get_mut(child) {
                let hw = 18.4 * inv_ui;
                let hh = 20.3 * inv_ui;
                hnode.left = Val::Px((36.0 * inv_ui - hw) * 0.5);
                hnode.top = Val::Px((36.0 * inv_ui - hh) * 0.5);
                hnode.width = Val::Px(hw);
                hnode.height = Val::Px(hh);
                himg.color = Color::srgba(1.0, 1.0, 1.0, hl_alpha);
            }
        }
    }
    for id in to_close {
        if frames.close(&id) {
            frames.closed_events.push(id);
        }
    }

    if !frames.any_open() && roots.is_empty() {
        return;
    }

    if frames.any_open() {
        art.ensure_loaded(shared.as_deref(), &mut images);
    }

    // Despawn closed frames and track which open frames already have entities.
    let mut existing: HashMap<String, Entity> = HashMap::new();
    for (entity, root, mut node, mut z, mut vis, _, img) in &mut roots {
        if !frames.is_open(&root.id) {
            commands.entity(entity).despawn();
            continue;
        }
        existing.insert(root.id.clone(), entity);
        let target_vis = if is_visible_id(&root.id) {
            Visibility::Inherited
        } else {
            Visibility::Hidden
        };
        vis.set_if_neq(target_vis);
        if let Some(entry) = frames.entries.get(&root.id)
            && let Some([x, y]) = entry.pos
        {
            node.left = Val::Px(x * inv_ui);
            node.top = Val::Px(y * inv_ui);
            node.width = Val::Px(entry.spec.width * inv_ui);
            node.height = Val::Px(entry.spec.height * inv_ui);
            let target_z = frames.content_z_index(&root.id) - 1;
            z.set_if_neq(GlobalZIndex(target_z));
        }
        if let Some(mut img_node) = img
            && let NodeImageMode::Sliced(ref mut slicer) = img_node.image_mode
        {
            slicer.max_corner_scale = inv_ui;
        }
    }

    // Update child layout on existing frames.
    for (parent, mut node, img) in &mut header_strips {
        if let Ok((_, root, _, _, _, _, _)) = roots.get(parent.parent())
            && let Some(entry) = frames.entries.get(&root.id)
        {
            node.left = Val::Px(9.65 * inv_ui);
            node.top = Val::Px(26.0 * inv_ui);
            node.width = Val::Px((entry.spec.width - 40.71).max(0.0) * inv_ui);
            node.height = Val::Px(50.0 * inv_ui);
            if let Some(mut img_node) = img
                && let NodeImageMode::Sliced(ref mut slicer) = img_node.image_mode
            {
                slicer.max_corner_scale = inv_ui;
            }
        }
    }
    for (parent, _, mut node, _) in &mut drag_zones {
        if let Ok((_, root, _, _, _, _, _)) = roots.get(parent.parent())
            && let Some(entry) = frames.entries.get(&root.id)
        {
            let drag_h = match root.chrome {
                RustFrameChrome::DockedPanel => 62.0,
                RustFrameChrome::ModernWindow => 74.0,
            };
            node.width = Val::Px((entry.spec.width - 52.0).max(0.0) * inv_ui);
            node.height = Val::Px(drag_h * inv_ui);
        }
    }
    for (_, parent, btn, mut node, _, _) in &mut close.btns {
        if frames.entries.get(&btn.id).is_some() && roots.get(parent.parent()).is_ok() {
            node.left = Val::Auto;
            node.right = Val::Px(13.0 * inv_ui);
            node.top = Val::Px(3.0 * inv_ui);
            node.width = Val::Px(36.0 * inv_ui);
            node.height = Val::Px(36.0 * inv_ui);
        }
    }
    for (tg_entity, parent, mut tg, mut tnode) in &mut title_groups {
        if let Ok((_, root, _, _, _, _, _)) = roots.get(parent.parent())
            && let Some(entry) = frames.entries.get(&root.id)
        {
            let (tx, ty) = match root.chrome {
                RustFrameChrome::DockedPanel => (19.0, 29.0),
                RustFrameChrome::ModernWindow => (28.0, 38.0),
            };
            tnode.left = Val::Px(tx * inv_ui);
            tnode.top = Val::Px(ty * inv_ui);
            let upper = entry.spec.title.to_uppercase();
            if tg.last_title != upper || (tg.last_inv_ui - inv_ui).abs() > 1e-4 {
                tg.last_title = upper.clone();
                tg.last_inv_ui = inv_ui;
                commands.entity(tg_entity).despawn_children();
                if !upper.is_empty() {
                    let font_handle = font.as_ref().and_then(|f| f.0.clone());
                    commands.entity(tg_entity).with_children(|p| {
                        spawn_title_children(p, root.chrome, &upper, font_handle, inv_ui);
                    });
                }
            }
        }
    }

    // Spawn newly opened frames.
    let font_handle = font.as_ref().and_then(|f| f.0.clone());
    let open_list: Vec<String> = frames
        .entries
        .iter()
        .filter_map(|(id, e)| (e.open && !existing.contains_key(id)).then(|| id.clone()))
        .collect();
    for id in open_list {
        let Some(entry) = frames.entries.get(&id) else {
            continue;
        };
        let Some([x, y]) = entry.pos else {
            continue;
        };
        let z = frames.content_z_index(&id) - 1;
        let vis = if is_visible_id(&id) {
            Visibility::Inherited
        } else {
            Visibility::Hidden
        };
        spawn_frame(
            &mut commands,
            &entry.spec,
            [x, y],
            z,
            vis,
            &art,
            font_handle.clone(),
            inv_ui,
        );
    }
}

/// Puts the frames where the windows have asked for them since
/// [`sync_rust_window_frames`] ran, so that a frame never differs from its
/// inside while the window is sized.
pub(crate) fn follow_size(
    frames: Res<RustWindowFrames>,
    ui_scale: Res<UiScale>,
    mut roots: Query<(&RustFrameRoot, &mut Node)>,
    mut strips: Query<(&ChildOf, &mut Node), (With<RustFrameHeaderStrip>, Without<RustFrameRoot>)>,
) {
    let px = |n: f32| Val::Px(n / ui_scale.0.max(0.1));
    for (root, mut node) in &mut roots {
        let Some([left, top, right, bottom]) = frames.outer_rect(&root.id) else {
            continue;
        };
        let place = [left, top, right - left, bottom - top].map(px);
        if [node.left, node.top, node.width, node.height] != place {
            [node.left, node.top, node.width, node.height] = place;
        }
    }
    for (parent, mut node) in &mut strips {
        if let Ok((root, _)) = roots.get(parent.parent())
            && let Some([left, _, right, _]) = frames.outer_rect(&root.id)
        {
            let width = px((right - left - 40.71).max(0.0));
            if node.width != width {
                node.width = width;
            }
        }
    }
}

fn spawn_frame(
    commands: &mut Commands,
    spec: &RustFrameSpec,
    pos: [f32; 2],
    z_index: i32,
    visibility: Visibility,
    art: &RustWindowArt,
    font_handle: Option<Handle<Font>>,
    inv_ui: f32,
) {
    let w = spec.width;
    let h = spec.height;
    let upper_title = spec.title.to_uppercase();

    let mut root_cmd = commands.spawn((
        RustFrameRoot {
            id: spec.id.clone(),
            chrome: spec.chrome,
        },
        Node {
            position_type: PositionType::Absolute,
            left: Val::Px(pos[0] * inv_ui),
            top: Val::Px(pos[1] * inv_ui),
            width: Val::Px(w * inv_ui),
            height: Val::Px(h * inv_ui),
            ..default()
        },
        GlobalZIndex(z_index),
        visibility,
        FocusPolicy::Block,
        Interaction::default(),
    ));

    if let Some(bg_img) = &art.window_bg {
        let border = BorderRect {
            min_inset: Vec2::new(44.0, 314.0),
            max_inset: Vec2::new(180.0, 117.0),
        };
        root_cmd.insert(ImageNode {
            image: bg_img.clone(),
            image_mode: NodeImageMode::Sliced(TextureSlicer {
                border,
                center_scale_mode: SliceScaleMode::Stretch,
                sides_scale_mode: SliceScaleMode::Stretch,
                max_corner_scale: inv_ui,
            }),
            ..default()
        });
    } else {
        root_cmd.insert((
            BackgroundColor(Color::srgba(0.0, 0.157, 0.290, 0.96)),
            BorderColor::all(Color::srgba(0.388, 0.906, 0.969, 0.92)),
        ));
    }

    root_cmd.with_children(|parent| {
        // ModernWindow dark tab-strip header bar
        if spec.chrome == RustFrameChrome::ModernWindow {
            let mut hdr = parent.spawn((
                RustFrameHeaderStrip,
                Node {
                    position_type: PositionType::Absolute,
                    left: Val::Px(9.65 * inv_ui),
                    top: Val::Px(26.0 * inv_ui),
                    width: Val::Px((w - 40.71).max(0.0) * inv_ui),
                    height: Val::Px(50.0 * inv_ui),
                    ..default()
                },
            ));
            if let Some(strip) = &art.header_strip {
                hdr.insert(ImageNode {
                    image: strip.clone(),
                    image_mode: NodeImageMode::Sliced(TextureSlicer {
                        border: BorderRect {
                            min_inset: Vec2::new(34.0, 35.0),
                            max_inset: Vec2::new(67.0, 11.0),
                        },
                        center_scale_mode: SliceScaleMode::Stretch,
                        sides_scale_mode: SliceScaleMode::Stretch,
                        max_corner_scale: inv_ui,
                    }),
                    ..default()
                });
            } else {
                hdr.insert(BackgroundColor(Color::srgba(0.0, 0.0, 0.0, 0.78)));
            }
        }

        // Title container
        let (tx, ty) = match spec.chrome {
            RustFrameChrome::DockedPanel => (19.0, 29.0),
            RustFrameChrome::ModernWindow => (28.0, 38.0),
        };
        parent
            .spawn((
                RustFrameTitleGroup {
                    last_title: upper_title.clone(),
                    last_inv_ui: inv_ui,
                },
                Node {
                    position_type: PositionType::Absolute,
                    left: Val::Px(tx * inv_ui),
                    top: Val::Px(ty * inv_ui),
                    ..default()
                },
            ))
            .with_children(|tp| {
                if !upper_title.is_empty() {
                    spawn_title_children(tp, spec.chrome, &upper_title, font_handle.clone(), inv_ui);
                }
            });

        // Header drag hit zone
        let drag_h = match spec.chrome {
            RustFrameChrome::DockedPanel => 62.0,
            RustFrameChrome::ModernWindow => 74.0,
        };
        parent.spawn((
            RustFrameDragZone {
                id: spec.id.clone(),
            },
            Node {
                position_type: PositionType::Absolute,
                left: Val::Px(0.0),
                top: Val::Px(0.0),
                width: Val::Px((w - 52.0).max(0.0) * inv_ui),
                height: Val::Px(drag_h * inv_ui),
                ..default()
            },
            Interaction::default(),
        ));

        // Close button (`btn_small` scaled 0.922 -> 36x36)
        parent
            .spawn((
                RustFrameCloseButton {
                    id: spec.id.clone(),
                    prev: Interaction::None,
                },
                Node {
                    position_type: PositionType::Absolute,
                    left: Val::Auto,
                    right: Val::Px(13.0 * inv_ui),
                    top: Val::Px(3.0 * inv_ui),
                    width: Val::Px(36.0 * inv_ui),
                    height: Val::Px(36.0 * inv_ui),
                    ..default()
                },
                FocusPolicy::Block,
                Interaction::default(),
                close_target(&spec.id),
            ))
            .with_children(|bp| {
                let frame_off = (36.0 - 26.7) * 0.5 * inv_ui;
                if let Some(frame_img) = &art.btn_frame {
                    bp.spawn((
                        RustFrameCloseVisual,
                        Node {
                            position_type: PositionType::Absolute,
                            left: Val::Px(frame_off),
                            top: Val::Px(frame_off),
                            width: Val::Px(26.7 * inv_ui),
                            height: Val::Px(26.7 * inv_ui),
                            ..default()
                        },
                        ImageNode::new(frame_img.clone()),
                    ));
                } else {
                    bp.spawn((
                        Node {
                            position_type: PositionType::Absolute,
                            left: Val::Px(frame_off),
                            top: Val::Px(frame_off),
                            width: Val::Px(26.7 * inv_ui),
                            height: Val::Px(26.7 * inv_ui),
                            border: UiRect::all(Val::Px(1.0 * inv_ui)),
                            ..default()
                        },
                        BackgroundColor(Color::srgba(0.05, 0.22, 0.35, 0.92)),
                        BorderColor::all(Color::srgba(0.39, 0.91, 0.97, 0.85)),
                    ));
                }

                let icon_off = (36.0 - 24.0) * 0.5 * inv_ui;
                if let Some(icon_img) = &art.btn_icon_x {
                    bp.spawn((
                        RustFrameCloseIcon,
                        Node {
                            position_type: PositionType::Absolute,
                            left: Val::Px(icon_off),
                            top: Val::Px(icon_off),
                            width: Val::Px(24.0 * inv_ui),
                            height: Val::Px(24.0 * inv_ui),
                            ..default()
                        },
                        ImageNode::new(icon_img.clone()),
                    ));
                }

                if let Some(hl_img) = &art.btn_highlight {
                    bp.spawn((
                        RustFrameCloseHighlight,
                        Node {
                            position_type: PositionType::Absolute,
                            left: Val::Px((36.0 - 18.4) * 0.5 * inv_ui),
                            top: Val::Px((36.0 - 20.3) * 0.5 * inv_ui),
                            width: Val::Px(18.4 * inv_ui),
                            height: Val::Px(20.3 * inv_ui),
                            ..default()
                        },
                        ImageNode {
                            image: hl_img.clone(),
                            color: Color::srgba(1.0, 1.0, 1.0, 0.0),
                            ..default()
                        },
                    ));
                }
            });
    });
}

fn spawn_title_children(
    parent: &mut ChildSpawnerCommands,
    chrome: RustFrameChrome,
    upper_title: &str,
    font_handle: Option<Handle<Font>>,
    inv_ui: f32,
) {
    let make_font = |size: f32| TextFont {
        font: font_handle
            .clone()
            .map(FontSource::Handle)
            .unwrap_or_default(),
        font_size: FontSize::Px(size * inv_ui),
        ..default()
    };

    match chrome {
        RustFrameChrome::DockedPanel => {
            // Subtle outer cyan edge glow matching SWTOR's crisp bold black title
            const GLOW_OFFSETS: &[(f32, f32, f32)] = &[
                (-1.0, 0.0, 0.16),
                (1.0, 0.0, 0.16),
                (0.0, -1.0, 0.16),
                (0.0, 1.0, 0.16),
            ];
            for &(ox, oy, alpha) in GLOW_OFFSETS {
                parent.spawn((
                    Text::new(upper_title),
                    make_font(22.0),
                    TextColor(Color::srgba(0.212, 0.706, 0.867, alpha)),
                    Node {
                        position_type: PositionType::Absolute,
                        left: Val::Px(ox * inv_ui),
                        top: Val::Px(oy * inv_ui),
                        ..default()
                    },
                ));
            }
            parent.spawn((
                Text::new(upper_title),
                make_font(22.0),
                TextColor(Color::BLACK),
            ));
        }
        RustFrameChrome::ModernWindow => {
            parent.spawn((
                Text::new(upper_title),
                make_font(18.0),
                TextColor(Color::srgb(0.910, 0.847, 0.627)), // #E8D8A0
            ));
        }
    }
}

// ---------------------------------------------------------------------------
// Direct .gfx / DDS & SWF DefineBitsLossless2 extractor (no Ruffle runtime)
// ---------------------------------------------------------------------------

/// Extracts the requested character bitmaps from a Scaleform `.gfx` movie in
/// `install` by resolving tag 1008 (`DefineSubImage`) + tag 1009
/// (`DefineExternalImage2`) `.dds` atlases via `fmt_swtor::gfx` and
/// `fmt_swtor::dds`, falling back to embedded `DefineBitsLossless2` (tag 36).
pub(crate) fn extract_gfx_regions_from_install(
    install: &tor_vfs::Install,
    gfx_path: &str,
    wanted_ids: &[u16],
) -> Result<HashMap<u16, (u32, u32, Vec<u8>)>, String> {
    let bytes = install
        .read(gfx_path)
        .ok_or_else(|| format!("missing archive entry {gfx_path}"))?
        .map_err(|e| format!("failed reading {gfx_path}: {e}"))?;

    let mut out = HashMap::new();
    if let Ok(movie) = fmt_swtor::gfx::read(&bytes) {
        let mut decoded_atlases: HashMap<String, fmt_swtor::dds::Decoded> = HashMap::new();
        for region in &movie.regions {
            if !wanted_ids.contains(&region.character) {
                continue;
            }
            let Some(img) = movie.image_of_region(region) else {
                continue;
            };
            if !decoded_atlases.contains_key(&img.file) {
                let dds_path = format!("/resources/gfx/gfx_production/{}", img.file);
                if let Some(Ok(dds_bytes)) = install.read(&dds_path)
                    && let Ok(decoded) = fmt_swtor::dds::read(&dds_bytes)
                {
                    decoded_atlases.insert(img.file.clone(), decoded);
                }
            }
            let Some(atlas) = decoded_atlases.get(&img.file) else {
                continue;
            };
            let rect = region.source.rounded();
            let cw = rect.width.max(0.0) as u32;
            let ch = rect.height.max(0.0) as u32;
            if cw == 0 || ch == 0 {
                continue;
            }
            let x0 = rect.x.max(0.0) as u32;
            let y0 = rect.y.max(0.0) as u32;
            let rgba = crop_rgba(atlas, x0, y0, cw, ch);
            out.insert(region.character, (cw, ch, rgba));
        }
    }

    if out.len() < wanted_ids.len()
        && let Ok(embedded) = extract_lossless2_bitmaps(&bytes, wanted_ids)
    {
        for (id, bmp) in embedded {
            out.entry(id).or_insert(bmp);
        }
    }

    Ok(out)
}

fn crop_rgba(atlas: &fmt_swtor::dds::Decoded, x0: u32, y0: u32, cw: u32, ch: u32) -> Vec<u8> {
    let mut out = vec![0u8; (cw as usize) * (ch as usize) * 4];
    for row in 0..ch {
        let sy = y0 + row;
        if sy >= atlas.height {
            break;
        }
        let dst_row = (row as usize) * (cw as usize) * 4;
        let src_row = (sy as usize) * (atlas.width as usize) * 4;
        let avail_w = atlas.width.saturating_sub(x0).min(cw) as usize;
        if avail_w > 0 {
            let src_start = src_row + (x0 as usize) * 4;
            out[dst_row..dst_row + avail_w * 4]
                .copy_from_slice(&atlas.rgba[src_start..src_start + avail_w * 4]);
        }
    }
    out
}

/// Extracts the requested `DefineBitsLossless2` (tag 36, format 5) bitmaps
/// from a `.gfx` (`CFX`/`GFX`) or `.swf` (`CWS`/`FWS`) byte slice as straight
/// RGBA8 pixels.
pub(crate) fn extract_lossless2_bitmaps(
    movie_bytes: &[u8],
    wanted_ids: &[u16],
) -> Result<HashMap<u16, (u32, u32, Vec<u8>)>, String> {
    let magic = movie_bytes.get(..3).ok_or("movie is empty")?;
    let rest = movie_bytes.get(8..).ok_or("movie header is short")?;
    let body = match magic {
        b"CFX" | b"CWS" => inflate_zlib(rest, MAX_INFLATED_BYTES)?,
        b"GFX" | b"FWS" => rest.to_vec(),
        _ => return Err("unsupported SWF/GFX magic".into()),
    };

    let first = *body.first().ok_or("movie body is empty")?;
    let nbits = usize::from(first >> 3);
    let header_end = (5 + 4 * nbits).div_ceil(8) + 4;
    if body.len() < header_end {
        return Err("SWF stage header truncated".into());
    }

    let mut out = HashMap::new();
    let mut at = header_end;
    while at + 2 <= body.len() {
        let hdr = u16::from_le_bytes([body[at], body[at + 1]]);
        at += 2;
        let code = hdr >> 6;
        let mut len = usize::from(hdr & 0x3F);
        if len == 0x3F {
            let lbytes = body.get(at..at + 4).ok_or("long tag header truncated")?;
            len = u32::from_le_bytes([lbytes[0], lbytes[1], lbytes[2], lbytes[3]]) as usize;
            at += 4;
        }
        let payload = body.get(at..at + len).ok_or("tag payload truncated")?;
        at += len;
        if code == 0 {
            break;
        }
        if code == 36 && payload.len() >= 7 {
            let cid = u16::from_le_bytes([payload[0], payload[1]]);
            if wanted_ids.contains(&cid) && payload[2] == 5 {
                let w = u32::from(u16::from_le_bytes([payload[3], payload[4]]));
                let h = u32::from(u16::from_le_bytes([payload[5], payload[6]]));
                let expected = (w as usize) * (h as usize) * 4;
                let argb = inflate_zlib(&payload[7..], expected + 64)?;
                if argb.len() >= expected {
                    let rgba = unpremultiply_argb_to_rgba(&argb[..expected]);
                    out.insert(cid, (w, h, rgba));
                    if out.len() == wanted_ids.len() {
                        break;
                    }
                }
            }
        }
    }
    Ok(out)
}

/// Converts SWF premultiplied `[A, R, G, B]` pixels to straight `[R, G, B, A]`.
pub(crate) fn unpremultiply_argb_to_rgba(argb: &[u8]) -> Vec<u8> {
    let mut rgba = Vec::with_capacity(argb.len());
    for px in argb.chunks_exact(4) {
        let a = px[0];
        if a == 0 {
            rgba.extend_from_slice(&[0, 0, 0, 0]);
        } else if a == 255 {
            rgba.extend_from_slice(&[px[1], px[2], px[3], 255]);
        } else {
            let au = u16::from(a);
            let half = au / 2;
            let r = ((u16::from(px[1]) * 255 + half) / au).min(255) as u8;
            let g = ((u16::from(px[2]) * 255 + half) / au).min(255) as u8;
            let b = ((u16::from(px[3]) * 255 + half) / au).min(255) as u8;
            rgba.extend_from_slice(&[r, g, b, a]);
        }
    }
    rgba
}

// ---------------------------------------------------------------------------
// Minimal self-contained RFC 1950 + RFC 1951 (zlib / DEFLATE) inflater
// ---------------------------------------------------------------------------

struct BitStream<'a> {
    data: &'a [u8],
    byte_pos: usize,
    bit_buf: u32,
    bit_cnt: u8,
}

impl<'a> BitStream<'a> {
    fn new(data: &'a [u8]) -> Self {
        Self {
            data,
            byte_pos: 0,
            bit_buf: 0,
            bit_cnt: 0,
        }
    }

    fn ensure(&mut self, n: u8) -> Result<(), String> {
        while self.bit_cnt < n {
            let b = *self.data.get(self.byte_pos).ok_or("unexpected EOF in deflate")?;
            self.byte_pos += 1;
            self.bit_buf |= u32::from(b) << self.bit_cnt;
            self.bit_cnt += 8;
        }
        Ok(())
    }

    fn read_bits(&mut self, n: u8) -> Result<u32, String> {
        if n == 0 {
            return Ok(0);
        }
        self.ensure(n)?;
        let val = self.bit_buf & ((1u32 << n) - 1);
        self.bit_buf >>= n;
        self.bit_cnt -= n;
        Ok(val)
    }

    fn align_byte(&mut self) {
        let drop = self.bit_cnt % 8;
        self.bit_buf >>= drop;
        self.bit_cnt -= drop;
    }

    fn read_aligned_u16(&mut self) -> Result<u16, String> {
        self.align_byte();
        let lo = self.read_bits(8)? as u16;
        let hi = self.read_bits(8)? as u16;
        Ok(lo | (hi << 8))
    }
}

struct HuffTree {
    counts: [u16; 16],
    symbols: Vec<u16>,
}

impl HuffTree {
    fn from_lengths(lengths: &[u8]) -> Result<Self, String> {
        let mut counts = [0u16; 16];
        for &l in lengths {
            if l > 15 {
                return Err("huffman code length > 15".into());
            }
            if l > 0 {
                counts[usize::from(l)] += 1;
            }
        }
        let mut offsets = [0u16; 16];
        let mut total = 0u16;
        for bits in 1..=15 {
            offsets[bits] = total;
            total += counts[bits];
        }
        let mut symbols = vec![0u16; usize::from(total)];
        for (sym, &len) in lengths.iter().enumerate() {
            if len > 0 {
                let idx = usize::from(offsets[usize::from(len)]);
                offsets[usize::from(len)] += 1;
                symbols[idx] = sym as u16;
            }
        }
        Ok(Self { counts, symbols })
    }

    fn decode(&self, bs: &mut BitStream<'_>) -> Result<u16, String> {
        let mut code = 0i32;
        let mut first = 0i32;
        let mut index = 0i32;
        for len in 1..=15 {
            code |= bs.read_bits(1)? as i32;
            let count = i32::from(self.counts[len]);
            if code - count < first {
                return Ok(self.symbols[(index + (code - first)) as usize]);
            }
            index += count;
            first += count;
            first <<= 1;
            code <<= 1;
        }
        Err("invalid huffman code".into())
    }
}

fn fixed_trees() -> Result<(HuffTree, HuffTree), String> {
    let mut lit_lens = [0u8; 288];
    lit_lens[..=143].fill(8);
    lit_lens[144..=255].fill(9);
    lit_lens[256..=279].fill(7);
    lit_lens[280..=287].fill(8);
    let dist_lens = [5u8; 32];
    Ok((
        HuffTree::from_lengths(&lit_lens)?,
        HuffTree::from_lengths(&dist_lens)?,
    ))
}

fn dynamic_trees(bs: &mut BitStream<'_>) -> Result<(HuffTree, HuffTree), String> {
    const CL_ORDER: [usize; 19] = [
        16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15,
    ];
    let hlit = bs.read_bits(5)? as usize + 257;
    let hdist = bs.read_bits(5)? as usize + 1;
    let hclen = bs.read_bits(4)? as usize + 4;

    let mut cl_lens = [0u8; 19];
    for i in 0..hclen {
        cl_lens[CL_ORDER[i]] = bs.read_bits(3)? as u8;
    }
    let cl_tree = HuffTree::from_lengths(&cl_lens)?;

    let total = hlit + hdist;
    let mut lens = Vec::with_capacity(total);
    while lens.len() < total {
        let sym = cl_tree.decode(bs)?;
        match sym {
            0..=15 => lens.push(sym as u8),
            16 => {
                let prev = *lens.last().ok_or("bad repeat code 16")?;
                let rep = bs.read_bits(2)? as usize + 3;
                lens.resize((lens.len() + rep).min(total), prev);
            }
            17 => {
                let rep = bs.read_bits(3)? as usize + 3;
                lens.resize((lens.len() + rep).min(total), 0);
            }
            18 => {
                let rep = bs.read_bits(7)? as usize + 11;
                lens.resize((lens.len() + rep).min(total), 0);
            }
            _ => return Err("bad code length symbol".into()),
        }
    }
    Ok((
        HuffTree::from_lengths(&lens[..hlit])?,
        HuffTree::from_lengths(&lens[hlit..])?,
    ))
}

fn inflate_zlib(zlib: &[u8], limit: usize) -> Result<Vec<u8>, String> {
    if zlib.len() < 6 {
        return Err("zlib stream too short".into());
    }
    let cmf = zlib[0];
    let flg = zlib[1];
    if (cmf & 0x0F) != 8 || ((u16::from(cmf) * 256 + u16::from(flg)) % 31) != 0 {
        return Err("invalid zlib header".into());
    }
    let start = if (flg & 0x20) != 0 { 6 } else { 2 };
    let mut bs = BitStream::new(zlib.get(start..).ok_or("zlib stream truncated")?);
    let mut out = Vec::new();

    const LEN_BASE: [u16; 29] = [
        3, 4, 5, 6, 7, 8, 9, 10, 11, 13, 15, 17, 19, 23, 27, 31, 35, 43, 51, 59, 67, 83, 99, 115,
        131, 163, 195, 227, 258,
    ];
    const LEN_EXTRA: [u8; 29] = [
        0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 2, 2, 2, 2, 3, 3, 3, 3, 4, 4, 4, 4, 5, 5, 5, 5, 0,
    ];
    const DIST_BASE: [u16; 30] = [
        1, 2, 3, 4, 5, 7, 9, 13, 17, 25, 33, 49, 65, 97, 129, 193, 257, 385, 513, 769, 1025, 1537,
        2049, 3073, 4097, 6145, 8193, 12289, 16385, 24577,
    ];
    const DIST_EXTRA: [u8; 30] = [
        0, 0, 0, 0, 1, 1, 2, 2, 3, 3, 4, 4, 5, 5, 6, 6, 7, 7, 8, 8, 9, 9, 10, 10, 11, 11, 12, 12,
        13, 13,
    ];

    loop {
        let bfinal = bs.read_bits(1)?;
        let btype = bs.read_bits(2)?;
        match btype {
            0 => {
                let len = usize::from(bs.read_aligned_u16()?);
                let nlen = usize::from(bs.read_aligned_u16()?);
                if len ^ 0xFFFF != nlen {
                    return Err("invalid stored block length".into());
                }
                if out.len() + len > limit {
                    return Err("inflated output exceeds limit".into());
                }
                for _ in 0..len {
                    out.push(bs.read_bits(8)? as u8);
                }
            }
            1 | 2 => {
                let (lit_tree, dist_tree) = if btype == 1 {
                    fixed_trees()?
                } else {
                    dynamic_trees(&mut bs)?
                };
                loop {
                    let sym = lit_tree.decode(&mut bs)?;
                    if sym < 256 {
                        if out.len() >= limit {
                            return Err("inflated output exceeds limit".into());
                        }
                        out.push(sym as u8);
                    } else if sym == 256 {
                        break;
                    } else {
                        let lidx = usize::from(sym - 257);
                        if lidx >= LEN_BASE.len() {
                            return Err("invalid length symbol".into());
                        }
                        let len =
                            usize::from(LEN_BASE[lidx]) + bs.read_bits(LEN_EXTRA[lidx])? as usize;
                        let didx = usize::from(dist_tree.decode(&mut bs)?);
                        if didx >= DIST_BASE.len() {
                            return Err("invalid distance symbol".into());
                        }
                        let dist =
                            usize::from(DIST_BASE[didx]) + bs.read_bits(DIST_EXTRA[didx])? as usize;
                        if dist == 0 || dist > out.len() {
                            return Err("invalid back-reference distance".into());
                        }
                        if out.len() + len > limit {
                            return Err("inflated output exceeds limit".into());
                        }
                        for _ in 0..len {
                            let b = out[out.len() - dist];
                            out.push(b);
                        }
                    }
                }
            }
            _ => return Err("reserved deflate block type".into()),
        }
        if bfinal != 0 {
            break;
        }
    }
    Ok(out)
}

// ---------------------------------------------------------------------------
// Unit tests
// ---------------------------------------------------------------------------

/// Tests of a window with a gamepad, on the layout that Bevy makes of its
/// nodes.
#[cfg(test)]
pub(crate) mod pad_tests {
    use std::collections::HashSet;

    use bevy::camera::{ComputedCameraValues, RenderTargetInfo};
    use bevy::input::mouse::{AccumulatedMouseMotion, AccumulatedMouseScroll};
    use bevy::ui::{CalculatedClip, IsDefaultUiCamera, UiGlobalTransform};

    use super::*;
    use crate::menu_focus::{Dir, MenuFocusPlugin, Reported};

    /// Lays the nodes out that `draw` spawns, on a screen of `size` pixels.
    pub(crate) fn drawn(size: UVec2, draw: impl FnOnce(&mut Commands)) -> App {
        let mut app = App::new();
        app.add_plugins((
            MinimalPlugins,
            AssetPlugin::default(),
            bevy::input::InputPlugin,
            ImagePlugin::default(),
            bevy::image::TextureAtlasPlugin,
            bevy::text::TextPlugin,
            bevy::ui::UiPlugin,
        ));
        app.world_mut().spawn((
            Camera {
                computed: ComputedCameraValues {
                    target_info: Some(RenderTargetInfo {
                        physical_size: size,
                        scale_factor: 1.0,
                    }),
                    ..default()
                },
                ..default()
            },
            IsDefaultUiCamera,
        ));
        // The font arrives as an asset, so the text has its size a little
        // later than its node.
        app.update();
        draw(&mut app.world_mut().commands());
        app.world_mut().flush();
        for _ in 0..4 {
            app.update();
        }
        app
    }

    /// Lays out what `draw` spawns, and gives the targets among it.
    pub(crate) fn laid_out(size: UVec2, draw: impl FnOnce(&mut Commands)) -> Vec<Reported> {
        let mut app = drawn(size, draw);
        let world = app.world_mut();
        world
            .query::<(
                &MenuTarget,
                &ComputedNode,
                &UiGlobalTransform,
                Option<&CalculatedClip>,
            )>()
            .iter(world)
            .map(|(target, node, at, clip)| Reported {
                target: target.clone(),
                rect: Rect::from_center_size(at.translation, node.size()),
                clip: clip.map(|c| c.clip),
            })
            .collect()
    }

    /// The parts of one window. Each has a name of its own and a size.
    pub(crate) fn parts_of(parts: &[Reported], window: &str) -> Vec<Reported> {
        let mine = |p: &&Reported| p.target.key.window == *window;
        let mine: Vec<Reported> = parts.iter().filter(mine).cloned().collect();
        let mut seen = HashSet::new();
        for part in &mine {
            let key = &part.target.key;
            assert!(seen.insert(key.clone()), "there are two of {key:?}");
            assert!(part.rect.size().min_element() > 0.0, "{key:?} has no size");
        }
        mine
    }

    /// The menu focus with one gamepad and one window.
    pub(crate) struct Pad {
        app: App,
        pad: Entity,
        window: String,
    }

    impl Pad {
        pub(crate) fn new(window: &str, parts: Vec<Reported>) -> Self {
            let mut app = App::new();
            app.init_resource::<AccumulatedMouseMotion>()
                .init_resource::<AccumulatedMouseScroll>()
                .init_resource::<ButtonInput<MouseButton>>()
                .init_resource::<Time<Real>>()
                .add_plugins(MenuFocusPlugin);
            let pad = app.world_mut().spawn(Gamepad::default()).id();
            let world = app.world_mut();
            world
                .resource_mut::<MenuWindows>()
                .open(OpenWindow::new(window));
            world.resource_mut::<MenuTargets>().report(window, parts);
            let window = window.to_string();
            let mut pad = Self { app, pad, window };
            // The first press only wakes the focus. This button does nothing.
            pad.tap(GamepadButton::Select);
            pad
        }

        pub(crate) fn tap(&mut self, button: GamepadButton) {
            for down in [true, false] {
                let mut pad = self.app.world_mut().get_mut::<Gamepad>(self.pad).unwrap();
                let buttons = pad.digital_mut();
                buttons.clear();
                if down {
                    buttons.press(button);
                } else {
                    buttons.release(button);
                }
                self.app.update();
            }
            let mut pad = self.app.world_mut().get_mut::<Gamepad>(self.pad).unwrap();
            pad.digital_mut().clear();
        }

        pub(crate) fn at(&self) -> Option<TargetId> {
            let focus = self.app.world().resource::<MenuFocus>();
            focus.target().map(|t| t.id.clone())
        }

        /// Where a direction leads from a target.
        pub(crate) fn go(&mut self, id: &TargetId, dir: Dir) -> Option<TargetId> {
            let key = TargetKey {
                window: self.window.as_str().into(),
                id: id.clone(),
            };
            self.app.world_mut().resource_mut::<MenuFocus>().go_to(key);
            self.tap(match dir {
                Dir::Up => GamepadButton::DPadUp,
                Dir::Down => GamepadButton::DPadDown,
                Dir::Left => GamepadButton::DPadLeft,
                Dir::Right => GamepadButton::DPadRight,
            });
            self.at()
        }
    }

    /// Fails unless the D-pad reaches every part of a window from the place
    /// where the focus starts. Gives that place.
    pub(crate) fn assert_all_reached(
        name: &str,
        window: &str,
        parts: &[Reported],
    ) -> Option<TargetId> {
        let mine = parts_of(parts, window);
        let all: HashSet<TargetId> = mine.iter().map(|p| p.target.key.id.clone()).collect();
        let mut pad = Pad::new(window, mine);
        let start = pad.at();
        let mut seen: HashSet<TargetId> = start.iter().cloned().collect();
        let mut open: Vec<TargetId> = start.iter().cloned().collect();
        while let Some(id) = open.pop() {
            for dir in Dir::ALL {
                if let Some(next) = pad.go(&id, dir)
                    && seen.insert(next.clone())
                {
                    open.push(next);
                }
            }
        }
        let missed: Vec<&TargetId> = all.difference(&seen).collect();
        assert!(missed.is_empty(), "{name}: the D-pad misses {missed:?}");
        start
    }

    #[test]
    fn a_list_or_question_belongs_to_its_window() {
        assert!(belongs_to("openhero_preferences", "openhero_preferences"));
        assert!(belongs_to(
            "openhero_preferences/Resolution",
            "openhero_preferences"
        ));
        assert!(!belongs_to(
            "openhero_preferences_2",
            "openhero_preferences"
        ));
        assert!(!belongs_to("openhero_load_game", "openhero_save_game"));
    }

    #[test]
    fn a_frame_has_a_target_on_its_close_button() {
        let spec = RustFrameSpec {
            width: 600.0,
            height: 400.0,
            ..crate::flash::preferences_ui::frame_spec(None)
        };
        let parts = laid_out(UVec2::new(1280, 720), |commands| {
            let art = RustWindowArt::default();
            let seen = Visibility::Inherited;
            spawn_frame(commands, &spec, [100.0, 50.0], 1, seen, &art, None, 1.0);
        });
        let parts = parts_of(&parts, &spec.id);
        assert_eq!(parts.len(), 1);
        assert_eq!(parts[0].target.key.id, TargetId::from("close"));
        assert_eq!(parts[0].rect.size(), Vec2::splat(36.0));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn adler32(data: &[u8]) -> u32 {
        let mut s1 = 1u32;
        let mut s2 = 0u32;
        for &b in data {
            s1 = (s1 + u32::from(b)) % 65521;
            s2 = (s2 + s1) % 65521;
        }
        (s2 << 16) | s1
    }

    fn zlib_stored(raw: &[u8]) -> Vec<u8> {
        let mut out = vec![0x78, 0x01, 0x01];
        let len = raw.len() as u16;
        let nlen = !len;
        out.extend_from_slice(&len.to_le_bytes());
        out.extend_from_slice(&nlen.to_le_bytes());
        out.extend_from_slice(raw);
        out.extend_from_slice(&adler32(raw).to_be_bytes());
        out
    }

    #[test]
    fn unpremultiply_handles_zero_half_and_full_alpha() {
        let argb = [
            0, 12, 34, 56, // transparent -> [0, 0, 0, 0]
            128, 64, 32, 16, // half alpha -> ~[128, 64, 32, 128]
            255, 10, 20, 30, // opaque -> [10, 20, 30, 255]
        ];
        let rgba = unpremultiply_argb_to_rgba(&argb);
        assert_eq!(&rgba[0..4], &[0, 0, 0, 0]);
        assert_eq!(rgba[7], 128);
        assert!((127..=128).contains(&rgba[4]));
        assert_eq!(&rgba[8..12], &[10, 20, 30, 255]);
    }

    #[test]
    fn extract_lossless2_decodes_uncompressed_swf_bitmap() {
        // 1x1 premultiplied ARGB (a=255, r=10, g=20, b=30)
        let z = zlib_stored(&[255, 10, 20, 30]);
        let mut tag_payload = Vec::new();
        tag_payload.extend_from_slice(&19u16.to_le_bytes());
        tag_payload.push(5); // fmt = ARGB32
        tag_payload.extend_from_slice(&1u16.to_le_bytes());
        tag_payload.extend_from_slice(&1u16.to_le_bytes());
        tag_payload.extend_from_slice(&z);

        let mut swf = Vec::new();
        swf.extend_from_slice(b"FWS");
        swf.push(11);
        swf.extend_from_slice(&0u32.to_le_bytes());
        // Minimal stage rect (nbits=0 -> 1 byte) + fps(2) + frames(2)
        swf.extend_from_slice(&[0x00, 0x00, 0x18, 0x01, 0x00]);
        // Tag 36 (long header)
        let hdr = (36u16 << 6) | 0x3F;
        swf.extend_from_slice(&hdr.to_le_bytes());
        swf.extend_from_slice(&(tag_payload.len() as u32).to_le_bytes());
        swf.extend_from_slice(&tag_payload);
        // End tag
        swf.extend_from_slice(&0u16.to_le_bytes());

        let bmps = extract_lossless2_bitmaps(&swf, &[19]).expect("decode");
        assert_eq!(bmps.get(&19), Some(&(1, 1, vec![10, 20, 30, 255])));
    }

    #[test]
    fn anchor_clamping_and_content_frac() {
        let mut frames = RustWindowFrames::default();
        frames.register(RustFrameSpec {
            id: "test_win".into(),
            title: "TEST".into(),
            chrome: RustFrameChrome::DockedPanel,
            width: 400.0,
            height: 300.0,
            anchor: RustFrameAnchor::Center,
            close_on_escape: true,
        });
        let stage = Vec2::new(1000.0, 800.0);
        frames.open("test_win", stage);
        assert_eq!(frames.outer_rect("test_win"), Some([300.0, 250.0, 700.0, 550.0]));

        let frac = frames
            .content_frac("test_win", stage, [18.0, 62.0, 26.0, 46.0])
            .expect("frac");
        assert!((frac[0] - 0.318).abs() < 1e-4);
        assert!((frac[1] - 0.390).abs() < 1e-4);
        assert!((frac[2] - 0.674).abs() < 1e-4);
        assert!((frac[3] - 0.630).abs() < 1e-4);

        frames.set_position("test_win", 900.0, -50.0, stage);
        assert_eq!(frames.outer_rect("test_win"), Some([600.0, 0.0, 1000.0, 300.0]));
    }

    #[test]
    fn focus_covers_point_and_escape_order() {
        let mut frames = RustWindowFrames::default();
        for (id, x, esc) in [("a", 10.0, true), ("b", 100.0, true), ("openhero_escape", 200.0, true)]
        {
            frames.register(RustFrameSpec {
                id: id.into(),
                title: id.into(),
                chrome: RustFrameChrome::DockedPanel,
                width: 300.0,
                height: 300.0,
                anchor: RustFrameAnchor::TopLeft(x, 10.0),
                close_on_escape: esc,
            });
        }
        let stage = Vec2::new(1920.0, 1080.0);
        frames.open("a", stage);
        frames.open("b", stage);
        assert!(frames.covers_point(Vec2::new(150.0, 100.0)));
        assert_eq!(frames.topmost_at(Vec2::new(150.0, 100.0)), Some("b"));

        frames.bring_to_front("a");
        assert_eq!(frames.topmost_at(Vec2::new(150.0, 100.0)), Some("a"));
        assert!(frames.content_z_index("a") > frames.content_z_index("b"));

        frames.open("openhero_escape", stage);
        assert_eq!(frames.content_z_index("openhero_escape"), 29);
        assert_eq!(frames.pop_topmost_escape().as_deref(), Some("openhero_escape"));
        assert_eq!(frames.pop_topmost_escape().as_deref(), Some("a"));
        assert_eq!(frames.pop_topmost_escape().as_deref(), Some("b"));
        assert_eq!(frames.pop_topmost_escape(), None);
    }

    #[test]
    fn live_tor_archives_decode_all_five_frame_bitmaps() {
        let root = std::path::Path::new(
            "/run/media/system/SSD2/Games/Steamlibrary/steamapps/common/Star Wars - The Old Republic",
        );
        if !root.exists() {
            return;
        }
        let install = tor_vfs::Install::open(root).expect("open SWTOR install");

        let containers = extract_gfx_regions_from_install(
            &install,
            CONTAINERS_GFX,
            &[BITMAP_WINDOW_BG, BITMAP_HEADER_STRIP],
        )
        .expect("decode containers bitmaps");
        let (w19, h19, rgba19) = containers.get(&BITMAP_WINDOW_BG).expect("bitmap 19");
        assert_eq!((*w19, *h19), (634, 727));
        assert!(rgba19.chunks_exact(4).any(|p| p[3] > 0));
        let (w186, h186, rgba186) = containers.get(&BITMAP_HEADER_STRIP).expect("bitmap 186");
        assert_eq!((*w186, *h186), (161, 50));
        assert!(rgba186.chunks_exact(4).any(|p| p[3] > 0));

        let buttons = extract_gfx_regions_from_install(
            &install,
            BUTTONS_GFX,
            &[BITMAP_BTN_FRAME, BITMAP_BTN_HIGHLIGHT],
        )
        .expect("decode buttons bitmaps");
        let (w28, h28, rgba28) = buttons.get(&BITMAP_BTN_FRAME).expect("bitmap 28");
        assert_eq!((*w28, *h28), (29, 29));
        assert!(rgba28.chunks_exact(4).any(|p| p[3] > 0));
        let (w18, h18, rgba18) = buttons.get(&BITMAP_BTN_HIGHLIGHT).expect("bitmap 18");
        assert_eq!((*w18, *h18), (20, 22));
        assert!(rgba18.chunks_exact(4).any(|p| p[3] > 0));

        let icons = extract_gfx_regions_from_install(&install, ICONS_GFX, &[BITMAP_BTN_ICON_X])
            .expect("decode icons bitmaps");
        let (w89, h89, rgba89) = icons.get(&BITMAP_BTN_ICON_X).expect("bitmap 89");
        assert_eq!((*w89, *h89), (26, 26));
        assert!(rgba89.chunks_exact(4).any(|p| p[3] > 0));
    }

    #[test]
    fn compact_window_bg_9slice_preserves_corners_and_compacts_center() {
        let (w, h) = (634u32, 727u32);
        let mut src = vec![0u8; (w * h * 4) as usize];
        // Tag top-left (0, 0), top-right (633, 0), bottom-left (0, 726), bottom-right (633, 726).
        src[0..4].copy_from_slice(&[1, 2, 3, 255]);
        let tr = ((633) * 4) as usize;
        src[tr..tr + 4].copy_from_slice(&[4, 5, 6, 255]);
        let bl = (726 * w * 4) as usize;
        src[bl..bl + 4].copy_from_slice(&[7, 8, 9, 255]);
        let br = ((726 * w + 633) * 4) as usize;
        src[br..br + 4].copy_from_slice(&[10, 11, 12, 255]);

        let (cw, ch, dst) = compact_window_bg_9slice(w, h, &src);
        assert_eq!((cw, ch), (240, 447));
        assert_eq!(&dst[0..4], &[1, 2, 3, 255]);
        let d_tr = (239 * 4) as usize;
        assert_eq!(&dst[d_tr..d_tr + 4], &[4, 5, 6, 255]);
        let d_bl = (446 * 240 * 4) as usize;
        assert_eq!(&dst[d_bl..d_bl + 4], &[7, 8, 9, 255]);
        let d_br = ((446 * 240 + 239) * 4) as usize;
        assert_eq!(&dst[d_br..d_br + 4], &[10, 11, 12, 255]);
    }

    #[test]
    fn modal_visibility_center_offset_and_set_size_recentering() {
        let mut frames = RustWindowFrames::default();
        frames.register(RustFrameSpec {
            id: "vendor".into(),
            title: "VENDOR".into(),
            chrome: RustFrameChrome::DockedPanel,
            width: 400.0,
            height: 400.0,
            anchor: RustFrameAnchor::CenterOffset(-200.0, 0.0),
            close_on_escape: true,
        });
        frames.register(RustFrameSpec {
            id: "openhero_escape".into(),
            title: "OPTIONS".into(),
            chrome: RustFrameChrome::DockedPanel,
            width: 280.0,
            height: 400.0,
            anchor: RustFrameAnchor::Center,
            close_on_escape: true,
        });
        let stage = Vec2::new(1920.0, 1080.0);
        frames.open("vendor", stage);
        let r0 = frames.outer_rect("vendor").expect("vendor rect");
        assert!((r0[0] - 560.0).abs() < 1e-3);

        // Resizing an unmoved CenterOffset window re-centers it around its offset.
        frames.set_size("vendor", 600.0, 500.0, stage);
        let r1 = frames.outer_rect("vendor").expect("vendor resized rect");
        assert!((r1[0] - 460.0).abs() < 1e-3);

        // Once user-moved, set_size keeps the dragged top-left (clamped to stage).
        frames.set_position("vendor", 120.0, 80.0, stage);
        frames.set_size("vendor", 500.0, 500.0, stage);
        let r2 = frames.outer_rect("vendor").expect("vendor moved rect");
        assert!((r2[0] - 120.0).abs() < 1e-3);
        assert!((r2[1] - 80.0).abs() < 1e-3);

        // During modal_open, hidden frames do not cover points while escape does.
        assert!(frames.covers_point_visible(Vec2::new(200.0, 200.0), false));
        assert!(!frames.covers_point_visible(Vec2::new(200.0, 200.0), true));
        frames.open("openhero_escape", stage);
        assert!(frames.covers_point_visible(Vec2::new(960.0, 540.0), true));
    }
}
