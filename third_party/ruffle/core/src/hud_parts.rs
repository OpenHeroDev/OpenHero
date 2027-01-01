//! The parts of the HUD that the player can switch off.

use crate::avm1::{Activation, ActivationIdentifier, Value};
use crate::context::UpdateContext;
use crate::display_object::{DisplayObject, TDisplayObject};
use crate::external::{avm1_get_obj, avm1_object_at_path};
use crate::string::AvmString;

/// The parts of the HUD that the player can move, such as the quickbars, with
/// the names that a preset has for them. SWTOR's layout manager lists them in
/// `m_layoutFrames`.
fn hud_parts<'gc>(activation: &mut Activation<'_, 'gc>) -> Vec<(String, DisplayObject<'gc>)> {
    let mut found = Vec::new();
    let Some(frames) = avm1_object_at_path(
        activation,
        "as.UI.Window.LayoutManager.LayoutManager.m_layoutManager.m_layoutFrames",
    ) else {
        return found;
    };
    let name_key = AvmString::new_utf8(activation.gc(), "m_bucketName");
    for i in 0..frames.length(activation).unwrap_or(0) {
        let Some(frame) = frames.get_element(activation, i).as_object(activation) else {
            continue;
        };
        let Ok(Value::String(name)) = frame.get(name_key, activation) else {
            continue;
        };
        let clip = avm1_get_obj(activation, frame, "m_window")
            .and_then(|window| avm1_get_obj(activation, window, "m_movieClip"))
            .and_then(|clip| clip.as_display_object());
        if let Some(clip) = clip {
            found.push((name.to_utf8_lossy().into_owned(), clip));
        }
    }
    found
}

/// The parts of the HUD that are shown now, by the names a preset has for them.
pub fn shown_hud_parts(context: &mut UpdateContext<'_>) -> Vec<String> {
    all_hud_parts(context)
        .into_iter()
        .filter(|(_, clip)| clip.visible())
        .map(|(name, _)| name)
        .collect()
}

/// Takes parts of the HUD out of sight.
pub fn hide_hud_parts(context: &mut UpdateContext<'_>, names: &[String]) {
    for (name, clip) in all_hud_parts(context) {
        if names.contains(&name) {
            clip.set_visible(context, false);
        }
    }
}

fn all_hud_parts<'gc>(context: &mut UpdateContext<'gc>) -> Vec<(String, DisplayObject<'gc>)> {
    let Some(base_clip) = context.stage.root_clip() else {
        return Vec::new();
    };
    let mut activation =
        Activation::from_nothing(context, ActivationIdentifier::root("[HudParts]"), base_clip);
    hud_parts(&mut activation)
}

#[cfg(test)]
mod tests;
