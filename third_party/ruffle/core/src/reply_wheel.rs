//! The replies of a conversation that SWTOR's interface shows, on a wheel
//! ([`find`]) or in a list ([`dress_replies`]).

use crate::avm1::{Activation, ActivationIdentifier, Object, Value};
use crate::context::UpdateContext;
use crate::display_object::{
    BoundsMode, DisplayObject, TDisplayObject, TDisplayObjectContainer, TInteractiveObject,
};
use crate::external::{avm1_get_obj, avm1_object_at_path};
use crate::string::{AvmString, WString};
use ruffle_render::blend::ExtendedBlendMode;
use ruffle_render::matrix::Matrix;
use swf::{Color, ColorTransform, Fixed8, Point, Twips};

/// Deeper than any window of the interface.
const DEEPEST: usize = 48;
/// The least a button measures each way, in pixels.
const SMALLEST: f64 = 6.0;
/// More buttons than a wheel ever has.
const MOST: usize = 400;

/// Whether a click on it does something. A clip that only looks for the mouse
/// over it, as for a tooltip, does not count.
fn takes_clicks<'gc>(context: &mut UpdateContext<'gc>, d: DisplayObject<'gc>) -> bool {
    if let Some(clip) = d.as_movie_clip() {
        return clip.mouse_enabled() && clip.has_press_handler(context);
    }
    d.as_avm1_button().is_some() || d.as_edit_text().is_some_and(|text| text.is_editable())
}

/// Everything in `d` that takes clicks and is in sight.
fn collect<'gc>(
    context: &mut UpdateContext<'gc>,
    d: DisplayObject<'gc>,
    depth: usize,
    found: &mut Vec<DisplayObject<'gc>>,
) {
    if depth > DEEPEST || found.len() >= MOST || !d.visible() || d.alpha() < 0.05 {
        return;
    }
    if takes_clicks(context, d) {
        found.push(d);
    }
    if let Some(children) = d.as_container() {
        let children: Vec<_> = children.iter_render_list().collect();
        for child in children {
            collect(context, child, depth + 1, found);
        }
    }
}

fn edges(d: DisplayObject<'_>, view: Matrix) -> [f64; 4] {
    let b = view * d.world_bounds(BoundsMode::Engine);
    [b.x_min, b.y_min, b.x_max, b.y_max].map(|n| n.to_pixels())
}

/// SWTOR's reply wheel, in the pixels of the picture.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct ReplyWheel {
    /// The middle of its hollow, and its radius from there.
    pub round: Option<([f64; 2], f64)>,
    /// Its buttons, from top to bottom.
    pub buttons: Vec<[f64; 4]>,
}

/// The clip of the wheel that SWTOR shows for this many replies.
fn wheel_clip<'gc>(context: &mut UpdateContext<'gc>, replies: usize) -> Option<DisplayObject<'gc>> {
    let base_clip = context.stage.root_clip()?;
    let mut activation = Activation::from_nothing(
        context,
        ActivationIdentifier::root("[ReplyWheel]"),
        base_clip,
    );
    Some(wheel_of(&mut activation, replies)?.1)
}

/// The wheel that SWTOR shows for this many replies, and its clip. It has one for
/// up to two and one for three.
fn wheel_of<'gc>(
    activation: &mut Activation<'_, 'gc>,
    replies: usize,
) -> Option<(Object<'gc>, DisplayObject<'gc>)> {
    let class = avm1_object_at_path(activation, "as.UI.Window.Conversation.ConversationResponse")?;
    let window = avm1_get_obj(activation, class, "m_conversationResponse")?;
    let name = if replies >= 3 {
        "m_threeChoice"
    } else {
        "m_twoChoice"
    };
    let wheel = avm1_get_obj(activation, window, name)?;
    let clip = wheel.as_display_object().or_else(|| {
        // The clip inside a class of SWTOR's.
        ["m_movieClip", "m_clip", "m_mc", "movieClip", "_mc"]
            .into_iter()
            .find_map(|name| avm1_get_obj(activation, wheel, name)?.as_display_object())
    })?;
    Some((wheel, clip))
}

/// The middle of the hollow in the wheel's picture, in parts of its width and
/// height. SWTOR's two wheels have the same picture shape.
const HOLLOW: [f64; 2] = [0.4565, 0.4718];
/// The picture of the wheel itself. The clip around it reaches far beyond it.
const DISC: &str = "mc_background";

pub(crate) fn child<'gc>(d: DisplayObject<'gc>, name: &str) -> Option<DisplayObject<'gc>> {
    d.as_container()?
        .child_by_name(&WString::from_utf8(name), true)
}

