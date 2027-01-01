//! The sizes the player wants SWTOR's own windows at.
//!
//! SWTOR's window managers scale a window each time they lay it out
//! (`scaleWindow`): an interface unit takes `min(width / 1920, height / 1080)`
//! pixels, and never more than 1. The host hooks that call
//! ([`crate::external::install_readable_windows`]), and [`apply`] then gives the
//! window a scale of its own (`setWindowScale`) that makes it as large as
//! [`WindowSizes`] says.
//!
//! What a unit really takes on the screen is measured afterwards
//! ([`sized_windows`]), because the scale of a window can also come from the
//! player's interface scale and from the clips around it. When the measured
//! size is not the wanted one, the window is laid out once more with what was
//! measured.

use std::collections::BTreeMap;

use crate::avm1::{Activation, ActivationIdentifier, Error, ExecutionReason, Object, Value};
use crate::context::UpdateContext;
use crate::display_object::{BoundsMode, DisplayObject, TDisplayObject, TDisplayObjectContainer};
use crate::external::{
    SCREEN_SIZED_WINDOWS, avm1_get_obj, avm1_object_at_path, opened_window_name, window_raise,
};
use crate::string::AvmString;

/// How large the windows are to be, in percent. A window at 100% has one pixel
/// for each interface unit, as SWTOR draws it on a screen of 1920 by 1080.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct WindowSizes {
    /// Every window without a size of its own. `None` leaves those to SWTOR,
    /// except that they stay readable on a small screen ([`window_raise`]).
    pub all: Option<u32>,
    /// By SWTOR's name for the window, such as `LogWindow`.
    pub own: BTreeMap<String, u32>,
}

impl WindowSizes {
    fn wanted(&self, window: &str) -> Option<f64> {
        let percent = self.own.get(window).copied().or(self.all)?;
        Some(f64::from(percent) / 100.0)
    }
}

/// An open window of SWTOR's that the player can size.
#[derive(Debug, Clone, PartialEq)]
pub struct SizedWindow {
    /// SWTOR's name for it.
    pub name: String,
    /// Its close button's left, top, right and bottom edge, in the pixels of
    /// the picture.
    pub close: [f64; 4],
    /// The pixels that one of its units takes: now, while it has no size of its
    /// own, and at the most that the screen has room for.
    pub now: f64,
    pub usual: f64,
    pub most: f64,
}

/// What a unit of the window takes at a window scale of 1, once measured.
const UNIT: &str = "_ohUnit";
/// How often the window was laid out again because its size was not the wanted
/// one.
const TRIES: &str = "_ohSizeTries";
const MOST_TRIES: f64 = 3.0;
/// Whether the window was brought back to the screen since it got its size.
const BACK: &str = "_ohBroughtBack";

/// What a unit takes at a window scale of 1, for a window that has not been
/// measured: SWTOR's own shrink.
fn guessed_unit(stage: (f64, f64)) -> f64 {
    (stage.0 / 1920.0).min(stage.1 / 1080.0).min(1.0)
}

/// The window scale that a window gets, or `None` when SWTOR's own does. One
/// that is `wanted` pixels large for each unit gets that size, and any window is
/// kept on the screen. `unit` is what a unit takes at a window scale of 1, and
/// `size` the window's size in pixels at that scale.
fn scale_for(wanted: Option<f64>, unit: f64, size: (f64, f64), stage: (f64, f64)) -> Option<f64> {
    if !(size.0 > 0.0 && size.1 > 0.0) {
        return None;
    }
    let fits = (stage.0 / size.0).min(stage.1 / size.1);
    match wanted {
        Some(wanted) => Some((wanted / unit).min(fits)),
        None => (fits < 1.0).then_some(fits),
    }
}

fn number<'gc>(
    activation: &mut Activation<'_, 'gc>,
    object: Object<'gc>,
    name: &str,
) -> Option<f64> {
    let name = AvmString::new_utf8(activation.gc(), name);
    match object.get(name, activation) {
        Ok(Value::Number(n)) if n.is_finite() => Some(n),
        _ => None,
    }
}

fn set_number<'gc>(activation: &mut Activation<'_, 'gc>, object: Object<'gc>, name: &str, n: f64) {
    let name = AvmString::new_utf8(activation.gc(), name);
    let _ = object.set(name, Value::Number(n), activation);
}

