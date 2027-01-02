//! The frames of OpenHero's own windows.
//!
//! A frame is a tree of Bevy nodes in the look of SWTOR's window frames. Its
//! art comes from [`super::retail_ui`]. This module keeps which frames are
//! open, their order and their places, and it handles dragging, the title and
//! the close button. What is inside a frame belongs to the window.

use std::collections::HashMap;

use bevy::ecs::system::SystemParam;
use bevy::prelude::*;
use bevy::ui::FocusPolicy;
use bevy::window::PrimaryWindow;

use super::GameUiFontBold;
use super::retail_ui::{Part, PointerState, RetailControl, RetailPart};
use super::size_bar::SizeRange;
use crate::menu_focus::{
    Layer, MenuFocus, MenuHand, MenuPointer, MenuPress, MenuScroll, MenuTarget, MenuTargets,
    MenuWindows, OpenWindow, ScrollBy, TargetId, TargetKey, WindowTraits,
};

// ---------------------------------------------------------------------------
// Public(crate) API contract
// ---------------------------------------------------------------------------

/// Which of SWTOR's window frames a window has.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum RustFrameChrome {
    /// The newer frame with a black title in a bright bar (`window_small`).
    DockedPanel,
    /// The newer frame with a strip for tabs (`window`).
    ModernWindow,
    /// The small frame of questions and of the Escape menu
    /// (`common_dialog_window`).
    Dialog,
    /// The older large frame (`StandardWindowFrame`).
    Standard,
}

/// Where a frame has its title, its close button and the bar that moves it, in
/// logical pixels.
struct FrameLook {
    part: Part,
    /// The left upper corner of the title, and the size of its letters. SWTOR's
    /// text fields have some room above their letters and Bevy's have none, so
    /// the corner is 2.4 pixels lower than that of SWTOR's field.
    title: Vec2,
    title_size: f32,
    /// The height of the bar at the top that moves the window.
    drag: f32,
    close: Part,
    /// How far the close button's hit area is from the right and the upper
    /// edge.
    close_at: Vec2,
}

/// The scale of a window's content without the rounding errors that come from
/// the window's place on the screen. Otherwise a window that moves would get a
/// slightly different scale in every frame, and would draw its content anew each
/// time.
pub(crate) fn steady(scale: f32) -> f32 {
    /// A step is so small that the content of a window as wide as a 4K screen
    /// changes by less than half a pixel.
    const STEPS: f32 = 8192.0;
    (scale * STEPS).round() / STEPS
}

/// The side of the hit area of every close button.
const CLOSE_SIDE: f32 = 36.0;

/// The strip for tabs: its left and upper edge, how much narrower it is than
/// the window, and its height.
const STRIP: [f32; 4] = [13.3, 32.0, 40.71, 50.0];