/// Whether neither `d` nor anything around it is switched off.
fn in_sight(d: DisplayObject<'_>) -> bool {
    std::iter::successors(Some(d), |d| d.parent()).all(|d| d.visible())
}

/// The middle of the wheel's hollow, and half the width of the wheel.
fn round_of(wheel: DisplayObject<'_>, view: Matrix) -> Option<([f64; 2], f64)> {
    let [left, top, right, bottom] = edges(child(wheel, DISC)?, view);
    let (width, height) = (right - left, bottom - top);
    let middle = [left + HOLLOW[0] * width, top + HOLLOW[1] * height];
    (width >= SMALLEST).then_some((middle, width / 2.0))
}

/// The wheel that is up for this many replies. There is none while SWTOR shows a
/// list of them, which it also does for a few replies in some conversations.
pub fn find(context: &mut UpdateContext<'_>, replies: usize) -> Option<ReplyWheel> {
    let clip = wheel_clip(context, replies).filter(|clip| in_sight(*clip))?;
    let view = context.stage.view_matrix();
    let mut found = Vec::new();
    collect(context, clip, 0, &mut found);
    // A button can have parts that take clicks too. The outermost counts, but
    // not the wheel itself.
    let outer: Vec<DisplayObject<'_>> = found
        .into_iter()
        .filter(|d| !DisplayObject::ptr_eq(*d, clip))
        .collect();
    let mut buttons: Vec<[f64; 4]> = outer
        .iter()
        .filter(|d| {
            let mut around = d.parent();
            while let Some(p) = around {
                if outer.iter().any(|o| DisplayObject::ptr_eq(*o, p)) {
                    return false;
                }
                around = p.parent();
            }
            true
        })
        .map(|d| edges(*d, view))
        .filter(|[left, top, right, bottom]| right - left >= SMALLEST && bottom - top >= SMALLEST)
        .collect();
    buttons.sort_by(|a, b| (a[1] + a[3]).total_cmp(&(b[1] + b[3])));
    let round = round_of(clip, view);
    Some(ReplyWheel { round, buttons })
}

/// The wheel's buttons, from the first reply on.
const BUTTONS: [&str; 3] = ["mc_buttonOne", "mc_buttonTwo", "mc_buttonThree"];
/// What SWTOR's classes call the replies on the wheel.
const NUMBERS: [&str; 3] = ["One", "Two", "Three"];

/// The sign of a side of the Force. SWTOR has one for each.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SideSign {
    Light,
    Dark,
}

/// What [`dress_replies`] did and found.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Dressed {
    /// Something looks different now, so it has to be drawn again.
    pub changed: bool,
    /// The sign in the hollow.
    pub sign: Option<SideSign>,
    /// The mouse lies on a reply whose button has not noticed it.
    pub missed: bool,
}

/// Colours the reply that the mouse is on, and puts the sign of the light or the
/// dark side into the middle of the wheel's hollow.
///
/// `pieces` has the colour of each reply's piece of the wheel, which shows while
/// that is lit. A piece without one keeps SWTOR's own light. `words` is the colour
/// of the words. Without it they keep the one that SWTOR gives them. Each has red,
/// green and blue from 0 to 1.
///
/// The movie makes the lit piece anew each time, so this has to run whenever the
/// movie may have changed the replies.
pub fn dress_replies(
    context: &mut UpdateContext<'_>,
    pieces: &[Option<[f32; 3]>],
    words: Option<[f32; 3]>,
) -> Dressed {
    let Some(base_clip) = context.stage.root_clip() else {
        return Dressed::default();
    };
    let mut activation =
        Activation::from_nothing(context, ActivationIdentifier::root("[Replies]"), base_clip);
    let activation = &mut activation;
    // SWTOR shows a list in place of the wheel for more replies than that.
    let wheel = (pieces.len() <= BUTTONS.len())
        .then(|| wheel_of(activation, pieces.len()))
        .flatten()
        .filter(|(_, clip)| in_sight(*clip));
    let mut dressed = wheel.map_or_else(Dressed::default, |(_, clip)| center_sign(clip));
    for (i, piece) in pieces.iter().enumerate() {
        let looks = wheel
            .and_then(|(_, clip)| child(child(clip, BUTTONS[i])?, "m_buttonMC"))
            .and_then(|looks| looks.as_container());
        for look in looks.iter().flat_map(|looks| looks.iter_render_list()) {
            dressed.changed |= color_lit_piece(look, *piece);
        }
        let on_wheel = wheel.map(|(wheel, _)| wheel);
        dressed.changed |= color_words(activation, on_wheel, i, words).unwrap_or(false);
        dressed.missed |= misses_mouse(activation, on_wheel, i).unwrap_or(false);
    }
    dressed
}