/// The window's size on the screen as SWTOR's managers see it.
fn size_of<'gc>(
    activation: &mut Activation<'_, 'gc>,
    window: Object<'gc>,
) -> Result<(f64, f64), Error<'gc>> {
    let mut size = [0.0; 2];
    for (side, name) in size.iter_mut().zip(["getWidth", "getHeight"]) {
        let name = AvmString::new_utf8(activation.gc(), name);
        *side = window
            .call_method(name, &[], activation, ExecutionReason::Special)?
            .coerce_to_f64(activation)?;
    }
    Ok((size[0], size[1]))
}

fn stage_of(activation: &Activation<'_, '_>) -> (f64, f64) {
    let (width, height) = activation.context.stage.stage_size();
    (f64::from(width), f64::from(height))
}

/// Gives a window that is being laid out the size the player wants, and never
/// one larger than the screen. `false` leaves the size to SWTOR.
pub(crate) fn apply<'gc>(
    activation: &mut Activation<'_, 'gc>,
    window: Object<'gc>,
) -> Result<bool, Error<'gc>> {
    // A docked window takes the scale of the one it hangs from.
    if avm1_get_obj(activation, window, "m_windowDockedTo").is_some() {
        return Ok(false);
    }
    let Some(name) = opened_window_name(activation, window) else {
        return Ok(false);
    };
    let wanted = activation.context.stage.window_sizes().wanted(&name);
    let before = number(activation, window, "m_windowScale").unwrap_or(1.0);
    let set_scale = AvmString::new_utf8(activation.gc(), "setWindowScale");
    let special = ExecutionReason::Special;
    window.call_method(set_scale, &[Value::Number(1.0)], activation, special)?;
    let size = size_of(activation, window)?;
    let stage = stage_of(activation);
    let unit = number(activation, window, UNIT)
        .filter(|unit| *unit > 0.0)
        .unwrap_or_else(|| guessed_unit(stage));
    let scale = scale_for(wanted, unit, size, stage);
    window.call_method(
        set_scale,
        &[Value::Number(scale.unwrap_or(before))],
        activation,
        special,
    )?;
    Ok(scale.is_some())
}

/// Calls `each` for every window that a player opens and closes, by its name
/// (see [`opened_window_name`]).
pub(crate) fn for_each_window<'gc>(
    activation: &mut Activation<'_, 'gc>,
    mut each: impl FnMut(&mut Activation<'_, 'gc>, String, Object<'gc>),
) {
    let mut seen: Vec<Object<'gc>> = Vec::new();
    if let Some(list) = avm1_object_at_path(
        activation,
        "as.Loader.MainHudLoader.m_mainHudInstance._newWindows",
    ) {
        let key_name = AvmString::new_utf8(activation.gc(), "_ohWindowKey");
        for key in list.get_keys(activation, false) {
            let entry = list.get(key, activation).ok();
            if let Some(window) = entry.and_then(|v| v.as_object(activation))
                && let Ok(Value::String(name)) = window.get(key_name, activation)
            {
                seen.push(window);
                each(activation, name.to_utf8_lossy().into_owned(), window);
            }
        }
    }
    let Some(layouts) = avm1_object_at_path(
        activation,
        "as.UI.Window.LayoutManager.LayoutManager.m_layoutManager.m_movableWindowLayouts",
    ) else {
        return;
    };
    for key in layouts.get_keys(activation, false) {
        let name = key.to_utf8_lossy().into_owned();
        if SCREEN_SIZED_WINDOWS.contains(&name.as_str()) {
            continue;
        }
        let entry = layouts.get(key, activation).ok();
        if let Some(layout) = entry.and_then(|v| v.as_object(activation))
            && let Some(window) = avm1_get_obj(activation, layout, "m_window")
            && !seen.iter().any(|w| Object::ptr_eq(*w, window))
        {
            each(activation, name, window);
        }
    }
}

/// The frame inside a window's clip, which has the close button.
fn frame_of<'gc>(activation: &mut Activation<'_, 'gc>, window: Object<'gc>) -> Object<'gc> {
    avm1_get_obj(activation, window, "window")
        .filter(|frame| frame.as_display_object().is_some())
        .unwrap_or(window)
}

fn is_on_screen(clip: DisplayObject<'_>) -> bool {
    let mut at = Some(clip);
    while let Some(d) = at {
        if !d.visible() || d.alpha() < 0.05 {
            return false;
        }
        if d.as_stage().is_some() {
            return true;
        }
        at = d.parent();
    }
    false
}

/// The largest that a close button is, in interface units.
const CLOSE_BUTTON: std::ops::RangeInclusive<f64> = 6.0..=80.0;