impl RustFrameChrome {
    fn look(self) -> FrameLook {
        match self {
            Self::DockedPanel => FrameLook {
                part: Part::FrameSmall,
                title: Vec2::new(21.9, 31.4),
                title_size: 22.0,
                drag: 62.0,
                close: Part::FrameClose,
                close_at: Vec2::new(13.0, 5.0),
            },
            Self::ModernWindow => FrameLook {
                part: Part::FrameLarge,
                title: Vec2::new(28.0, 40.4),
                title_size: 18.0,
                drag: 74.0,
                close: Part::FrameClose,
                close_at: Vec2::new(13.0, 4.5),
            },
            Self::Dialog => FrameLook {
                part: Part::FrameDialog,
                title: Vec2::new(12.0, 15.4),
                title_size: 16.0,
                drag: 34.0,
                close: Part::FrameCloseOld,
                close_at: Vec2::new(3.0, 2.5),
            },
            Self::Standard => FrameLook {
                part: Part::FrameStandard,
                title: Vec2::new(18.0, 27.4),
                title_size: 20.0,
                drag: 54.0,
                close: Part::FrameCloseOld,
                close_at: Vec2::new(0.0, 7.0),
            },
        }
    }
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
            let [x, y] = initial_pos(
                entry.spec.anchor,
                entry.spec.width,
                entry.spec.height,
                stage,
            );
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
    pub(crate) fn content_frac(&self, id: &str, stage: Vec2, insets: [f32; 4]) -> Option<[f32; 4]> {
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

/// The picture in the middle of the close button's hit area.
#[derive(Component)]
pub(crate) struct RustFrameCloseVisual;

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
        (
            &'static mut Node,
            &'static mut RetailPart,
            &'static mut RetailControl,
        ),
        (
            With<RustFrameCloseVisual>,
            Without<RustFrameRoot>,
            Without<RustFrameHeaderStrip>,
            Without<RustFrameDragZone>,
            Without<RustFrameCloseButton>,
            Without<RustFrameTitleGroup>,
        ),
    >,
}

/// The node of the close button's picture, in the middle of its hit area.
fn close_visual_node(part: Part, inv_ui: f32) -> Node {
    let size = part.natural_size();
    let edge = (Vec2::splat(CLOSE_SIDE) - size) * 0.5;
    Node {
        position_type: PositionType::Absolute,
        left: Val::Px(edge.x * inv_ui),
        top: Val::Px(edge.y * inv_ui),
        width: Val::Px(size.x * inv_ui),
        height: Val::Px(size.y * inv_ui),
        ..default()
    }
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
    overlay: Option<Res<super::Overlay>>,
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
        &mut RetailPart,
    )>,
    mut header_strips: Query<
        (&ChildOf, &mut Node, &mut RetailPart),
        (
            With<RustFrameHeaderStrip>,
            Without<RustFrameRoot>,
            Without<RustFrameDragZone>,
            Without<RustFrameCloseButton>,
            Without<RustFrameTitleGroup>,
            Without<RustFrameCloseVisual>,
        ),
    >,
    mut drag_zones: Query<
        (&ChildOf, &RustFrameDragZone, &mut Node, &Interaction),
        (
            Without<RustFrameRoot>,
            Without<RustFrameHeaderStrip>,
            Without<RustFrameCloseButton>,
            Without<RustFrameTitleGroup>,
            Without<RustFrameCloseVisual>,
        ),
    >,
    mut close: CloseLayerQueries,
    mut title_groups: Query<
        (Entity, &ChildOf, &mut RustFrameTitleGroup, &mut Node),
        (
            Without<RustFrameRoot>,
            Without<RustFrameHeaderStrip>,
            Without<RustFrameDragZone>,
            Without<RustFrameCloseButton>,
            Without<RustFrameCloseVisual>,
        ),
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
                initial_pos(
                    entry.spec.anchor,
                    entry.spec.width,
                    entry.spec.height,
                    stage,
                )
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
            && let Some(top_id) = frames
                .topmost_at_visible(cur, modal_open)
                .map(str::to_string)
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
        let pressed_now = *interaction == Interaction::Pressed && btn.prev != Interaction::Pressed;
        if pressed_now {
            crate::ui_sound::request("play_gui_interface_buttonclick");
        }
        if clicked {
            to_close.push(btn.id.clone());
        }
        btn.prev = *interaction;