/// The button and the text box that SWTOR's classes have for the reply `i`, on
/// `wheel` or in the list.
fn button_and_text<'gc>(
    activation: &mut Activation<'_, 'gc>,
    wheel: Option<Object<'gc>>,
    i: usize,
) -> Option<(Object<'gc>, Object<'gc>)> {
    if let Some(wheel) = wheel {
        let number = NUMBERS.get(i)?;
        let button = avm1_get_obj(activation, wheel, &format!("m_choice{number}Button"))?;
        let text = avm1_get_obj(activation, wheel, &format!("m_choice{number}Text"))?;
        return Some((button, text));
    }
    let class = avm1_object_at_path(
        activation,
        "as.UI.Window.Conversation.ExpandedConversationResponses",
    )?;
    let list = avm1_get_obj(activation, class, "m_expandedConversationResponses")?;
    let rows = avm1_get_obj(activation, list, "m_responses")?;
    let row = rows
        .get_element(activation, i as i32)
        .as_object(activation)?;
    Some((row, avm1_get_obj(activation, row, "m_txtbxLabel")?))
}

/// Whether SWTOR's button for a reply knows that the mouse is on it.
fn has_mouse<'gc>(activation: &mut Activation<'_, 'gc>, button: Object<'gc>) -> bool {
    let key = AvmString::new_utf8(activation.gc(), "m_mouseOver");
    matches!(button.get(key, activation), Ok(Value::Bool(true)))
}

/// Whether the mouse lies on the reply `i` and its button does not know about it.
/// The movie only looks for what is below the mouse when the mouse moves, and the
/// replies can come up below one that lies still.
fn misses_mouse<'gc>(
    activation: &mut Activation<'_, 'gc>,
    wheel: Option<Object<'gc>>,
    i: usize,
) -> Option<bool> {
    let (button, text) = button_and_text(activation, wheel, i)?;
    // On the wheel it is the box around the piece and its words.
    let place = match wheel {
        Some(wheel) => {
            let number = NUMBERS.get(i)?;
            avm1_get_obj(activation, wheel, &format!("m_choice{number}Hotspot"))?
        }
        None => avm1_get_obj(activation, text, "m_textField")?,
    };
    let place = place.as_display_object()?;
    let mouse = *activation.context.mouse_position;
    let below = in_sight(place) && place.world_bounds(BoundsMode::Engine).contains(mouse);
    Some(below && !has_mouse(activation, button))
}

/// Gives the words of the reply `i` this colour while the mouse is on the reply,
/// and SWTOR's own colour otherwise. Says whether it was not so before.
fn color_words<'gc>(
    activation: &mut Activation<'_, 'gc>,
    wheel: Option<Object<'gc>>,
    i: usize,
    color: Option<[f32; 3]>,
) -> Option<bool> {
    let (button, text) = button_and_text(activation, wheel, i)?;
    let field = avm1_get_obj(activation, text, "m_textField")?
        .as_display_object()?
        .as_edit_text()?;
    let pointed_at = has_mouse(activation, button);
    let color = color.filter(|_| pointed_at).map(|color| {
        let [r, g, b] = color.map(|c| (c * 255.0).round().clamp(0.0, 255.0) as u8);
        Color { r, g, b, a: 255 }
    });
    Some(field.set_letters_color(color))
}

/// SWTOR lights a piece with a white picture that is added to the wheel, for
/// every reply. This keeps the picture's shape and gives the wheel below it this
/// colour. Without a colour the piece has SWTOR's own light. The other looks of a
/// piece, such as the pressed one, are not added to the wheel and stay as they
/// are. Says whether it was not so before.
fn color_lit_piece(look: DisplayObject<'_>, color: Option<[f32; 3]>) -> bool {
    /// The lit piece goes dim and bright again. It keeps its colour when it is
    /// dim if it covers more of the wheel than SWTOR's own picture.
    const COVER: f32 = 1.35;
    /// The wheel's own lines make the colour a little darker.
    const BRIGHTER: f32 = 1.12;
    if !matches!(
        look.blend_mode(),
        ExtendedBlendMode::Add | ExtendedBlendMode::HardLight
    ) {
        return false;
    }
    let Some(color) = color else {
        // Only a piece that had a colour before needs a change.
        let colored = look.blend_mode() == ExtendedBlendMode::HardLight;
        if colored {
            look.set_blend_mode(ExtendedBlendMode::Add);
            look.set_color_transform(ColorTransform::IDENTITY);
            look.invalidate_cached_bitmap();
        }
        return colored;
    };
    let [r, g, b] = color.map(|c| (c * BRIGHTER * 255.0).round().clamp(0.0, 255.0) as i16);
    let wanted = ColorTransform {
        r_multiply: Fixed8::ZERO,
        g_multiply: Fixed8::ZERO,
        b_multiply: Fixed8::ZERO,
        a_multiply: Fixed8::from_f32(COVER),
        r_add: r,
        g_add: g,
        b_add: b,
        a_add: 0,
    };
    if look.blend_mode() == ExtendedBlendMode::HardLight && look.base().color_transform() == wanted
    {
        return false;
    }
    look.set_blend_mode(ExtendedBlendMode::HardLight);
    look.set_color_transform(wanted);
    look.invalidate_cached_bitmap();
    true
}