/// The window's close button: the one its class knows, or else a clip near its
/// upper right corner that is called one.
fn close_button<'gc>(
    activation: &mut Activation<'_, 'gc>,
    frame: Object<'gc>,
) -> Option<DisplayObject<'gc>> {
    let content = avm1_get_obj(activation, frame, "content");
    for holder in [Some(frame), content].into_iter().flatten() {
        for name in ["btnClose", "closeBtn", "btn_close", "m_btnClose"] {
            if let Some(button) = avm1_get_obj(activation, holder, name)
                .and_then(|button| button.as_display_object())
                .filter(|button| is_on_screen(*button))
            {
                return Some(button);
            }
        }
    }
    fn look<'gc>(d: DisplayObject<'gc>, depth: usize) -> Option<DisplayObject<'gc>> {
        if depth > 6 || !d.visible() {
            return None;
        }
        if depth > 0
            && d.name()
                .is_some_and(|n| n.to_string().to_lowercase().contains("close"))
        {
            return Some(d);
        }
        let children = d.as_container()?;
        children
            .iter_render_list()
            .find_map(|child| look(child, depth + 1))
    }
    look(frame.as_display_object()?, 0).filter(|button| is_on_screen(*button))
}

/// The open windows that the player can size, as they are on the screen. A
/// window that did not get the size it was to have is laid out again.
pub fn sized_windows(context: &mut UpdateContext<'_>) -> Vec<SizedWindow> {
    let Some(base_clip) = context.stage.root_clip() else {
        return Vec::new();
    };
    let sizes = context.stage.window_sizes();
    let view = context.stage.view_matrix();
    let picture = context.renderer.viewport_dimensions();
    let scale_factor = picture.scale_factor;
    let view_size = (f64::from(picture.width), f64::from(picture.height));
    let mut activation = Activation::from_nothing(
        context,
        ActivationIdentifier::root("[SizedWindows]"),
        base_clip,
    );
    let activation = &mut activation;
    let stage = stage_of(activation);
    let edges = |d: DisplayObject<'_>| {
        let b = view * d.world_bounds(BoundsMode::Engine);
        [b.x_min, b.y_min, b.x_max, b.y_max].map(|n| n.to_pixels())
    };
    let mut found: Vec<(SizedWindow, [f64; 4], DisplayObject<'_>)> = Vec::new();
    let mut again: Vec<Object<'_>> = Vec::new();
    for_each_window(activation, |activation, name, window| {
        if avm1_get_obj(activation, window, "m_windowDockedTo").is_some() {
            return;
        }
        let frame = frame_of(activation, window);
        let Some(clip) = frame.as_display_object().filter(|clip| is_on_screen(*clip)) else {
            return;
        };
        let Ok(size) = size_of(activation, window) else {
            return;
        };
        // Its panels are still loading.
        if !(size.0 > 80.0 && size.1 > 60.0) {
            return;
        }
        let now = f64::from(clip.local_to_global_matrix().d);
        let scale = number(activation, window, "m_windowScale").unwrap_or(1.0);
        if !(now > 0.01 && scale > 0.01) {
            return;
        }
        let unit = now / scale;
        let most = now * (stage.0 / size.0).min(stage.1 / size.1);
        let raise = window_raise(stage, scale_factor, (size.0 / scale, size.1 / scale));
        let usual = sizes
            .all
            .map_or(unit * raise, |percent| f64::from(percent) / 100.0)
            .min(most);
        if let Some(wanted) = sizes.wanted(&name) {
            let off = (now / wanted.min(most) - 1.0).abs();
            let tries = number(activation, window, TRIES).unwrap_or(0.0);
            if off <= 0.01 {
                if tries > 0.0 {
                    set_number(activation, window, TRIES, 0.0);
                }
            } else if tries < MOST_TRIES {
                set_number(activation, window, TRIES, tries + 1.0);
                set_number(activation, window, UNIT, unit);
                again.push(window);
            } else if tries == MOST_TRIES {
                set_number(activation, window, TRIES, tries + 1.0);
                eprintln!(
                    "SWTOR HUD window {name}: wanted {wanted:.2} pixels for a unit and has {now:.2}, at a scale of {scale:.2} and {:.0} by {:.0} pixels",
                    size.0, size.1
                );
            }
        }
        let Some(close) = close_button(activation, frame) else {
            return;
        };
        let place = edges(close);
        if !CLOSE_BUTTON.contains(&((place[3] - place[1]) / now)) {
            return;
        }
        // A window that the player had moved can grow over the edge of the
        // screen. It goes back to where SWTOR opens it, so that its close button
        // and its bar can be reached.
        let [left, top, right, bottom] = place;
        let gone = left < 0.0 || top < 0.0 || right > view_size.0 || bottom > view_size.1;
        if gone && scale != 1.0 && number(activation, window, BACK).unwrap_or(0.0) == 0.0 {
            set_number(activation, window, BACK, 1.0);
            let set_offset = AvmString::new_utf8(activation.gc(), "setAnchorOffset");
            let _ = window.call_method(
                set_offset,
                &[Value::Number(0.0), Value::Number(0.0)],
                activation,
                ExecutionReason::Special,
            );
            again.push(window);
        }
        found.push((
            SizedWindow {
                name,
                close: place,
                now,
                usual,
                most,
            },
            edges(clip),
            close,
        ));
    });
    lay_out(activation, &again);

    // A window in front covers the bars of those behind it.
    let root: DisplayObject<'_> = activation.context.stage.into();
    let front = order_in(root, &found.iter().map(|f| f.2).collect::<Vec<_>>());
    let covered = |at: usize| {
        let [left, top, _, bottom] = found[at].0.close;
        // The middle of the bar, which is left of the button.
        let (x, y) = (left - 60.0, (top + bottom) / 2.0);
        (0..found.len()).any(|other| {
            let place = found[other].1;
            front[other] > front[at]
                && (place[0]..=place[2]).contains(&x)
                && (place[1]..=place[3]).contains(&y)
        })
    };
    (0..found.len())
        .filter(|at| !covered(*at))
        .map(|at| found[at].0.clone())
        .collect()
}

