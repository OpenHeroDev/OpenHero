use crate::avm1::activation::Activation;
use crate::avm1::error::Error;
use crate::avm1::property_decl::{DeclContext, StaticDeclarations};
use crate::avm1::{Object, Value};
use crate::avm1_stub;

const OBJECT_DECLS: StaticDeclarations = declare_static_properties! {
    "show" => method(show_mouse; DONT_DELETE | DONT_ENUM | READ_ONLY);
    "hide" => method(hide_mouse; DONT_DELETE | DONT_ENUM | READ_ONLY);
    "setTrailer" => method(set_trailer; DONT_DELETE | DONT_ENUM | READ_ONLY);
    "setTrailerPosition" => method(set_trailer_position; DONT_DELETE | DONT_ENUM | READ_ONLY);
    "setTrailerMode" => method(set_trailer_mode; DONT_DELETE | DONT_ENUM | READ_ONLY);
    "getTopMostEntity" => method(get_top_most_entity; DONT_DELETE | DONT_ENUM | READ_ONLY);
};

/// Scaleform's `Mouse.getTopMostEntity()`: the topmost clip under the
/// mouse that takes mouse events, `undefined` when there is none. Clips
/// marked `hitTestDisable` (and what they hold) are passed over, as
/// Scaleform does: the icon a drag carries under the cursor is one. SWTOR's
/// drag and drop (`as.Dragger`) finds the drop target with it.
fn get_top_most_entity<'gc>(
    activation: &mut Activation<'_, 'gc>,
    _this: Object<'gc>,
    _args: &[Value<'gc>],
) -> Result<Value<'gc>, Error<'gc>> {
    use crate::display_object::TDisplayObject as _;
    let found = top_most_entity(activation);
    Ok(found.map_or(Value::Undefined, |d| d.object1_or_undef()))
}

/// What [`get_top_most_entity`] answers, as a display object.
pub(crate) fn top_most_entity<'gc>(
    activation: &mut Activation<'_, 'gc>,
) -> Option<crate::display_object::DisplayObject<'gc>> {
    use crate::display_object::{TDisplayObject as _, TInteractiveObject as _};
    let disable = crate::string::AvmString::new_utf8(activation.gc(), "hitTestDisable");
    let version = activation.swf_version();
    let mut hidden = Vec::new();
    // The icon SWTOR's dragger carries under the cursor.
    if let Some(cursor) =
        crate::external::avm1_object_at_path(activation, "as.Dragger.m_cursorIcon.m_movieClip")
            .and_then(|o| o.as_display_object())
        && cursor.visible()
    {
        cursor.set_visible(activation.context, false);
        hidden.push(cursor);
    }
    let mut found = None;
    for _ in 0..8 {
        let Some(picked) = crate::player::run_mouse_pick(activation.context, false) else {
            break;
        };
        let picked = picked.as_displayobject();
        let mut blocker = None;
        let mut at = Some(picked);
        while let Some(d) = at {
            if let Some(object) = d.object1()
                && object
                    .get(disable, activation)
                    .is_ok_and(|v| v.as_bool(version))
            {
                blocker = Some(d);
                break;
            }
            at = d.parent();
        }
        match blocker {
            Some(b) => {
                b.set_visible(activation.context, false);
                hidden.push(b);
            }
            None => {
                found = Some(picked);
                break;
            }
        }
    }
    for d in hidden {
        d.set_visible(activation.context, true);
    }
    found
}

pub fn create<'gc>(context: &mut DeclContext<'_, 'gc>) -> Object<'gc> {
    let mouse = Object::new(context.strings, Some(context.object_proto));
    context.define_properties_on(mouse, OBJECT_DECLS(context));
    mouse
}

pub fn show_mouse<'gc>(
    activation: &mut Activation<'_, 'gc>,
    _this: Object<'gc>,
    _args: &[Value<'gc>],
) -> Result<Value<'gc>, Error<'gc>> {
    let was_visible = activation.context.ui.mouse_visible();
    activation.context.ui.set_mouse_visible(true);
    Ok(if was_visible { 0 } else { 1 }.into())
}

pub fn hide_mouse<'gc>(
    activation: &mut Activation<'_, 'gc>,
    _this: Object<'gc>,
    _args: &[Value<'gc>],
) -> Result<Value<'gc>, Error<'gc>> {
    let was_visible = activation.context.ui.mouse_visible();
    activation.context.ui.set_mouse_visible(false);
    Ok(if was_visible { 0 } else { 1 }.into())
}

fn set_trailer<'gc>(
    activation: &mut Activation<'_, 'gc>,
    _this: Object<'gc>,
    _args: &[Value<'gc>],
) -> Result<Value<'gc>, Error<'gc>> {
    avm1_stub!(activation, "Mouse", "setTrailer");
    Ok(Value::Undefined)
}

fn set_trailer_position<'gc>(
    activation: &mut Activation<'_, 'gc>,
    _this: Object<'gc>,
    _args: &[Value<'gc>],
) -> Result<Value<'gc>, Error<'gc>> {
    avm1_stub!(activation, "Mouse", "setTrailerPosition");
    Ok(Value::Undefined)
}

fn set_trailer_mode<'gc>(
    activation: &mut Activation<'_, 'gc>,
    _this: Object<'gc>,
    _args: &[Value<'gc>],
) -> Result<Value<'gc>, Error<'gc>> {
    avm1_stub!(activation, "Mouse", "setTrailerMode");
    Ok(Value::Undefined)
}