/// Puts the sign that the wheel's hollow has for a reply on the light or the dark
/// side into the hollow's middle. SWTOR has one place for it, which is the middle
/// of the wheel for two replies and right of the middle of the one for three.
fn center_sign(wheel: DisplayObject<'_>) -> Dressed {
    /// The least distance that counts, in pixels.
    const OFF: f64 = 0.5;
    let clip = wheel
        .parent()
        .and_then(|window| child(window, "mc_alignment"))
        .filter(|clip| clip.visible());
    let side = clip
        .and_then(|clip| clip.as_movie_clip()?.current_label())
        .and_then(|(label, _)| match label.to_string().as_str() {
            "lightside" => Some(SideSign::Light),
            "darkside" => Some(SideSign::Dark),
            _ => None,
        });
    // There is a see-through box below the picture, which is no measure for it.
    let picture = clip
        .and_then(|clip| clip.as_container())
        .and_then(|parts| parts.iter_render_list().last());
    let (Some(clip), Some(_), Some(picture)) = (clip, side, picture) else {
        return Dressed::default();
    };
    let here = Matrix::IDENTITY;
    let [left, top, right, bottom] = edges(picture, here);
    let mut dressed = Dressed {
        sign: side,
        ..Dressed::default()
    };
    if let Some(([x, y], _)) = round_of(wheel, here)
        && let Some(window) = clip.parent()
    {
        let (by_x, by_y) = (x - (left + right) / 2.0, y - (top + bottom) / 2.0);
        if by_x.hypot(by_y) > OFF {
            let point = |x, y| Point::new(Twips::from_pixels(x), Twips::from_pixels(y));
            let from = window.global_to_local(point(0.0, 0.0));
            let to = window.global_to_local(point(by_x, by_y));
            if let (Some(from), Some(to)) = (from, to) {
                clip.set_x(clip.x() + to.x - from.x);
                clip.set_y(clip.y() + to.y - from.y);
                dressed.changed = true;
            }
        }
    }
    dressed
}

/// What the wheel's clip is made of, for the log.
pub fn describe(context: &mut UpdateContext<'_>, replies: usize) -> Vec<String> {
    fn walk<'gc>(
        context: &mut UpdateContext<'gc>,
        d: DisplayObject<'gc>,
        view: Matrix,
        depth: usize,
        lines: &mut Vec<String>,
    ) {
        if lines.len() >= 80 || depth > 12 {
            return;
        }
        let [left, top, right, bottom] = edges(d, view).map(f64::round);
        let kind = if d.as_edit_text().is_some() {
            "text"
        } else if d.as_avm1_button().is_some() {
            "button"
        } else if d.as_movie_clip().is_some() {
            "clip"
        } else {
            "shape"
        };
        let says = d
            .as_edit_text()
            .map(|t| {
                format!(
                    " {:?}",
                    t.text().to_string().chars().take(40).collect::<String>()
                )
            })
            .unwrap_or_default();
        lines.push(format!(
            "{}{kind} {} {left},{top} to {right},{bottom}{}{}{says}",
            "  ".repeat(depth),
            d.name().map(|n| n.to_string()).unwrap_or_default(),
            if d.visible() { "" } else { " hidden" },
            if takes_clicks(context, d) {
                " clicks"
            } else {
                ""
            },
        ));
        if let Some(children) = d.as_container() {
            let children: Vec<_> = children.iter_render_list().collect();
            for child in children {
                walk(context, child, view, depth + 1, lines);
            }
        }
    }
    let view = context.stage.view_matrix();
    match wheel_clip(context, replies) {
        Some(clip) => {
            let mut lines = Vec::new();
            walk(context, clip, view, 0, &mut lines);
            lines
        }
        None => vec!["there is no such wheel".to_string()],
    }
}

#[cfg(test)]
mod tests;