/// When each of `clips` is drawn: a higher number is drawn later, over the
/// others.
fn order_in<'gc>(root: DisplayObject<'gc>, clips: &[DisplayObject<'gc>]) -> Vec<usize> {
    fn walk<'gc>(
        d: DisplayObject<'gc>,
        clips: &[DisplayObject<'gc>],
        ways: &[Vec<DisplayObject<'gc>>],
        count: &mut usize,
        order: &mut [usize],
    ) {
        *count += 1;
        for (at, clip) in clips.iter().enumerate() {
            if DisplayObject::ptr_eq(d, *clip) {
                order[at] = *count;
            }
        }
        // Only the ways to the clips matter.
        if !ways
            .iter()
            .any(|way| way.iter().any(|w| DisplayObject::ptr_eq(*w, d)))
        {
            return;
        }
        if let Some(children) = d.as_container() {
            for child in children.iter_render_list() {
                walk(child, clips, ways, count, order);
            }
        }
    }
    let ways: Vec<Vec<DisplayObject<'gc>>> = clips
        .iter()
        .map(|clip| {
            let mut way = Vec::new();
            let mut at = clip.parent();
            while let Some(d) = at {
                way.push(d);
                at = d.parent();
            }
            way
        })
        .collect();
    let mut order = vec![0; clips.len()];
    walk(root, clips, &ways, &mut 0, &mut order);
    order
}

/// Has SWTOR's window manager lay these windows out again.
fn lay_out<'gc>(activation: &mut Activation<'_, 'gc>, windows: &[Object<'gc>]) {
    if windows.is_empty() {
        return;
    }
    let special = ExecutionReason::Special;
    let get_manager = AvmString::new_utf8(activation.gc(), "getWindowManager");
    let Some(manager) = avm1_object_at_path(activation, "as.UI.Window.WindowManager.WindowManager")
        .and_then(|class| {
            class
                .call_method(get_manager, &[], activation, special)
                .ok()
        })
        .and_then(|v| v.as_object(activation))
    else {
        return;
    };
    let lay_out = AvmString::new_utf8(activation.gc(), "layoutWindow");
    for window in windows {
        let _ = manager.call_method(lay_out, &[Value::Object(*window)], activation, special);
    }
}

/// Has every open window laid out again, for new [`WindowSizes`].
pub fn lay_out_again(context: &mut UpdateContext<'_>) {
    let Some(base_clip) = context.stage.root_clip() else {
        return;
    };
    let mut activation = Activation::from_nothing(
        context,
        ActivationIdentifier::root("[LayOutWindows]"),
        base_clip,
    );
    let activation = &mut activation;
    let mut open = Vec::new();
    for_each_window(activation, |activation, _, window| {
        set_number(activation, window, TRIES, 0.0);
        set_number(activation, window, BACK, 0.0);
        let frame = frame_of(activation, window);
        if frame.as_display_object().is_some_and(is_on_screen) {
            open.push(window);
        }
    });
    lay_out(activation, &open);
}

#[cfg(test)]
pub(crate) mod tests;