        let pointer = Some(match *interaction {
            Interaction::Pressed => PointerState::Down,
            Interaction::Hovered => PointerState::Over,
            Interaction::None => PointerState::Up,
        });
        for child in children.iter() {
            if let Ok((mut node, mut part, mut control)) = close.visuals.get_mut(child) {
                if part.scale != inv_ui {
                    part.scale = inv_ui;
                    *node = close_visual_node(part.part, inv_ui);
                }
                if control.pointer != pointer {
                    control.pointer = pointer;
                }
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

    // Despawn closed frames and track which open frames already have entities.
    let mut existing: HashMap<String, Entity> = HashMap::new();
    for (entity, root, mut node, mut z, mut vis, _, mut part) in &mut roots {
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
            let mut to = node.clone();
            to.left = Val::Px(x * inv_ui);
            to.top = Val::Px(y * inv_ui);
            to.width = Val::Px(entry.spec.width * inv_ui);
            to.height = Val::Px(entry.spec.height * inv_ui);
            node.set_if_neq(to);
            let target_z = frames.content_z_index(&root.id) - 1;
            z.set_if_neq(GlobalZIndex(target_z));
        }
        if part.scale != inv_ui {
            part.scale = inv_ui;
        }
    }

    // Update child layout on existing frames.
    for (parent, mut node, mut part) in &mut header_strips {
        if let Ok((_, root, _, _, _, _, _)) = roots.get(parent.parent())
            && let Some(entry) = frames.entries.get(&root.id)
        {
            let [left, top, narrower, height] = STRIP;
            let mut to = node.clone();
            to.left = Val::Px(left * inv_ui);
            to.top = Val::Px(top * inv_ui);
            to.width = Val::Px((entry.spec.width - narrower).max(0.0) * inv_ui);
            to.height = Val::Px(height * inv_ui);
            node.set_if_neq(to);
            if part.scale != inv_ui {
                part.scale = inv_ui;
            }
        }
    }
    for (parent, _, mut node, _) in &mut drag_zones {
        if let Ok((_, root, _, _, _, _, _)) = roots.get(parent.parent())
            && let Some(entry) = frames.entries.get(&root.id)
        {
            let drag_h = root.chrome.look().drag;
            let mut to = node.clone();
            to.width = Val::Px((entry.spec.width - 52.0).max(0.0) * inv_ui);
            to.height = Val::Px(drag_h * inv_ui);
            node.set_if_neq(to);
        }
    }
    for (_, parent, btn, mut node, _, _) in &mut close.btns {
        if let Ok((_, root, _, _, _, _, _)) = roots.get(parent.parent())
            && frames.entries.contains_key(&btn.id)
        {
            let at = root.chrome.look().close_at;
            let mut to = node.clone();
            to.left = Val::Auto;
            to.right = Val::Px(at.x * inv_ui);
            to.top = Val::Px(at.y * inv_ui);
            to.width = Val::Px(CLOSE_SIDE * inv_ui);
            to.height = Val::Px(CLOSE_SIDE * inv_ui);
            node.set_if_neq(to);
        }
    }
    for (tg_entity, parent, mut tg, mut tnode) in &mut title_groups {
        if let Ok((_, root, _, _, _, _, _)) = roots.get(parent.parent())
            && let Some(entry) = frames.entries.get(&root.id)
        {
            let at = root.chrome.look().title;
            let mut to = tnode.clone();
            to.left = Val::Px(at.x * inv_ui);
            to.top = Val::Px(at.y * inv_ui);
            tnode.set_if_neq(to);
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
            let width = px((right - left - STRIP[2]).max(0.0));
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
    font_handle: Option<Handle<Font>>,
    inv_ui: f32,
) {
    let w = spec.width;
    let h = spec.height;
    let upper_title = spec.title.to_uppercase();
    let look = spec.chrome.look();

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

    // The colour shows only while there is no art.
    root_cmd.insert((
        RetailPart::new(look.part, inv_ui),
        BackgroundColor(Color::srgba(0.0, 0.157, 0.290, 0.96)),
    ));

    root_cmd.with_children(|parent| {
        // ModernWindow dark tab-strip header bar
        if spec.chrome == RustFrameChrome::ModernWindow {
            let [left, top, narrower, height] = STRIP;
            parent.spawn((
                RustFrameHeaderStrip,
                Node {
                    position_type: PositionType::Absolute,
                    left: Val::Px(left * inv_ui),
                    top: Val::Px(top * inv_ui),
                    width: Val::Px((w - narrower).max(0.0) * inv_ui),
                    height: Val::Px(height * inv_ui),
                    ..default()
                },
                RetailPart::new(Part::FrameTabStrip, inv_ui),
                BackgroundColor(Color::srgba(0.0, 0.0, 0.0, 0.78)),
            ));
        }

        // Title container
        parent
            .spawn((
                RustFrameTitleGroup {
                    last_title: upper_title.clone(),
                    last_inv_ui: inv_ui,
                },
                Node {
                    position_type: PositionType::Absolute,
                    left: Val::Px(look.title.x * inv_ui),
                    top: Val::Px(look.title.y * inv_ui),
                    ..default()
                },
            ))
            .with_children(|tp| {
                if !upper_title.is_empty() {
                    spawn_title_children(
                        tp,
                        spec.chrome,
                        &upper_title,
                        font_handle.clone(),
                        inv_ui,
                    );
                }
            });

        // Header drag hit zone
        parent.spawn((
            RustFrameDragZone {
                id: spec.id.clone(),
            },
            Node {
                position_type: PositionType::Absolute,
                left: Val::Px(0.0),
                top: Val::Px(0.0),
                width: Val::Px((w - 52.0).max(0.0) * inv_ui),
                height: Val::Px(look.drag * inv_ui),
                ..default()
            },
            Interaction::default(),
        ));

        // Close button
        parent
            .spawn((
                RustFrameCloseButton {
                    id: spec.id.clone(),
                    prev: Interaction::None,
                },
                Node {
                    position_type: PositionType::Absolute,
                    left: Val::Auto,
                    right: Val::Px(look.close_at.x * inv_ui),
                    top: Val::Px(look.close_at.y * inv_ui),
                    width: Val::Px(CLOSE_SIDE * inv_ui),
                    height: Val::Px(CLOSE_SIDE * inv_ui),
                    ..default()
                },
                FocusPolicy::Block,
                Interaction::default(),
                close_target(&spec.id),
            ))
            .with_child((
                RustFrameCloseVisual,
                close_visual_node(look.close, inv_ui),
                RetailPart::new(look.close, inv_ui),
                RetailControl {
                    pointer: Some(PointerState::Up),
                    ..default()
                },
                BackgroundColor(Color::srgba(0.05, 0.22, 0.35, 0.92)),
            ));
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

    let size = chrome.look().title_size;
    match chrome {
        RustFrameChrome::DockedPanel | RustFrameChrome::Dialog | RustFrameChrome::Standard => {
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
                    make_font(size),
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
                make_font(size),
                TextColor(Color::BLACK),
            ));
        }
        RustFrameChrome::ModernWindow => {
            parent.spawn((
                Text::new(upper_title),
                make_font(size),
                TextColor(Color::srgb(0.910, 0.847, 0.627)), // #E8D8A0
            ));
        }
    }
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
            let seen = Visibility::Inherited;
            spawn_frame(commands, &spec, [100.0, 50.0], 1, seen, None, 1.0);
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
        assert_eq!(
            frames.outer_rect("test_win"),
            Some([300.0, 250.0, 700.0, 550.0])
        );

        let frac = frames
            .content_frac("test_win", stage, [18.0, 62.0, 26.0, 46.0])
            .expect("frac");
        assert!((frac[0] - 0.318).abs() < 1e-4);
        assert!((frac[1] - 0.390).abs() < 1e-4);
        assert!((frac[2] - 0.674).abs() < 1e-4);
        assert!((frac[3] - 0.630).abs() < 1e-4);

        frames.set_position("test_win", 900.0, -50.0, stage);
        assert_eq!(
            frames.outer_rect("test_win"),
            Some([600.0, 0.0, 1000.0, 300.0])
        );
    }

    #[test]
    fn focus_covers_point_and_escape_order() {
        let mut frames = RustWindowFrames::default();
        for (id, x, esc) in [
            ("a", 10.0, true),
            ("b", 100.0, true),
            ("openhero_escape", 200.0, true),
        ] {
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
        assert_eq!(
            frames.pop_topmost_escape().as_deref(),
            Some("openhero_escape")
        );
        assert_eq!(frames.pop_topmost_escape().as_deref(), Some("a"));
        assert_eq!(frames.pop_topmost_escape().as_deref(), Some("b"));
        assert_eq!(frames.pop_topmost_escape(), None);
    }

    #[test]
    fn every_frame_keeps_its_bar_clear_of_the_inside() {
        use crate::flash::docks::insets;
        use crate::flash::game_windows::{ESCAPE_ID, VENDOR_ID};
        for (chrome, id) in [
            (RustFrameChrome::DockedPanel, "openhero_wardrobe"),
            (RustFrameChrome::Dialog, ESCAPE_ID),
            (RustFrameChrome::Standard, VENDOR_ID),
        ] {
            let look = chrome.look();
            let top = insets(id)[1];
            assert!(
                look.drag <= top,
                "{chrome:?}: the inside lies under the bar"
            );
            assert!(look.title.y + look.title_size <= top + 4.0, "{chrome:?}");
        }
    }

    #[test]
    fn a_window_keeps_its_scale_while_it_moves() {
        let stage = Vec2::new(2194.29, 1158.29);
        let mut frames = RustWindowFrames::default();
        frames.register(RustFrameSpec {
            id: "moved".into(),
            title: "MOVED".into(),
            chrome: RustFrameChrome::DockedPanel,
            width: 713.7,
            height: 519.3,
            anchor: RustFrameAnchor::Center,
            close_on_escape: true,
        });
        frames.open("moved", stage);
        let mut scales = std::collections::HashSet::new();
        for step in 0..400 {
            let at = step as f32;
            frames.set_position("moved", at * 1.37, at * 0.71, stage);
            let place = frames.content_frac("moved", stage, [20.0; 4]).unwrap();
            let width = (place[2] - place[0]) * stage.x;
            scales.insert(steady(width / 640.0).to_bits());
        }
        assert_eq!(scales.len(), 1);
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
