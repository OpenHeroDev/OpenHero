//! AVM1 procedural custom menu builder (`MenuBuilder`) for OpenHero.
//!
//! Builds, patches, toggles, and unmounts native SWTOR/CLIK windows inside
//! `_root.openheroMenuHost` using `ruffle_core::external::Value` so
//! `ruffle_core` requires zero new crate dependencies.

use crate::avm1::{
    Activation as Avm1Activation, ActivationIdentifier as Avm1ActivationIdentifier,
    ArrayBuilder as Avm1ArrayBuilder, Error as Avm1Error, ExecutionReason, FunctionObject,
    Object as Avm1Object, Value as Avm1Value,
};
use crate::context::UpdateContext;
use crate::display_object::{
    BoundsMode, DisplayObject, TDisplayObject, TDisplayObjectContainer, TInteractiveObject,
};
use crate::external::{Value, avm1_object_at_path};
use crate::string::AvmString;
use std::collections::BTreeMap;
use swf::Fixed8;

const HOST_NAME: &str = "openheroMenuHost";

// ---------------------------------------------------------------------------
// Value extraction helpers
// ---------------------------------------------------------------------------

fn obj_str<'a>(map: &'a BTreeMap<String, Value>, key: &str) -> Option<&'a str> {
    match map.get(key) {
        Some(Value::String(s)) => Some(s.as_str()),
        _ => None,
    }
}

fn obj_f64(map: &BTreeMap<String, Value>, key: &str) -> Option<f64> {
    match map.get(key) {
        Some(Value::Number(n)) if n.is_finite() => Some(*n),
        _ => None,
    }
}

fn obj_bool(map: &BTreeMap<String, Value>, key: &str) -> Option<bool> {
    match map.get(key) {
        Some(Value::Bool(b)) => Some(*b),
        _ => None,
    }
}

fn obj_u32(map: &BTreeMap<String, Value>, key: &str) -> Option<u32> {
    obj_f64(map, key).map(|n| n.max(0.0) as u32)
}

fn obj_map<'a>(map: &'a BTreeMap<String, Value>, key: &str) -> Option<&'a BTreeMap<String, Value>> {
    match map.get(key) {
        Some(Value::Object(m)) => Some(m),
        _ => None,
    }
}

fn obj_list<'a>(map: &'a BTreeMap<String, Value>, key: &str) -> Option<&'a [Value]> {
    match map.get(key) {
        Some(Value::List(l)) => Some(l.as_slice()),
        _ => None,
    }
}

fn obj_u32_list(map: &BTreeMap<String, Value>, key: &str) -> Vec<u32> {
    let Some(list) = obj_list(map, key) else {
        return Vec::new();
    };
    list.iter()
        .filter_map(|v| match v {
            Value::Number(n) if n.is_finite() => Some(n.max(0.0) as u32),
            _ => None,
        })
        .collect()
}

fn obj_i32(map: &BTreeMap<String, Value>, key: &str) -> Option<i32> {
    obj_f64(map, key).map(|n| n as i32)
}

fn value_to_avm1<'gc>(activation: &mut Avm1Activation<'_, 'gc>, value: &Value) -> Avm1Value<'gc> {
    value.clone().into_avm1_direct(activation)
}

// ---------------------------------------------------------------------------
// ExternalInterface event emission
// ---------------------------------------------------------------------------

fn emit_custom_event<'gc>(
    activation: &mut Avm1Activation<'_, 'gc>,
    menu_id: &str,
    widget_id: &str,
    event_kind: &str,
    payload: Avm1Value<'gc>,
) {
    if let Some(ext) = avm1_object_at_path(activation, "flash.external.ExternalInterface") {
        let call_k = AvmString::new_utf8(activation.gc(), "call");
        let cmd_k = AvmString::new_utf8(activation.gc(), "cmdOpenHeroCustomEvent");
        let menu_k = AvmString::new_utf8(activation.gc(), menu_id);
        let widget_k = AvmString::new_utf8(activation.gc(), widget_id);
        let kind_k = AvmString::new_utf8(activation.gc(), event_kind);
        let _ = ext.call_method(
            call_k,
            &[
                Avm1Value::String(cmd_k),
                Avm1Value::String(menu_k),
                Avm1Value::String(widget_k),
                Avm1Value::String(kind_k),
                payload,
            ],
            activation,
            ExecutionReason::Special,
        );
    }
}

fn emit_play_sound<'gc>(activation: &mut Avm1Activation<'_, 'gc>, sound: &str) {
    if sound.is_empty() {
        return;
    }
    if let Some(ext) = avm1_object_at_path(activation, "flash.external.ExternalInterface") {
        let call_k = AvmString::new_utf8(activation.gc(), "call");
        let cmd_k = AvmString::new_utf8(activation.gc(), "cmdPlaySound");
        let sound_k = AvmString::new_utf8(activation.gc(), sound);
        let _ = ext.call_method(
            call_k,
            &[Avm1Value::String(cmd_k), Avm1Value::String(sound_k)],
            activation,
            ExecutionReason::Special,
        );
    }
}

// ---------------------------------------------------------------------------
// Native AVM1 callback bridges
// ---------------------------------------------------------------------------

fn manifest_on_load_init<'gc>(
    activation: &mut Avm1Activation<'_, 'gc>,
    this: Avm1Object<'gc>,
    _args: &[Avm1Value<'gc>],
) -> Result<Avm1Value<'gc>, Avm1Error<'gc>> {
    if let Ok(host_val) = this.get(AvmString::new_utf8(activation.gc(), "__ohHost"), activation)
        && let Some(host) = host_val.as_object(activation)
    {
        let _ = host.set(
            AvmString::new_utf8(activation.gc(), "__ohManifestLoaded"),
            Avm1Value::Bool(true),
            activation,
        );
        let _ = host.set(
            AvmString::new_utf8(activation.gc(), "__ohManifestLoading"),
            Avm1Value::Bool(false),
            activation,
        );
    }
    Ok(Avm1Value::Undefined)
}

fn manifest_on_load_error<'gc>(
    activation: &mut Avm1Activation<'_, 'gc>,
    this: Avm1Object<'gc>,
    _args: &[Avm1Value<'gc>],
) -> Result<Avm1Value<'gc>, Avm1Error<'gc>> {
    if let Ok(host_val) = this.get(AvmString::new_utf8(activation.gc(), "__ohHost"), activation)
        && let Some(host) = host_val.as_object(activation)
    {
        let _ = host.set(
            AvmString::new_utf8(activation.gc(), "__ohManifestLoaded"),
            Avm1Value::Bool(false),
            activation,
        );
        let _ = host.set(
            AvmString::new_utf8(activation.gc(), "__ohManifestLoading"),
            Avm1Value::Bool(false),
            activation,
        );
    }
    Ok(Avm1Value::Undefined)
}

fn noop_press_handler<'gc>(
    _activation: &mut Avm1Activation<'_, 'gc>,
    _this: Avm1Object<'gc>,
    _args: &[Avm1Value<'gc>],
) -> Result<Avm1Value<'gc>, Avm1Error<'gc>> {
    Ok(Avm1Value::Undefined)
}

fn is_descendant_or_self<'gc>(
    dobj: DisplayObject<'gc>,
    ancestor: DisplayObject<'gc>,
) -> bool {
    let mut cur = Some(dobj);
    while let Some(node) = cur {
        if DisplayObject::ptr_eq(node, ancestor) {
            return true;
        }
        cur = node.parent();
    }
    false
}

fn clear_menu_focus<'gc>(activation: &mut Avm1Activation<'_, 'gc>, menu_obj: Avm1Object<'gc>) {
    let Some(menu_dobj) = menu_obj.as_display_object() else {
        return;
    };
    let Some(focused) = activation.context.focus_tracker.get() else {
        return;
    };
    if !is_descendant_or_self(focused.as_displayobject(), menu_dobj) {
        return;
    }
    if let Some(sel) = avm1_object_at_path(activation, "Selection") {
        let _ = sel.call_method(
            AvmString::new_utf8(activation.gc(), "setFocus"),
            &[Avm1Value::Null],
            activation,
            ExecutionReason::Special,
        );
    }
    if let Some(ext) = avm1_object_at_path(activation, "flash.external.ExternalInterface") {
        let _ = ext.call_method(
            AvmString::new_utf8(activation.gc(), "call"),
            &[
                Avm1Value::String(AvmString::new_utf8(activation.gc(), "cmdSetFocus")),
                Avm1Value::Bool(false),
            ],
            activation,
            ExecutionReason::Special,
        );
    }
}

fn close_open_dropdowns<'gc>(activation: &mut Avm1Activation<'_, 'gc>, menu_id: &str) {
    if menu_id.is_empty() {
        return;
    }
    let widgets = activation
        .context
        .external_interface
        .custom_menu_widgets_for(menu_id);
    for widget in widgets {
        let is_open = widget
            .get(AvmString::new_utf8(activation.gc(), "isOpen"), activation)
            .is_ok_and(|v| v.as_bool(activation.swf_version()));
        if is_open {
            let _ = widget.call_method(
                AvmString::new_utf8(activation.gc(), "close"),
                &[],
                activation,
                ExecutionReason::Special,
            );
        }
    }
}

fn titlebar_drag_press<'gc>(
    activation: &mut Avm1Activation<'_, 'gc>,
    this: Avm1Object<'gc>,
    _args: &[Avm1Value<'gc>],
) -> Result<Avm1Value<'gc>, Avm1Error<'gc>> {
    let menu_val = this.get(AvmString::new_utf8(activation.gc(), "__ohMenuClip"), activation)?;
    let Some(menu_obj) = menu_val.as_object(activation) else {
        return Ok(Avm1Value::Undefined);
    };
    let menu_id = menu_obj
        .get(AvmString::new_utf8(activation.gc(), "__ohMenuId"), activation)
        .ok()
        .and_then(|v| v.coerce_to_string(activation).ok())
        .map(|s| s.to_utf8_lossy().into_owned())
        .unwrap_or_default();
    close_open_dropdowns(activation, &menu_id);
    let w = menu_obj
        .get(AvmString::new_utf8(activation.gc(), "__ohWidth"), activation)
        .ok()
        .and_then(|v| v.coerce_to_f64(activation).ok())
        .unwrap_or(0.0);
    let h = menu_obj
        .get(AvmString::new_utf8(activation.gc(), "__ohHeight"), activation)
        .ok()
        .and_then(|v| v.coerce_to_f64(activation).ok())
        .unwrap_or(0.0);
    let (stage_w, stage_h) = activation.context.stage.stage_size();
    let max_x = (f64::from(stage_w) - w).max(0.0);
    let max_y = (f64::from(stage_h) - h).max(0.0);
    let _ = menu_obj.call_method(
        AvmString::new_utf8(activation.gc(), "startDrag"),
        &[
            Avm1Value::Bool(false),
            Avm1Value::Number(0.0),
            Avm1Value::Number(0.0),
            Avm1Value::Number(max_x),
            Avm1Value::Number(max_y),
        ],
        activation,
        ExecutionReason::Special,
    );
    Ok(Avm1Value::Undefined)
}

fn titlebar_drag_release<'gc>(
    activation: &mut Avm1Activation<'_, 'gc>,
    this: Avm1Object<'gc>,
    _args: &[Avm1Value<'gc>],
) -> Result<Avm1Value<'gc>, Avm1Error<'gc>> {
    let menu_val = this.get(AvmString::new_utf8(activation.gc(), "__ohMenuClip"), activation)?;
    let Some(menu_obj) = menu_val.as_object(activation) else {
        return Ok(Avm1Value::Undefined);
    };
    let _ = menu_obj.call_method(
        AvmString::new_utf8(activation.gc(), "stopDrag"),
        &[],
        activation,
        ExecutionReason::Special,
    );
    let menu_id = menu_obj
        .get(AvmString::new_utf8(activation.gc(), "__ohMenuId"), activation)
        .ok()
        .and_then(|v| v.coerce_to_string(activation).ok())
        .map(|s| s.to_utf8_lossy().into_owned())
        .unwrap_or_default();
    let x = menu_obj
        .get(AvmString::new_utf8(activation.gc(), "_x"), activation)
        .ok()
        .and_then(|v| v.coerce_to_f64(activation).ok())
        .unwrap_or(0.0);
    let y = menu_obj
        .get(AvmString::new_utf8(activation.gc(), "_y"), activation)
        .ok()
        .and_then(|v| v.coerce_to_f64(activation).ok())
        .unwrap_or(0.0);
    let payload = Avm1Object::new(
        &activation.context.strings,
        Some(activation.prototypes().object),
    );
    let _ = payload.set(
        AvmString::new_utf8(activation.gc(), "x"),
        Avm1Value::Number(x),
        activation,
    );
    let _ = payload.set(
        AvmString::new_utf8(activation.gc(), "y"),
        Avm1Value::Number(y),
        activation,
    );
    emit_custom_event(
        activation,
        &menu_id,
        "chrome",
        "moved",
        Avm1Value::Object(payload),
    );
    Ok(Avm1Value::Undefined)
}

fn widget_event_handler<'gc>(
    activation: &mut Avm1Activation<'_, 'gc>,
    this: Avm1Object<'gc>,
    args: &[Avm1Value<'gc>],
) -> Result<Avm1Value<'gc>, Avm1Error<'gc>> {
    let get_str = |act: &mut Avm1Activation<'_, 'gc>, obj: Avm1Object<'gc>, k: &str| {
        obj.get(AvmString::new_utf8(act.gc(), k), act)
            .ok()
            .and_then(|v| v.coerce_to_string(act).ok())
            .map(|s| s.to_utf8_lossy().into_owned())
            .unwrap_or_default()
    };

    let menu_id = get_str(activation, this, "__ohMenuId");
    let widget_id = get_str(activation, this, "__ohWidgetId");
    let event_kind = get_str(activation, this, "__ohEventKind");
    let sound = get_str(activation, this, "__ohSound");
    let payload_mode = get_str(activation, this, "__ohPayloadMode");

    if !sound.is_empty() {
        emit_play_sound(activation, &sound);
    }

    let target = this
        .get(AvmString::new_utf8(activation.gc(), "__ohTarget"), activation)
        .ok()
        .and_then(|v| v.as_object(activation));

    let payload = match payload_mode.as_str() {
        "selected" => {
            if let Some(t) = target {
                t.get(AvmString::new_utf8(activation.gc(), "selected"), activation)
                    .unwrap_or(Avm1Value::Bool(false))
            } else {
                Avm1Value::Null
            }
        }
        "value" => {
            if let Some(t) = target
                && t.get(
                    AvmString::new_utf8(activation.gc(), "getCurrentValue"),
                    activation,
                )
                .ok()
                .and_then(|v| v.as_object(activation))
                .is_some()
                && let Ok(val) = t.call_method(
                    AvmString::new_utf8(activation.gc(), "getCurrentValue"),
                    &[],
                    activation,
                    ExecutionReason::Special,
                )
                && !matches!(val, Avm1Value::Undefined | Avm1Value::Null)
            {
                val
            } else if let Some(arg0 @ Avm1Value::Number(_)) = args.first() {
                *arg0
            } else if let Some(t) = target {
                t.get(AvmString::new_utf8(activation.gc(), "value"), activation)
                    .unwrap_or(Avm1Value::Number(0.0))
            } else if let Some(arg0) = args.first() {
                *arg0
            } else {
                Avm1Value::Number(0.0)
            }
        }
        "selectedIndex" => {
            if let Some(arg0 @ Avm1Value::Number(_)) = args.first() {
                *arg0
            } else if let Some(t) = target {
                t.get(
                    AvmString::new_utf8(activation.gc(), "selectedIndex"),
                    activation,
                )
                .unwrap_or(Avm1Value::Number(0.0))
            } else {
                Avm1Value::Number(0.0)
            }
        }
        "event_index" => {
            if let Some(ev_obj) = args.first().and_then(|v| v.as_object(activation))
                && let Ok(idx_val) =
                    ev_obj.get(AvmString::new_utf8(activation.gc(), "index"), activation)
                && !matches!(idx_val, Avm1Value::Undefined | Avm1Value::Null)
            {
                idx_val
            } else if let Some(t) = target {
                t.get(
                    AvmString::new_utf8(activation.gc(), "selectedIndex"),
                    activation,
                )
                .unwrap_or(Avm1Value::Number(0.0))
            } else {
                Avm1Value::Number(0.0)
            }
        }
        "text" => {
            if let Some(t) = target {
                if let Ok(ti_val) = t.get(
                    AvmString::new_utf8(activation.gc(), "textInput"),
                    activation,
                ) && let Some(ti) = ti_val.as_object(activation)
                {
                    ti.get(AvmString::new_utf8(activation.gc(), "text"), activation)
                        .ok()
                        .filter(|v| !matches!(v, Avm1Value::Undefined | Avm1Value::Null))
                        .unwrap_or_else(|| {
                            Avm1Value::String(AvmString::new_utf8(activation.gc(), ""))
                        })
                } else {
                    t.get(AvmString::new_utf8(activation.gc(), "text"), activation)
                        .ok()
                        .filter(|v| !matches!(v, Avm1Value::Undefined | Avm1Value::Null))
                        .or_else(|| {
                            t.get(AvmString::new_utf8(activation.gc(), "label"), activation)
                                .ok()
                                .filter(|v| !matches!(v, Avm1Value::Undefined | Avm1Value::Null))
                        })
                        .unwrap_or_else(|| {
                            Avm1Value::String(AvmString::new_utf8(activation.gc(), ""))
                        })
                }
            } else {
                Avm1Value::String(AvmString::new_utf8(activation.gc(), ""))
            }
        }
        "arg0" => args.first().copied().unwrap_or(Avm1Value::Null),
        "radio_index" => this
            .get(
                AvmString::new_utf8(activation.gc(), "__ohRadioIndex"),
                activation,
            )
            .unwrap_or(Avm1Value::Number(0.0)),
        _ => Avm1Value::Null,
    };

    emit_custom_event(activation, &menu_id, &widget_id, &event_kind, payload);
    Ok(Avm1Value::Undefined)
}

fn set_listener_metadata<'gc>(
    activation: &mut Avm1Activation<'_, 'gc>,
    obj: Avm1Object<'gc>,
    menu_id: &str,
    widget_id: &str,
    event_kind: &str,
    payload_mode: &str,
    sound: Option<&str>,
    target: Option<Avm1Object<'gc>>,
) {
    let _ = obj.set(
        AvmString::new_utf8(activation.gc(), "__ohMenuId"),
        Avm1Value::String(AvmString::new_utf8(activation.gc(), menu_id)),
        activation,
    );
    let _ = obj.set(
        AvmString::new_utf8(activation.gc(), "__ohWidgetId"),
        Avm1Value::String(AvmString::new_utf8(activation.gc(), widget_id)),
        activation,
    );
    let _ = obj.set(
        AvmString::new_utf8(activation.gc(), "__ohEventKind"),
        Avm1Value::String(AvmString::new_utf8(activation.gc(), event_kind)),
        activation,
    );
    let _ = obj.set(
        AvmString::new_utf8(activation.gc(), "__ohPayloadMode"),
        Avm1Value::String(AvmString::new_utf8(activation.gc(), payload_mode)),
        activation,
    );
    if let Some(s) = sound {
        let _ = obj.set(
            AvmString::new_utf8(activation.gc(), "__ohSound"),
            Avm1Value::String(AvmString::new_utf8(activation.gc(), s)),
            activation,
        );
    }
    if let Some(t) = target {
        let _ = obj.set(
            AvmString::new_utf8(activation.gc(), "__ohTarget"),
            Avm1Value::Object(t),
            activation,
        );
    }
}

fn create_listener_object<'gc>(
    activation: &mut Avm1Activation<'_, 'gc>,
    menu_id: &str,
    widget_id: &str,
    event_kind: &str,
    payload_mode: &str,
    sound: Option<&str>,
    target: Option<Avm1Object<'gc>>,
) -> Avm1Object<'gc> {
    let listener = Avm1Object::new(
        &activation.context.strings,
        Some(activation.prototypes().object),
    );
    set_listener_metadata(
        activation,
        listener,
        menu_id,
        widget_id,
        event_kind,
        payload_mode,
        sound,
        target,
    );
    let fn_key = AvmString::new_utf8(activation.gc(), "Function");
    let fn_proto = activation.resolve_prototype([fn_key]);
    let handler_fn =
        FunctionObject::native(widget_event_handler).build(activation.strings(), fn_proto, None);
    for method_name in [
        "onEvent",
        "handleEvent",
        "click",
        "change",
        "select",
        "enter",
        "textInput",
        "itemChanged",
        "itemClick",
        "itemDoubleClick",
        "closeWindow",
    ] {
        let _ = listener.set(
            AvmString::new_utf8(activation.gc(), method_name),
            Avm1Value::Object(handler_fn),
            activation,
        );
    }
    listener
}

fn dropdown_open_wrapper<'gc>(
    activation: &mut Avm1Activation<'_, 'gc>,
    this: Avm1Object<'gc>,
    args: &[Avm1Value<'gc>],
) -> Result<Avm1Value<'gc>, Avm1Error<'gc>> {
    let res = this.call_method(
        AvmString::new_utf8(activation.gc(), "__ohOrigOpen"),
        args,
        activation,
        ExecutionReason::Special,
    );
    style_and_raise_dropdown_popup(activation, this);
    res
}

fn dropdown_list_validate_wrapper<'gc>(
    activation: &mut Avm1Activation<'_, 'gc>,
    this: Avm1Object<'gc>,
    args: &[Avm1Value<'gc>],
) -> Result<Avm1Value<'gc>, Avm1Error<'gc>> {
    let res = this.call_method(
        AvmString::new_utf8(activation.gc(), "__ohOrigValidateNow"),
        args,
        activation,
        ExecutionReason::Special,
    );
    sync_dropdown_backdrop(activation, this);
    res
}

fn dropdown_raise_popup_handler<'gc>(
    activation: &mut Avm1Activation<'_, 'gc>,
    this: Avm1Object<'gc>,
    _args: &[Avm1Value<'gc>],
) -> Result<Avm1Value<'gc>, Avm1Error<'gc>> {
    let Some(target) = this
        .get(AvmString::new_utf8(activation.gc(), "__ohTarget"), activation)
        .ok()
        .and_then(|v| v.as_object(activation))
    else {
        return Ok(Avm1Value::Undefined);
    };
    style_and_raise_dropdown_popup(activation, target);
    Ok(Avm1Value::Undefined)
}

fn compute_dropdown_popup_metrics<'gc>(
    activation: &mut Avm1Activation<'_, 'gc>,
    dropdown: Avm1Object<'gc>,
    pop_obj: Avm1Object<'gc>,
) -> (f64, f64, f64, f64) {
    let w = dropdown
        .get(
            AvmString::new_utf8(activation.gc(), "__ohDropdownWidth"),
            activation,
        )
        .ok()
        .and_then(|v| v.coerce_to_f64(activation).ok())
        .filter(|v| v.is_finite() && *v >= 40.0)
        .or_else(|| {
            dropdown
                .get(AvmString::new_utf8(activation.gc(), "_width"), activation)
                .ok()
                .and_then(|v| v.coerce_to_f64(activation).ok())
                .filter(|v| v.is_finite() && *v >= 40.0)
        })
        .unwrap_or(180.0);

    let btn_h = dropdown
        .get(
            AvmString::new_utf8(activation.gc(), "__ohDropdownBtnHeight"),
            activation,
        )
        .ok()
        .and_then(|v| v.coerce_to_f64(activation).ok())
        .filter(|v| v.is_finite() && *v >= 20.0)
        .unwrap_or(28.0);

    let dp_len = dropdown
        .get(
            AvmString::new_utf8(activation.gc(), "dataProvider"),
            activation,
        )
        .ok()
        .and_then(|v| v.as_object(activation))
        .and_then(|dp| {
            dp.get(AvmString::new_utf8(activation.gc(), "length"), activation)
                .ok()
                .and_then(|v| v.coerce_to_f64(activation).ok())
        })
        .filter(|v| v.is_finite() && *v >= 1.0)
        .or_else(|| {
            dropdown
                .get(
                    AvmString::new_utf8(activation.gc(), "__ohDropdownRowCount"),
                    activation,
                )
                .ok()
                .and_then(|v| v.coerce_to_f64(activation).ok())
                .filter(|v| v.is_finite() && *v >= 1.0)
        })
        .unwrap_or(1.0)
        .clamp(1.0, 10.0);

    let row_h = pop_obj
        .get(
            AvmString::new_utf8(activation.gc(), "_rowHeight"),
            activation,
        )
        .ok()
        .and_then(|v| v.coerce_to_f64(activation).ok())
        .filter(|v| v.is_finite() && *v >= 12.0)
        .or_else(|| {
            pop_obj
                .get(
                    AvmString::new_utf8(activation.gc(), "renderers"),
                    activation,
                )
                .ok()
                .and_then(|v| v.as_object(activation))
                .and_then(|arr| {
                    arr.get(AvmString::new_utf8(activation.gc(), "0"), activation)
                        .ok()
                        .and_then(|v| v.as_object(activation))
                })
                .and_then(|r0| {
                    r0.get(AvmString::new_utf8(activation.gc(), "_height"), activation)
                        .ok()
                        .and_then(|v| v.coerce_to_f64(activation).ok())
                })
                .filter(|v| v.is_finite() && *v >= 12.0)
        })
        .unwrap_or(24.0);

    let pad_top = pop_obj
        .get(
            AvmString::new_utf8(activation.gc(), "paddingTop"),
            activation,
        )
        .ok()
        .and_then(|v| v.coerce_to_f64(activation).ok())
        .filter(|v| v.is_finite() && *v >= 0.0)
        .unwrap_or(5.0);
    let pad_bot = pop_obj
        .get(
            AvmString::new_utf8(activation.gc(), "paddingBottom"),
            activation,
        )
        .ok()
        .and_then(|v| v.coerce_to_f64(activation).ok())
        .filter(|v| v.is_finite() && *v >= 0.0)
        .unwrap_or(5.0);
    let margin = pop_obj
        .get(AvmString::new_utf8(activation.gc(), "margin"), activation)
        .ok()
        .and_then(|v| v.coerce_to_f64(activation).ok())
        .filter(|v| v.is_finite() && *v >= 0.0)
        .unwrap_or(0.0);

    let mut popup_h = dp_len * row_h + pad_top + pad_bot + margin * 2.0;
    if let Ok(cont_val) = pop_obj.get(
        AvmString::new_utf8(activation.gc(), "container"),
        activation,
    ) && let Some(cont) = cont_val.as_object(activation)
    {
        let ch = cont
            .get(AvmString::new_utf8(activation.gc(), "_height"), activation)
            .ok()
            .and_then(|v| v.coerce_to_f64(activation).ok())
            .filter(|v| v.is_finite() && *v > 0.0)
            .unwrap_or(0.0);
        let cy = cont
            .get(AvmString::new_utf8(activation.gc(), "_y"), activation)
            .ok()
            .and_then(|v| v.coerce_to_f64(activation).ok())
            .filter(|v| v.is_finite() && *v >= 0.0)
            .unwrap_or(0.0);
        if ch > 0.0 {
            popup_h = popup_h.max(ch + cy * 2.0 + 4.0);
        }
    }

    (w, btn_h, dp_len, popup_h)
}

fn sync_dropdown_backdrop<'gc>(
    activation: &mut Avm1Activation<'_, 'gc>,
    pop_obj: Avm1Object<'gc>,
) {
    let Some(dropdown) = pop_obj
        .get(
            AvmString::new_utf8(activation.gc(), "__ohDropdownOwner"),
            activation,
        )
        .ok()
        .and_then(|v| v.as_object(activation))
    else {
        return;
    };

    let (w, btn_h, _dp_len, popup_h) =
        compute_dropdown_popup_metrics(activation, dropdown, pop_obj);

    // Hide `dropDownList`'s authored `bg` sprite (which collapses to a ~140px
    // single-row strip when `validateNow` runs before `container` populates)
    // and draw a full-size opaque dark slate backdrop directly on `pop_obj`
    // (which always renders behind `container` and its item renderers).
    if let Ok(bg_val) = pop_obj.get(AvmString::new_utf8(activation.gc(), "bg"), activation)
        && let Some(bg) = bg_val.as_object(activation)
    {
        let _ = bg.set(
            AvmString::new_utf8(activation.gc(), "_visible"),
            Avm1Value::Bool(false),
            activation,
        );
        let _ = bg.set(
            AvmString::new_utf8(activation.gc(), "_x"),
            Avm1Value::Number(0.0),
            activation,
        );
        let _ = bg.set(
            AvmString::new_utf8(activation.gc(), "_y"),
            Avm1Value::Number(0.0),
            activation,
        );
        let _ = bg.set(
            AvmString::new_utf8(activation.gc(), "_width"),
            Avm1Value::Number(w),
            activation,
        );
        let _ = bg.set(
            AvmString::new_utf8(activation.gc(), "_height"),
            Avm1Value::Number(popup_h),
            activation,
        );
    }

    let _ = pop_obj.set(
        AvmString::new_utf8(activation.gc(), "_xscale"),
        Avm1Value::Number(100.0),
        activation,
    );
    let _ = pop_obj.set(
        AvmString::new_utf8(activation.gc(), "_yscale"),
        Avm1Value::Number(100.0),
        activation,
    );

    let _ = pop_obj.call_method(
        AvmString::new_utf8(activation.gc(), "clear"),
        &[],
        activation,
        ExecutionReason::Special,
    );
    let _ = pop_obj.call_method(
        AvmString::new_utf8(activation.gc(), "lineStyle"),
        &[
            Avm1Value::Number(1.0),
            Avm1Value::Number(f64::from(0x2F6690)),
            Avm1Value::Number(100.0),
        ],
        activation,
        ExecutionReason::Special,
    );
    let _ = pop_obj.call_method(
        AvmString::new_utf8(activation.gc(), "beginFill"),
        &[
            Avm1Value::Number(f64::from(0x0A131E)),
            Avm1Value::Number(98.0),
        ],
        activation,
        ExecutionReason::Special,
    );
    let _ = pop_obj.call_method(
        AvmString::new_utf8(activation.gc(), "moveTo"),
        &[Avm1Value::Number(0.0), Avm1Value::Number(0.0)],
        activation,
        ExecutionReason::Special,
    );
    let _ = pop_obj.call_method(
        AvmString::new_utf8(activation.gc(), "lineTo"),
        &[Avm1Value::Number(w), Avm1Value::Number(0.0)],
        activation,
        ExecutionReason::Special,
    );
    let _ = pop_obj.call_method(
        AvmString::new_utf8(activation.gc(), "lineTo"),
        &[Avm1Value::Number(w), Avm1Value::Number(popup_h)],
        activation,
        ExecutionReason::Special,
    );
    let _ = pop_obj.call_method(
        AvmString::new_utf8(activation.gc(), "lineTo"),
        &[Avm1Value::Number(0.0), Avm1Value::Number(popup_h)],
        activation,
        ExecutionReason::Special,
    );
    let _ = pop_obj.call_method(
        AvmString::new_utf8(activation.gc(), "lineTo"),
        &[Avm1Value::Number(0.0), Avm1Value::Number(0.0)],
        activation,
        ExecutionReason::Special,
    );
    let _ = pop_obj.call_method(
        AvmString::new_utf8(activation.gc(), "endFill"),
        &[],
        activation,
        ExecutionReason::Special,
    );

    // Position the popup flush below the dropdown button with zero overlap.
    if let Ok(dx_val) = dropdown.get(AvmString::new_utf8(activation.gc(), "_x"), activation)
        && let Ok(dx) = dx_val.coerce_to_f64(activation)
        && dx.is_finite()
    {
        let _ = pop_obj.set(
            AvmString::new_utf8(activation.gc(), "_x"),
            Avm1Value::Number(dx),
            activation,
        );
    }
    if let Ok(dy_val) = dropdown.get(AvmString::new_utf8(activation.gc(), "_y"), activation)
        && let Ok(dy) = dy_val.coerce_to_f64(activation)
        && dy.is_finite()
    {
        let _ = pop_obj.set(
            AvmString::new_utf8(activation.gc(), "_y"),
            Avm1Value::Number(dy + btn_h),
            activation,
        );
    }

    // Ensure every instantiated row renderer spans the full dropdown width.
    if let Ok(ren_val) = pop_obj.get(
        AvmString::new_utf8(activation.gc(), "renderers"),
        activation,
    ) && let Some(renderers) = ren_val.as_object(activation)
        && let Ok(len_val) =
            renderers.get(AvmString::new_utf8(activation.gc(), "length"), activation)
        && let Ok(len) = len_val.coerce_to_f64(activation)
    {
        let n = (len.max(0.0) as usize).min(32);
        for i in 0..n {
            if let Ok(r_val) =
                renderers.get(AvmString::new_utf8(activation.gc(), &i.to_string()), activation)
                && let Some(r_obj) = r_val.as_object(activation)
            {
                let rh = r_obj
                    .get(AvmString::new_utf8(activation.gc(), "_height"), activation)
                    .ok()
                    .and_then(|v| v.coerce_to_f64(activation).ok())
                    .filter(|v| v.is_finite() && *v >= 12.0)
                    .unwrap_or(24.0);
                let _ = r_obj.call_method(
                    AvmString::new_utf8(activation.gc(), "setSize"),
                    &[Avm1Value::Number(w), Avm1Value::Number(rh)],
                    activation,
                    ExecutionReason::Special,
                );
            }
        }
    }
}

fn style_and_raise_dropdown_popup<'gc>(
    activation: &mut Avm1Activation<'_, 'gc>,
    dropdown: Avm1Object<'gc>,
) {
    for field in ["_dropdown", "_dropdownRef"] {
        if let Ok(pop_val) = dropdown.get(AvmString::new_utf8(activation.gc(), field), activation)
            && let Some(pop_obj) = pop_val.as_object(activation)
        {
            let _ = pop_obj.set(
                AvmString::new_utf8(activation.gc(), "__ohDropdownOwner"),
                Avm1Value::Object(dropdown),
                activation,
            );
            let wrapped = pop_obj
                .get(
                    AvmString::new_utf8(activation.gc(), "__ohValidateWrapped"),
                    activation,
                )
                .is_ok_and(|v| v.as_bool(activation.swf_version()));
            if !wrapped {
                if let Ok(orig_val) = pop_obj.get(
                    AvmString::new_utf8(activation.gc(), "validateNow"),
                    activation,
                ) && orig_val.as_object(activation).is_some()
                {
                    let _ = pop_obj.set(
                        AvmString::new_utf8(activation.gc(), "__ohOrigValidateNow"),
                        orig_val,
                        activation,
                    );
                    let fn_key = AvmString::new_utf8(activation.gc(), "Function");
                    let fn_proto = activation.resolve_prototype([fn_key]);
                    let wrap_fn = FunctionObject::native(dropdown_list_validate_wrapper).build(
                        activation.strings(),
                        fn_proto,
                        None,
                    );
                    let _ = pop_obj.set(
                        AvmString::new_utf8(activation.gc(), "validateNow"),
                        Avm1Value::Object(wrap_fn),
                        activation,
                    );
                    let _ = pop_obj.set(
                        AvmString::new_utf8(activation.gc(), "__ohValidateWrapped"),
                        Avm1Value::Bool(true),
                        activation,
                    );
                }
            }

            let (w, _btn_h, dp_len, popup_h) =
                compute_dropdown_popup_metrics(activation, dropdown, pop_obj);
            let _ = pop_obj.set(
                AvmString::new_utf8(activation.gc(), "rowCount"),
                Avm1Value::Number(dp_len),
                activation,
            );
            let _ = pop_obj.set(
                AvmString::new_utf8(activation.gc(), "width"),
                Avm1Value::Number(w),
                activation,
            );
            let _ = pop_obj.set(
                AvmString::new_utf8(activation.gc(), "__width"),
                Avm1Value::Number(w),
                activation,
            );
            let _ = pop_obj.set(
                AvmString::new_utf8(activation.gc(), "_cacheW"),
                Avm1Value::Number(w),
                activation,
            );
            let _ = pop_obj.set(
                AvmString::new_utf8(activation.gc(), "__height"),
                Avm1Value::Number(popup_h),
                activation,
            );
            let _ = pop_obj.set(
                AvmString::new_utf8(activation.gc(), "_cacheH"),
                Avm1Value::Number(popup_h),
                activation,
            );
            let _ = pop_obj.call_method(
                AvmString::new_utf8(activation.gc(), "setSize"),
                &[Avm1Value::Number(w), Avm1Value::Number(popup_h)],
                activation,
                ExecutionReason::Special,
            );
            sync_dropdown_backdrop(activation, pop_obj);

            if let Ok(parent_val) =
                pop_obj.get(AvmString::new_utf8(activation.gc(), "_parent"), activation)
                && let Some(parent_obj) = parent_val.as_object(activation)
            {
                let depth = next_depth(activation, parent_obj);
                let _ = pop_obj.call_method(
                    AvmString::new_utf8(activation.gc(), "swapDepths"),
                    &[depth],
                    activation,
                    ExecutionReason::Special,
                );

                // Also raise ancestor Container clips up to `__ohContent` so a
                // Dropdown nested inside a Container draws above later siblings.
                let mut cur = parent_obj;
                for _ in 0..16 {
                    let cur_name = cur
                        .get(AvmString::new_utf8(activation.gc(), "_name"), activation)
                        .ok()
                        .and_then(|v| v.coerce_to_string(activation).ok())
                        .map(|s| s.to_utf8_lossy().into_owned())
                        .unwrap_or_default();
                    if cur_name == "__ohContent" || cur_name == HOST_NAME {
                        break;
                    }
                    let is_window = cur
                        .get(
                            AvmString::new_utf8(activation.gc(), "__ohCustomWindow"),
                            activation,
                        )
                        .is_ok_and(|v| v.as_bool(activation.swf_version()));
                    if is_window {
                        break;
                    }
                    let Ok(next_parent_val) =
                        cur.get(AvmString::new_utf8(activation.gc(), "_parent"), activation)
                    else {
                        break;
                    };
                    let Some(next_parent) = next_parent_val.as_object(activation) else {
                        break;
                    };
                    if Avm1Object::ptr_eq(cur, next_parent) {
                        break;
                    }
                    let anc_depth = next_depth(activation, next_parent);
                    let _ = cur.call_method(
                        AvmString::new_utf8(activation.gc(), "swapDepths"),
                        &[anc_depth],
                        activation,
                        ExecutionReason::Special,
                    );
                    cur = next_parent;
                }
            }
        }
    }
}

fn is_world_visible<'gc>(mut dobj: DisplayObject<'gc>) -> bool {
    loop {
        if dobj.avm1_removed() || !dobj.visible() {
            return false;
        }
        let Some(parent) = dobj.parent() else {
            return true;
        };
        dobj = parent;
    }
}

fn mouse_wheel_hit_handler<'gc>(
    activation: &mut Avm1Activation<'_, 'gc>,
    this: Avm1Object<'gc>,
    args: &[Avm1Value<'gc>],
) -> Result<Avm1Value<'gc>, Avm1Error<'gc>> {
    let Some(target) = this
        .get(AvmString::new_utf8(activation.gc(), "__ohTarget"), activation)
        .ok()
        .and_then(|v| v.as_object(activation))
    else {
        return Ok(Avm1Value::Undefined);
    };
    let Some(dobj) = target.as_display_object() else {
        return Ok(Avm1Value::Undefined);
    };
    if !is_world_visible(dobj) {
        return Ok(Avm1Value::Undefined);
    }
    let w = target
        .get(AvmString::new_utf8(activation.gc(), "__ohWidth"), activation)
        .ok()
        .and_then(|v| v.coerce_to_f64(activation).ok())
        .filter(|v| v.is_finite() && *v > 0.0)
        .unwrap_or(0.0);
    let h = target
        .get(AvmString::new_utf8(activation.gc(), "__ohHeight"), activation)
        .ok()
        .and_then(|v| v.coerce_to_f64(activation).ok())
        .filter(|v| v.is_finite() && *v > 0.0)
        .unwrap_or(0.0);
    if w <= 0.0 || h <= 0.0 {
        return Ok(Avm1Value::Undefined);
    }
    let Some(local) = dobj.global_to_local(*activation.context.mouse_position) else {
        return Ok(Avm1Value::Undefined);
    };
    let lx = local.x.to_pixels();
    let ly = local.y.to_pixels();
    if lx < 0.0 || lx > w || ly < 0.0 || ly > h {
        return Ok(Avm1Value::Undefined);
    }
    let delta = args
        .first()
        .and_then(|v| v.coerce_to_f64(activation).ok())
        .filter(|v| v.is_finite())
        .unwrap_or(0.0);
    if delta.abs() < f64::EPSILON {
        return Ok(Avm1Value::Undefined);
    }
    let get_str = |act: &mut Avm1Activation<'_, 'gc>, k: &str| {
        this.get(AvmString::new_utf8(act.gc(), k), act)
            .ok()
            .and_then(|v| v.coerce_to_string(act).ok())
            .map(|s| s.to_utf8_lossy().into_owned())
            .unwrap_or_default()
    };
    let menu_id = get_str(activation, "__ohMenuId");
    let widget_id = get_str(activation, "__ohWidgetId");
    emit_custom_event(
        activation,
        &menu_id,
        &widget_id,
        "wheel",
        Avm1Value::Number(delta),
    );
    Ok(Avm1Value::Undefined)
}

fn register_mouse_wheel_listener<'gc>(
    activation: &mut Avm1Activation<'_, 'gc>,
    menu_id: &str,
    widget_id: &str,
    target: Avm1Object<'gc>,
) {
    let Some(mouse_obj) = avm1_object_at_path(activation, "Mouse") else {
        return;
    };
    let listener = Avm1Object::new(
        &activation.context.strings,
        Some(activation.prototypes().object),
    );
    set_listener_metadata(
        activation,
        listener,
        menu_id,
        widget_id,
        "wheel",
        "arg0",
        None,
        Some(target),
    );
    let fn_key = AvmString::new_utf8(activation.gc(), "Function");
    let fn_proto = activation.resolve_prototype([fn_key]);
    let wheel_fn = FunctionObject::native(mouse_wheel_hit_handler).build(
        activation.strings(),
        fn_proto,
        None,
    );
    let _ = listener.set(
        AvmString::new_utf8(activation.gc(), "onMouseWheel"),
        Avm1Value::Object(wheel_fn),
        activation,
    );
    let _ = mouse_obj.call_method(
        AvmString::new_utf8(activation.gc(), "addListener"),
        &[Avm1Value::Object(listener)],
        activation,
        ExecutionReason::Special,
    );

    let menu_path = format!("_root.{HOST_NAME}.{menu_id}");
    if let Some(menu_obj) = avm1_object_at_path(activation, &menu_path) {
        let list_k = AvmString::new_utf8(activation.gc(), "__ohMouseListeners");
        let list = menu_obj
            .get(list_k, activation)
            .ok()
            .and_then(|v| v.as_object(activation))
            .unwrap_or_else(|| {
                let arr = Avm1ArrayBuilder::new(activation).with([]);
                let _ = menu_obj.set(list_k, Avm1Value::Object(arr), activation);
                arr
            });
        let _ = list.call_method(
            AvmString::new_utf8(activation.gc(), "push"),
            &[Avm1Value::Object(listener)],
            activation,
            ExecutionReason::Special,
        );
    }
}

fn cleanup_mouse_listeners<'gc>(
    activation: &mut Avm1Activation<'_, 'gc>,
    menu_obj: Avm1Object<'gc>,
) {
    let Some(mouse_obj) = avm1_object_at_path(activation, "Mouse") else {
        return;
    };
    let list_k = AvmString::new_utf8(activation.gc(), "__ohMouseListeners");
    if let Ok(list_val) = menu_obj.get(list_k, activation)
        && let Some(list) = list_val.as_object(activation)
        && let Ok(len_val) = list.get(AvmString::new_utf8(activation.gc(), "length"), activation)
        && let Ok(len) = len_val.coerce_to_f64(activation)
    {
        let n = (len.max(0.0) as usize).min(256);
        for i in 0..n {
            if let Ok(item) =
                list.get(AvmString::new_utf8(activation.gc(), &i.to_string()), activation)
            {
                let _ = mouse_obj.call_method(
                    AvmString::new_utf8(activation.gc(), "removeListener"),
                    &[item],
                    activation,
                    ExecutionReason::Special,
                );
            }
        }
    }
    let _ = menu_obj.delete(activation, list_k);
}

fn viewport_press_handler<'gc>(
    activation: &mut Avm1Activation<'_, 'gc>,
    this: Avm1Object<'gc>,
    _args: &[Avm1Value<'gc>],
) -> Result<Avm1Value<'gc>, Avm1Error<'gc>> {
    let _ = this.set(
        AvmString::new_utf8(activation.gc(), "__ohDragging"),
        Avm1Value::Bool(true),
        activation,
    );
    let x = activation.context.mouse_position.x.to_pixels();
    let y = activation.context.mouse_position.y.to_pixels();
    let _ = this.set(
        AvmString::new_utf8(activation.gc(), "__ohLastX"),
        Avm1Value::Number(x),
        activation,
    );
    let _ = this.set(
        AvmString::new_utf8(activation.gc(), "__ohLastY"),
        Avm1Value::Number(y),
        activation,
    );
    Ok(Avm1Value::Undefined)
}

fn viewport_mouse_move_handler<'gc>(
    activation: &mut Avm1Activation<'_, 'gc>,
    this: Avm1Object<'gc>,
    _args: &[Avm1Value<'gc>],
) -> Result<Avm1Value<'gc>, Avm1Error<'gc>> {
    let dragging = this
        .get(
            AvmString::new_utf8(activation.gc(), "__ohDragging"),
            activation,
        )
        .is_ok_and(|v| v.as_bool(activation.swf_version()));
    if !dragging {
        return Ok(Avm1Value::Undefined);
    }
    let cur_x = activation.context.mouse_position.x.to_pixels();
    let cur_y = activation.context.mouse_position.y.to_pixels();
    let last_x = this
        .get(AvmString::new_utf8(activation.gc(), "__ohLastX"), activation)
        .ok()
        .and_then(|v| v.coerce_to_f64(activation).ok())
        .filter(|v| v.is_finite())
        .unwrap_or(cur_x);
    let last_y = this
        .get(AvmString::new_utf8(activation.gc(), "__ohLastY"), activation)
        .ok()
        .and_then(|v| v.coerce_to_f64(activation).ok())
        .filter(|v| v.is_finite())
        .unwrap_or(cur_y);
    let _ = this.set(
        AvmString::new_utf8(activation.gc(), "__ohLastX"),
        Avm1Value::Number(cur_x),
        activation,
    );
    let _ = this.set(
        AvmString::new_utf8(activation.gc(), "__ohLastY"),
        Avm1Value::Number(cur_y),
        activation,
    );
    let dx = cur_x - last_x;
    let dy = cur_y - last_y;
    if dx.abs() < 1e-3 && dy.abs() < 1e-3 {
        return Ok(Avm1Value::Undefined);
    }
    let get_str = |act: &mut Avm1Activation<'_, 'gc>, k: &str| {
        this.get(AvmString::new_utf8(act.gc(), k), act)
            .ok()
            .and_then(|v| v.coerce_to_string(act).ok())
            .map(|s| s.to_utf8_lossy().into_owned())
            .unwrap_or_default()
    };
    let menu_id = get_str(activation, "__ohMenuId");
    let widget_id = get_str(activation, "__ohWidgetId");
    let payload = Avm1Object::new(
        &activation.context.strings,
        Some(activation.prototypes().object),
    );
    let _ = payload.set(
        AvmString::new_utf8(activation.gc(), "dx"),
        Avm1Value::Number(dx),
        activation,
    );
    let _ = payload.set(
        AvmString::new_utf8(activation.gc(), "dy"),
        Avm1Value::Number(dy),
        activation,
    );
    emit_custom_event(
        activation,
        &menu_id,
        &widget_id,
        "drag",
        Avm1Value::Object(payload),
    );
    Ok(Avm1Value::Undefined)
}

fn viewport_release_handler<'gc>(
    activation: &mut Avm1Activation<'_, 'gc>,
    this: Avm1Object<'gc>,
    _args: &[Avm1Value<'gc>],
) -> Result<Avm1Value<'gc>, Avm1Error<'gc>> {
    let _ = this.set(
        AvmString::new_utf8(activation.gc(), "__ohDragging"),
        Avm1Value::Bool(false),
        activation,
    );
    Ok(Avm1Value::Undefined)
}

fn slider_knob_release_wrapper<'gc>(
    activation: &mut Avm1Activation<'_, 'gc>,
    this: Avm1Object<'gc>,
    args: &[Avm1Value<'gc>],
) -> Result<Avm1Value<'gc>, Avm1Error<'gc>> {
    if let Ok(orig) = this.get(
        AvmString::new_utf8(activation.gc(), "__ohOrigRelease"),
        activation,
    ) && orig.as_object(activation).is_some()
    {
        let _ = this.call_method(
            AvmString::new_utf8(activation.gc(), "__ohOrigRelease"),
            args,
            activation,
            ExecutionReason::Special,
        );
    }
    widget_event_handler(activation, this, args)
}

fn slider_knob_release_outside_wrapper<'gc>(
    activation: &mut Avm1Activation<'_, 'gc>,
    this: Avm1Object<'gc>,
    args: &[Avm1Value<'gc>],
) -> Result<Avm1Value<'gc>, Avm1Error<'gc>> {
    if let Ok(orig) = this.get(
        AvmString::new_utf8(activation.gc(), "__ohOrigReleaseOutside"),
        activation,
    ) && orig.as_object(activation).is_some()
    {
        let _ = this.call_method(
            AvmString::new_utf8(activation.gc(), "__ohOrigReleaseOutside"),
            args,
            activation,
            ExecutionReason::Special,
        );
    }
    widget_event_handler(activation, this, args)
}

fn draw_rect_clip<'gc>(
    activation: &mut Avm1Activation<'_, 'gc>,
    clip: Avm1Object<'gc>,
    w: f64,
    h: f64,
    fill_rgb: Option<(u32, f64)>,
    border: Option<(f64, u32, f64)>,
) {
    let _ = clip.call_method(
        AvmString::new_utf8(activation.gc(), "clear"),
        &[],
        activation,
        ExecutionReason::Special,
    );
    if let Some((thickness, rgb, alpha)) = border {
        let _ = clip.call_method(
            AvmString::new_utf8(activation.gc(), "lineStyle"),
            &[
                Avm1Value::Number(thickness),
                Avm1Value::Number(f64::from(rgb & 0xFFFFFF)),
                Avm1Value::Number(alpha),
            ],
            activation,
            ExecutionReason::Special,
        );
    } else {
        let _ = clip.call_method(
            AvmString::new_utf8(activation.gc(), "lineStyle"),
            &[],
            activation,
            ExecutionReason::Special,
        );
    }
    if let Some((rgb, alpha)) = fill_rgb {
        let _ = clip.call_method(
            AvmString::new_utf8(activation.gc(), "beginFill"),
            &[
                Avm1Value::Number(f64::from(rgb & 0xFFFFFF)),
                Avm1Value::Number(alpha),
            ],
            activation,
            ExecutionReason::Special,
        );
    }
    let _ = clip.call_method(
        AvmString::new_utf8(activation.gc(), "moveTo"),
        &[Avm1Value::Number(0.0), Avm1Value::Number(0.0)],
        activation,
        ExecutionReason::Special,
    );
    let _ = clip.call_method(
        AvmString::new_utf8(activation.gc(), "lineTo"),
        &[Avm1Value::Number(w), Avm1Value::Number(0.0)],
        activation,
        ExecutionReason::Special,
    );
    let _ = clip.call_method(
        AvmString::new_utf8(activation.gc(), "lineTo"),
        &[Avm1Value::Number(w), Avm1Value::Number(h)],
        activation,
        ExecutionReason::Special,
    );
    let _ = clip.call_method(
        AvmString::new_utf8(activation.gc(), "lineTo"),
        &[Avm1Value::Number(0.0), Avm1Value::Number(h)],
        activation,
        ExecutionReason::Special,
    );
    let _ = clip.call_method(
        AvmString::new_utf8(activation.gc(), "lineTo"),
        &[Avm1Value::Number(0.0), Avm1Value::Number(0.0)],
        activation,
        ExecutionReason::Special,
    );
    if fill_rgb.is_some() {
        let _ = clip.call_method(
            AvmString::new_utf8(activation.gc(), "endFill"),
            &[],
            activation,
            ExecutionReason::Special,
        );
    }
}

fn draw_color_swatch<'gc>(
    activation: &mut Avm1Activation<'_, 'gc>,
    clip: Avm1Object<'gc>,
    w: f64,
    h: f64,
    rgb: u32,
    selected: bool,
) {
    let _ = clip.set(
        AvmString::new_utf8(activation.gc(), "__ohRgb"),
        Avm1Value::Number(f64::from(rgb & 0xFFFFFF)),
        activation,
    );
    let _ = clip.set(
        AvmString::new_utf8(activation.gc(), "__ohSelected"),
        Avm1Value::Bool(selected),
        activation,
    );
    let border = if selected {
        (2.0, 0xFFD700, 100.0)
    } else {
        (1.0, 0x2F6690, 100.0)
    };
    draw_rect_clip(
        activation,
        clip,
        w,
        h,
        Some((rgb, 100.0)),
        Some(border),
    );
}

fn draw_color_grid<'gc>(
    activation: &mut Avm1Activation<'_, 'gc>,
    grid: Avm1Object<'gc>,
    menu_id: &str,
    widget_id: &str,
    w: f64,
    h: f64,
    cols: u32,
    rows: u32,
    colors: &[u32],
    selected: Option<i32>,
) {
    let prev_count = grid
        .get(
            AvmString::new_utf8(activation.gc(), "__ohCellCount"),
            activation,
        )
        .ok()
        .and_then(|v| v.coerce_to_f64(activation).ok())
        .filter(|v| v.is_finite() && *v > 0.0)
        .map(|v| (v as usize).min(512))
        .unwrap_or(0);
    for i in 0..prev_count {
        let cell_name = format!("__cell_{i}");
        if let Ok(cell_val) = grid.get(AvmString::new_utf8(activation.gc(), &cell_name), activation)
            && let Some(cell) = cell_val.as_object(activation)
        {
            let _ = cell.call_method(
                AvmString::new_utf8(activation.gc(), "removeMovieClip"),
                &[],
                activation,
                ExecutionReason::Special,
            );
        }
    }

    let cols = cols.max(1) as usize;
    let rows = rows.max(1) as usize;
    let max_cells = cols.saturating_mul(rows).min(colors.len()).min(512);
    let cell_w = (w / cols as f64).max(4.0);
    let cell_h = (h / rows as f64).max(4.0);
    let draw_w = (cell_w - 2.0).max(2.0);
    let draw_h = (cell_h - 2.0).max(2.0);

    let fn_key = AvmString::new_utf8(activation.gc(), "Function");
    let fn_proto = activation.resolve_prototype([fn_key]);
    let release_fn =
        FunctionObject::native(widget_event_handler).build(activation.strings(), fn_proto, None);

    for (i, &rgb) in colors.iter().take(max_cells).enumerate() {
        let col = i % cols;
        let row = i / cols;
        let cell_name = format!("__cell_{i}");
        let Some(cell) = create_empty_clip(activation, grid, &cell_name) else {
            continue;
        };
        let _ = cell.set(
            AvmString::new_utf8(activation.gc(), "_x"),
            Avm1Value::Number(col as f64 * cell_w + 1.0),
            activation,
        );
        let _ = cell.set(
            AvmString::new_utf8(activation.gc(), "_y"),
            Avm1Value::Number(row as f64 * cell_h + 1.0),
            activation,
        );
        let is_sel = selected == Some(i as i32);
        let border = if is_sel {
            (2.0, 0xFFD700, 100.0)
        } else {
            (1.0, 0x1E3A54, 100.0)
        };
        draw_rect_clip(
            activation,
            cell,
            draw_w,
            draw_h,
            Some((rgb, 100.0)),
            Some(border),
        );
        let _ = cell.set(
            AvmString::new_utf8(activation.gc(), "useHandCursor"),
            Avm1Value::Bool(true),
            activation,
        );
        set_listener_metadata(
            activation,
            cell,
            menu_id,
            widget_id,
            "row_select",
            "radio_index",
            None,
            Some(cell),
        );
        let _ = cell.set(
            AvmString::new_utf8(activation.gc(), "__ohRadioIndex"),
            Avm1Value::Number(i as f64),
            activation,
        );
        let _ = cell.set(
            AvmString::new_utf8(activation.gc(), "onRelease"),
            Avm1Value::Object(release_fn),
            activation,
        );
    }

    let _ = grid.set(
        AvmString::new_utf8(activation.gc(), "__ohCellCount"),
        Avm1Value::Number(max_cells as f64),
        activation,
    );
}

fn load_viewport_bitmap<'gc>(
    activation: &mut Avm1Activation<'_, 'gc>,
    viewport: Avm1Object<'gc>,
    image_url: &str,
    w: f64,
    h: f64,
) {
    if image_url.is_empty() {
        return;
    }
    let bmp_clip_k = AvmString::new_utf8(activation.gc(), "__ohViewportBmp");
    let bmp_clip = viewport
        .get(bmp_clip_k, activation)
        .ok()
        .and_then(|v| v.as_object(activation))
        .or_else(|| create_empty_clip(activation, viewport, "__ohViewportBmp"));
    let Some(bmp_clip) = bmp_clip else {
        return;
    };

    let url_val = Avm1Value::String(AvmString::new_utf8(activation.gc(), image_url));
    if let Some(bd_cls) = avm1_object_at_path(activation, "flash.display.BitmapData")
        && let Ok(bmp_val) = bd_cls.call_method(
            AvmString::new_utf8(activation.gc(), "loadBitmap"),
            &[url_val],
            activation,
            ExecutionReason::Special,
        )
        && bmp_val.as_object(activation).is_some()
    {
        let _ = bmp_clip.call_method(
            AvmString::new_utf8(activation.gc(), "attachBitmap"),
            &[
                bmp_val,
                Avm1Value::Number(1.0),
                Avm1Value::String(AvmString::new_utf8(activation.gc(), "auto")),
                Avm1Value::Bool(true),
            ],
            activation,
            ExecutionReason::Special,
        );
        let _ = bmp_clip.set(
            AvmString::new_utf8(activation.gc(), "_width"),
            Avm1Value::Number(w),
            activation,
        );
        let _ = bmp_clip.set(
            AvmString::new_utf8(activation.gc(), "_height"),
            Avm1Value::Number(h),
            activation,
        );
    } else {
        let _ = bmp_clip.call_method(
            AvmString::new_utf8(activation.gc(), "loadMovie"),
            &[url_val],
            activation,
            ExecutionReason::Special,
        );
    }
}

fn update_selection_border<'gc>(
    activation: &mut Avm1Activation<'_, 'gc>,
    widget: Avm1Object<'gc>,
    selected: bool,
) {
    let border_k = AvmString::new_utf8(activation.gc(), "__ohSelBorder");
    let existing = widget
        .get(border_k, activation)
        .ok()
        .and_then(|v| v.as_object(activation));
    if !selected {
        if let Some(b) = existing {
            let _ = b.set(
                AvmString::new_utf8(activation.gc(), "_visible"),
                Avm1Value::Bool(false),
                activation,
            );
        }
        return;
    }
    let w = widget
        .get(AvmString::new_utf8(activation.gc(), "__ohWidth"), activation)
        .ok()
        .and_then(|v| v.coerce_to_f64(activation).ok())
        .filter(|v| v.is_finite() && *v > 0.0)
        .unwrap_or(36.0);
    let h = widget
        .get(AvmString::new_utf8(activation.gc(), "__ohHeight"), activation)
        .ok()
        .and_then(|v| v.coerce_to_f64(activation).ok())
        .filter(|v| v.is_finite() && *v > 0.0)
        .unwrap_or(36.0);
    if let Some(b) = existing.or_else(|| create_empty_clip(activation, widget, "__ohSelBorder")) {
        draw_rect_clip(activation, b, w, h, None, Some((2.0, 0xFFD700, 100.0)));
        let _ = b.set(
            AvmString::new_utf8(activation.gc(), "_visible"),
            Avm1Value::Bool(true),
            activation,
        );
    }
}

fn bind_clik_event<'gc>(
    activation: &mut Avm1Activation<'_, 'gc>,
    widget: Avm1Object<'gc>,
    event_name: &str,
    listener: Avm1Object<'gc>,
) {
    let _ = widget.call_method(
        AvmString::new_utf8(activation.gc(), "addEventListener"),
        &[
            Avm1Value::String(AvmString::new_utf8(activation.gc(), event_name)),
            Avm1Value::Object(listener),
            Avm1Value::String(AvmString::new_utf8(activation.gc(), "onEvent")),
        ],
        activation,
        ExecutionReason::Special,
    );
}

/// Bind `addEventListener("click", ...)` on CLIK buttons, or `onRelease` on
/// non-CLIK BioWare clips (`ButtonWithText` / `smallButtonClose`) without
/// shadowing `Button.prototype.onRelease` on CLIK clips.
fn bind_button_click_or_release<'gc>(
    activation: &mut Avm1Activation<'_, 'gc>,
    widget: Avm1Object<'gc>,
    menu_id: &str,
    widget_id: &str,
    event_kind: &str,
    sound: Option<&str>,
) {
    let has_clik = widget
        .get(
            AvmString::new_utf8(activation.gc(), "addEventListener"),
            activation,
        )
        .ok()
        .and_then(|v| v.as_object(activation))
        .is_some();

    if has_clik {
        let listener = create_listener_object(
            activation,
            menu_id,
            widget_id,
            event_kind,
            "null",
            sound,
            Some(widget),
        );
        bind_clik_event(activation, widget, "click", listener);
    } else {
        set_listener_metadata(
            activation,
            widget,
            menu_id,
            widget_id,
            event_kind,
            "null",
            sound,
            Some(widget),
        );
        let fn_key = AvmString::new_utf8(activation.gc(), "Function");
        let fn_proto = activation.resolve_prototype([fn_key]);
        let handler_fn = FunctionObject::native(widget_event_handler).build(
            activation.strings(),
            fn_proto,
            None,
        );
        let _ = widget.set(
            AvmString::new_utf8(activation.gc(), "onRelease"),
            Avm1Value::Object(handler_fn),
            activation,
        );
    }
}

// ---------------------------------------------------------------------------
// Geometry & DisplayObject helpers
// ---------------------------------------------------------------------------

fn get_or_create_host<'gc>(
    activation: &mut Avm1Activation<'_, 'gc>,
) -> Option<Avm1Object<'gc>> {
    let root_clip = activation.context.stage.root_clip()?;
    let root_obj = root_clip.object1_or_undef().as_object(activation)?;
    let host_k = AvmString::new_utf8(activation.gc(), HOST_NAME);
    if let Ok(val) = root_obj.get(host_k, activation)
        && let Some(obj) = val.as_object(activation)
    {
        return Some(obj);
    }
    let depth = root_obj
        .call_method(
            AvmString::new_utf8(activation.gc(), "getNextHighestDepth"),
            &[],
            activation,
            ExecutionReason::Special,
        )
        .unwrap_or(Avm1Value::Number(9000.0));
    root_obj
        .call_method(
            AvmString::new_utf8(activation.gc(), "createEmptyMovieClip"),
            &[Avm1Value::String(host_k), depth],
            activation,
            ExecutionReason::Special,
        )
        .ok()
        .and_then(|v| v.as_object(activation))
}

fn next_depth<'gc>(activation: &mut Avm1Activation<'_, 'gc>, clip: Avm1Object<'gc>) -> Avm1Value<'gc> {
    clip.call_method(
        AvmString::new_utf8(activation.gc(), "getNextHighestDepth"),
        &[],
        activation,
        ExecutionReason::Special,
    )
    .unwrap_or(Avm1Value::Number(1.0))
}

fn attach_clip<'gc>(
    activation: &mut Avm1Activation<'_, 'gc>,
    parent: Avm1Object<'gc>,
    symbol: &str,
    instance_name: &str,
) -> Option<Avm1Object<'gc>> {
    let depth = next_depth(activation, parent);
    parent
        .call_method(
            AvmString::new_utf8(activation.gc(), "attachMovie"),
            &[
                Avm1Value::String(AvmString::new_utf8(activation.gc(), symbol)),
                Avm1Value::String(AvmString::new_utf8(activation.gc(), instance_name)),
                depth,
            ],
            activation,
            ExecutionReason::Special,
        )
        .ok()
        .and_then(|v| v.as_object(activation))
}

fn create_empty_clip<'gc>(
    activation: &mut Avm1Activation<'_, 'gc>,
    parent: Avm1Object<'gc>,
    instance_name: &str,
) -> Option<Avm1Object<'gc>> {
    let depth = next_depth(activation, parent);
    parent
        .call_method(
            AvmString::new_utf8(activation.gc(), "createEmptyMovieClip"),
            &[
                Avm1Value::String(AvmString::new_utf8(activation.gc(), instance_name)),
                depth,
            ],
            activation,
            ExecutionReason::Special,
        )
        .ok()
        .and_then(|v| v.as_object(activation))
}

/// Shift an inline/single-row widget's `_y` so its actual rendered vertical
/// center (`(y_min + y_max) * 0.5` in parent space) matches `rect_y + rect_h * 0.5`.
fn align_widget_visual_center<'gc>(
    activation: &mut Avm1Activation<'_, 'gc>,
    clip: Avm1Object<'gc>,
    rect_y: f64,
    rect_h: f64,
) {
    let Some(dobj) = clip.as_display_object() else {
        return;
    };
    let bounds = dobj.local_bounds(BoundsMode::Engine);
    let y_min = bounds.y_min.to_pixels();
    let y_max = bounds.y_max.to_pixels();
    if !(y_min.is_finite() && y_max.is_finite() && y_max > y_min) {
        return;
    }
    let target_cy = rect_y + rect_h * 0.5;
    let actual_cy = (y_min + y_max) * 0.5;
    let delta_y = (target_cy - actual_cy).clamp(-16.0, 16.0);
    if delta_y.abs() < 1e-3 {
        return;
    }
    if let Ok(cur_y_val) = clip.get(AvmString::new_utf8(activation.gc(), "_y"), activation)
        && let Ok(cur_y) = cur_y_val.coerce_to_f64(activation)
        && cur_y.is_finite()
    {
        let _ = clip.set(
            AvmString::new_utf8(activation.gc(), "_y"),
            Avm1Value::Number(cur_y + delta_y),
            activation,
        );
    }
}

fn set_clip_pos_and_size<'gc>(
    activation: &mut Avm1Activation<'_, 'gc>,
    clip: Avm1Object<'gc>,
    x: f64,
    y: f64,
    w: f64,
    h: f64,
) {
    let _ = clip.set(
        AvmString::new_utf8(activation.gc(), "_x"),
        Avm1Value::Number(x),
        activation,
    );
    let _ = clip.set(
        AvmString::new_utf8(activation.gc(), "_y"),
        Avm1Value::Number(y),
        activation,
    );
    let has_set_size = clip
        .get(AvmString::new_utf8(activation.gc(), "setSize"), activation)
        .ok()
        .and_then(|v| v.as_object(activation))
        .is_some();
    if has_set_size {
        let _ = clip.call_method(
            AvmString::new_utf8(activation.gc(), "setSize"),
            &[Avm1Value::Number(w), Avm1Value::Number(h)],
            activation,
            ExecutionReason::Special,
        );
    } else {
        let _ = clip.set(
            AvmString::new_utf8(activation.gc(), "_width"),
            Avm1Value::Number(w),
            activation,
        );
        let _ = clip.set(
            AvmString::new_utf8(activation.gc(), "_height"),
            Avm1Value::Number(h),
            activation,
        );
    }
}

fn apply_tint_rgb<'gc>(dobj: DisplayObject<'gc>, rgb: u32) {
    let r = ((rgb >> 16) & 0xFF) as f32 / 255.0;
    let g = ((rgb >> 8) & 0xFF) as f32 / 255.0;
    let b = (rgb & 0xFF) as f32 / 255.0;
    let mut ct = dobj.base().color_transform();
    ct.r_multiply = Fixed8::from_f32(r);
    ct.g_multiply = Fixed8::from_f32(g);
    ct.b_multiply = Fixed8::from_f32(b);
    dobj.set_color_transform(ct);
}

fn clear_on_enter_frame_recursive<'gc>(
    dobj: DisplayObject<'gc>,
    activation: &mut Avm1Activation<'_, 'gc>,
) {
    if let Some(obj) = dobj.object1() {
        let key = AvmString::new_utf8(activation.gc(), "onEnterFrame");
        if obj.has_own_property(activation, key) {
            if let Ok(val) = obj.get(key, activation)
                && !matches!(val, Avm1Value::Undefined | Avm1Value::Null)
            {
                let saved_key = AvmString::new_utf8(activation.gc(), "__ohSavedOnEnterFrame");
                let _ = obj.set(saved_key, val, activation);
            }
            let _ = obj.delete(activation, key);
        }
    }
    if let Some(container) = dobj.as_container() {
        for child in container.iter_render_list() {
            clear_on_enter_frame_recursive(child, activation);
        }
    }
}

fn restore_on_enter_frame_recursive<'gc>(
    dobj: DisplayObject<'gc>,
    activation: &mut Avm1Activation<'_, 'gc>,
) {
    if let Some(obj) = dobj.object1() {
        let saved_key = AvmString::new_utf8(activation.gc(), "__ohSavedOnEnterFrame");
        if obj.has_own_property(activation, saved_key) {
            if let Ok(val) = obj.get(saved_key, activation)
                && !matches!(val, Avm1Value::Undefined | Avm1Value::Null)
            {
                let key = AvmString::new_utf8(activation.gc(), "onEnterFrame");
                let _ = obj.set(key, val, activation);
            }
            let _ = obj.delete(activation, saved_key);
        }
    }
    if let Some(container) = dobj.as_container() {
        for child in container.iter_render_list() {
            restore_on_enter_frame_recursive(child, activation);
        }
    }
}

fn register_with_depth_manager<'gc>(
    activation: &mut Avm1Activation<'_, 'gc>,
    menu_clip: Avm1Object<'gc>,
    add: bool,
) {
    let Some(dm_cls) = avm1_object_at_path(activation, "as.UI.DepthManager") else {
        return;
    };
    let Ok(dm_val) = dm_cls.call_method(
        AvmString::new_utf8(activation.gc(), "getDepthManager"),
        &[],
        activation,
        ExecutionReason::Special,
    ) else {
        return;
    };
    let Some(dm) = dm_val.as_object(activation) else {
        return;
    };
    if add {
        let _ = dm.call_method(
            AvmString::new_utf8(activation.gc(), "addComponent"),
            &[
                Avm1Value::Object(menu_clip),
                Avm1Value::Number(1.0),
                Avm1Value::Number(0.0),
            ],
            activation,
            ExecutionReason::Special,
        );
    } else {
        let _ = dm.call_method(
            AvmString::new_utf8(activation.gc(), "removeComponent"),
            &[Avm1Value::Object(menu_clip)],
            activation,
            ExecutionReason::Special,
        );
    }
}

fn compute_anchor_position(
    stage_w: f64,
    stage_h: f64,
    w: f64,
    h: f64,
    anchor: Option<&BTreeMap<String, Value>>,
) -> (f64, f64) {
    let (align, ox, oy) = match anchor {
        Some(a) => (
            obj_u32(a, "align").unwrap_or(9),
            obj_f64(a, "offset_x").unwrap_or(0.0),
            obj_f64(a, "offset_y").unwrap_or(0.0),
        ),
        None => (9, 0.0, 0.0),
    };
    let (base_x, base_y) = match align {
        1 => (0.0, 0.0),
        2 => ((stage_w - w) * 0.5, 0.0),
        3 => (stage_w - w, 0.0),
        4 => (0.0, (stage_h - h) * 0.5),
        5 | 9 => ((stage_w - w) * 0.5, (stage_h - h) * 0.5),
        6 => (stage_w - w, (stage_h - h) * 0.5),
        7 => (0.0, stage_h - h),
        8 => ((stage_w - w) * 0.5, stage_h - h),
        _ => ((stage_w - w) * 0.5, (stage_h - h) * 0.5),
    };
    let max_x = (stage_w - w).max(0.0);
    let max_y = (stage_h - h).max(0.0);
    ((base_x + ox).clamp(0.0, max_x), (base_y + oy).clamp(0.0, max_y))
}

fn menu_bounds_from_clip<'gc>(
    activation: &mut Avm1Activation<'_, 'gc>,
    menu_obj: Avm1Object<'gc>,
) -> [f32; 4] {
    let x = menu_obj
        .get(AvmString::new_utf8(activation.gc(), "_x"), activation)
        .ok()
        .and_then(|v| v.coerce_to_f64(activation).ok())
        .unwrap_or(0.0) as f32;
    let y = menu_obj
        .get(AvmString::new_utf8(activation.gc(), "_y"), activation)
        .ok()
        .and_then(|v| v.coerce_to_f64(activation).ok())
        .unwrap_or(0.0) as f32;
    let w = menu_obj
        .get(AvmString::new_utf8(activation.gc(), "__ohWidth"), activation)
        .ok()
        .and_then(|v| v.coerce_to_f64(activation).ok())
        .unwrap_or(0.0) as f32;
    let h = menu_obj
        .get(AvmString::new_utf8(activation.gc(), "__ohHeight"), activation)
        .ok()
        .and_then(|v| v.coerce_to_f64(activation).ok())
        .unwrap_or(0.0) as f32;
    [x, y, x + w, y + h]
}

// ---------------------------------------------------------------------------
// Public UpdateContext entrypoints
// ---------------------------------------------------------------------------

/// Creates `_root.openheroMenuHost` if absent and loads `manifest_url` via
/// `MovieClipLoader.loadClip`. Returns `true` once loaded and ready.
pub fn ensure_custom_menu_host(context: &mut UpdateContext<'_>, manifest_url: &str) -> bool {
    let Some(base_clip) = context.stage.root_clip() else {
        return false;
    };
    let mut activation = Avm1Activation::from_nothing(
        context,
        Avm1ActivationIdentifier::root("[EnsureCustomMenuHost]"),
        base_clip,
    );
    let Some(host) = get_or_create_host(&mut activation) else {
        return false;
    };
    let loaded_k = AvmString::new_utf8(activation.gc(), "__ohManifestLoaded");
    let loading_k = AvmString::new_utf8(activation.gc(), "__ohManifestLoading");
    let url_k = AvmString::new_utf8(activation.gc(), "__ohManifestUrl");

    let same_url = host
        .get(url_k, &mut activation)
        .ok()
        .and_then(|v| v.coerce_to_string(&mut activation).ok())
        .is_some_and(|s| s.to_utf8_lossy() == manifest_url);

    if same_url
        && host
            .get(loaded_k, &mut activation)
            .is_ok_and(|v| v.as_bool(activation.swf_version()))
    {
        return true;
    }

    if same_url
        && host
            .get(loading_k, &mut activation)
            .is_ok_and(|v| v.as_bool(activation.swf_version()))
    {
        if let Ok(m_val) = host.get(AvmString::new_utf8(activation.gc(), "manifest"), &mut activation)
            && let Some(m_obj) = m_val.as_object(&mut activation)
        {
            let total = m_obj
                .call_method(
                    AvmString::new_utf8(activation.gc(), "getBytesTotal"),
                    &[],
                    &mut activation,
                    ExecutionReason::Special,
                )
                .ok()
                .and_then(|v| v.coerce_to_f64(&mut activation).ok())
                .unwrap_or(0.0);
            let loaded = m_obj
                .call_method(
                    AvmString::new_utf8(activation.gc(), "getBytesLoaded"),
                    &[],
                    &mut activation,
                    ExecutionReason::Special,
                )
                .ok()
                .and_then(|v| v.coerce_to_f64(&mut activation).ok())
                .unwrap_or(0.0);
            if total > 0.0 && loaded >= total {
                let _ = host.set(loaded_k, Avm1Value::Bool(true), &mut activation);
                let _ = host.set(loading_k, Avm1Value::Bool(false), &mut activation);
                return true;
            }
        }
        return false;
    }

    if let Ok(old_m_val) = host.get(AvmString::new_utf8(activation.gc(), "manifest"), &mut activation)
        && let Some(old_m) = old_m_val.as_object(&mut activation)
    {
        let _ = old_m.call_method(
            AvmString::new_utf8(activation.gc(), "removeMovieClip"),
            &[],
            &mut activation,
            ExecutionReason::Special,
        );
    }

    let Some(manifest_clip) = create_empty_clip(&mut activation, host, "manifest") else {
        return false;
    };
    let Some(mcl_cls) = avm1_object_at_path(&mut activation, "MovieClipLoader") else {
        return false;
    };
    let Ok(mcl_val) = mcl_cls.construct(&mut activation, &[]) else {
        return false;
    };
    let Some(mcl) = mcl_val.as_object(&mut activation) else {
        return false;
    };

    let listener = Avm1Object::new(
        &activation.context.strings,
        Some(activation.prototypes().object),
    );
    let _ = listener.set(
        AvmString::new_utf8(activation.gc(), "__ohHost"),
        Avm1Value::Object(host),
        &mut activation,
    );
    let fn_key = AvmString::new_utf8(activation.gc(), "Function");
    let fn_proto = activation.resolve_prototype([fn_key]);
    let on_init_fn = FunctionObject::native(manifest_on_load_init).build(
        activation.strings(),
        fn_proto,
        None,
    );
    let _ = listener.set(
        AvmString::new_utf8(activation.gc(), "onLoadInit"),
        Avm1Value::Object(on_init_fn),
        &mut activation,
    );
    let on_err_fn = FunctionObject::native(manifest_on_load_error).build(
        activation.strings(),
        fn_proto,
        None,
    );
    let _ = listener.set(
        AvmString::new_utf8(activation.gc(), "onLoadError"),
        Avm1Value::Object(on_err_fn),
        &mut activation,
    );
    let _ = mcl.call_method(
        AvmString::new_utf8(activation.gc(), "addListener"),
        &[Avm1Value::Object(listener)],
        &mut activation,
        ExecutionReason::Special,
    );

    let _ = host.set(loading_k, Avm1Value::Bool(true), &mut activation);
    let _ = host.set(loaded_k, Avm1Value::Bool(false), &mut activation);
    let _ = host.set(
        url_k,
        Avm1Value::String(AvmString::new_utf8(activation.gc(), manifest_url)),
        &mut activation,
    );
    let _ = mcl.call_method(
        AvmString::new_utf8(activation.gc(), "loadClip"),
        &[
            Avm1Value::String(AvmString::new_utf8(activation.gc(), manifest_url)),
            Avm1Value::Object(manifest_clip),
        ],
        &mut activation,
        ExecutionReason::Special,
    );

    host.get(loaded_k, &mut activation)
        .is_ok_and(|v| v.as_bool(activation.swf_version()))
}

/// Mounts a `MenuSpec` (`Value::Object`) into `_root.openheroMenuHost.<menu_id>`
/// and returns its stage bounds `[x0, y0, x1, y1]`.
pub fn mount_custom_menu(
    context: &mut UpdateContext<'_>,
    spec: Value,
) -> Result<[f32; 4], String> {
    let Value::Object(ref spec_map) = spec else {
        return Err("MenuSpec must be a Value::Object".to_string());
    };
    let menu_id = obj_str(spec_map, "id")
        .filter(|s| !s.is_empty())
        .ok_or_else(|| "MenuSpec.id is required".to_string())?;
    let title = obj_str(spec_map, "title").unwrap_or("");
    let width = obj_f64(spec_map, "width").unwrap_or(400.0).max(32.0);
    let height = obj_f64(spec_map, "height").unwrap_or(300.0).max(32.0);
    let chrome = obj_str(spec_map, "chrome").unwrap_or("ModernWindow");
    let dialog_kind = obj_str(spec_map, "dialog_kind").unwrap_or("Default");
    let draggable = obj_bool(spec_map, "draggable").unwrap_or(true);
    let modal = obj_bool(spec_map, "modal").unwrap_or(false);
    let close_on_escape = obj_bool(spec_map, "close_on_escape").unwrap_or(true);
    let cache_static_chrome = obj_bool(spec_map, "cache_static_chrome").unwrap_or(true);
    let colour_table = obj_map(spec_map, "colour_table");
    let anchor = obj_map(spec_map, "anchor");
    let children = obj_list(spec_map, "children").unwrap_or(&[]);

    // Unmount any existing instance with the same id first.
    let _ = unmount_custom_menu(context, menu_id);

    let (stage_w, stage_h) = context.stage.stage_size();
    let (pos_x, pos_y) =
        compute_anchor_position(f64::from(stage_w), f64::from(stage_h), width, height, anchor);

    let Some(base_clip) = context.stage.root_clip() else {
        return Err("Stage has no root clip".to_string());
    };
    let mut activation = Avm1Activation::from_nothing(
        context,
        Avm1ActivationIdentifier::root("[MountCustomMenu]"),
        base_clip,
    );
    let Some(host) = get_or_create_host(&mut activation) else {
        return Err("Failed to create _root.openheroMenuHost".to_string());
    };

    let fn_key = AvmString::new_utf8(activation.gc(), "Function");
    let fn_proto = activation.resolve_prototype([fn_key]);
    let noop_fn =
        FunctionObject::native(noop_press_handler).build(activation.strings(), fn_proto, None);

    // Optional modal blocker mounted on `host` directly below `menu_clip` so
    // dragging `menu_clip` does not move the blocker off-screen.
    let mut modal_blocker: Option<Avm1Object<'_>> = None;
    if modal {
        let blocker_name = format!("__ohModalBlocker_{menu_id}");
        if let Some(blocker) = attach_clip(&mut activation, host, "disabled", &blocker_name) {
            let _ = blocker.set(
                AvmString::new_utf8(activation.gc(), "_x"),
                Avm1Value::Number(0.0),
                &mut activation,
            );
            let _ = blocker.set(
                AvmString::new_utf8(activation.gc(), "_y"),
                Avm1Value::Number(0.0),
                &mut activation,
            );
            let _ = blocker.set(
                AvmString::new_utf8(activation.gc(), "_width"),
                Avm1Value::Number(f64::from(stage_w)),
                &mut activation,
            );
            let _ = blocker.set(
                AvmString::new_utf8(activation.gc(), "_height"),
                Avm1Value::Number(f64::from(stage_h)),
                &mut activation,
            );
            let _ = blocker.set(
                AvmString::new_utf8(activation.gc(), "useHandCursor"),
                Avm1Value::Bool(false),
                &mut activation,
            );
            let _ = blocker.set(
                AvmString::new_utf8(activation.gc(), "onPress"),
                Avm1Value::Object(noop_fn),
                &mut activation,
            );
            modal_blocker = Some(blocker);
        } else if let Some(blocker) = create_empty_clip(&mut activation, host, &blocker_name) {
            draw_rect_clip(
                &mut activation,
                blocker,
                f64::from(stage_w),
                f64::from(stage_h),
                Some((0, 0.0)),
                None,
            );
            let _ = blocker.set(
                AvmString::new_utf8(activation.gc(), "useHandCursor"),
                Avm1Value::Bool(false),
                &mut activation,
            );
            let _ = blocker.set(
                AvmString::new_utf8(activation.gc(), "onPress"),
                Avm1Value::Object(noop_fn),
                &mut activation,
            );
            modal_blocker = Some(blocker);
        }
    }

    let Some(menu_clip) = create_empty_clip(&mut activation, host, menu_id) else {
        if let Some(blocker) = modal_blocker {
            let _ = blocker.call_method(
                AvmString::new_utf8(activation.gc(), "removeMovieClip"),
                &[],
                &mut activation,
                ExecutionReason::Special,
            );
        }
        return Err(format!("Failed to create menu clip {menu_id}"));
    };

    if let Some(blocker) = modal_blocker {
        let _ = menu_clip.set(
            AvmString::new_utf8(activation.gc(), "__ohModalBlocker"),
            Avm1Value::Object(blocker),
            &mut activation,
        );
    }

    let _ = menu_clip.set(
        AvmString::new_utf8(activation.gc(), "__ohCustomWindow"),
        Avm1Value::Bool(true),
        &mut activation,
    );
    let _ = menu_clip.set(
        AvmString::new_utf8(activation.gc(), "__ohMenuId"),
        Avm1Value::String(AvmString::new_utf8(activation.gc(), menu_id)),
        &mut activation,
    );
    let _ = menu_clip.set(
        AvmString::new_utf8(activation.gc(), "__ohCloseOnEscape"),
        Avm1Value::Bool(close_on_escape),
        &mut activation,
    );
    let _ = menu_clip.set(
        AvmString::new_utf8(activation.gc(), "__ohWidth"),
        Avm1Value::Number(width),
        &mut activation,
    );
    let _ = menu_clip.set(
        AvmString::new_utf8(activation.gc(), "__ohHeight"),
        Avm1Value::Number(height),
        &mut activation,
    );
    let _ = menu_clip.set(
        AvmString::new_utf8(activation.gc(), "_x"),
        Avm1Value::Number(pos_x),
        &mut activation,
    );
    let _ = menu_clip.set(
        AvmString::new_utf8(activation.gc(), "_y"),
        Avm1Value::Number(pos_y),
        &mut activation,
    );

    // Invisible background hit-catcher so mouse_hits_stage() returns true (FA-44)
    if let Some(hit_catcher) = create_empty_clip(&mut activation, menu_clip, "__ohHitCatcher") {
        let _ = hit_catcher.call_method(
            AvmString::new_utf8(activation.gc(), "beginFill"),
            &[Avm1Value::Number(0.0), Avm1Value::Number(0.0)],
            &mut activation,
            ExecutionReason::Special,
        );
        let _ = hit_catcher.call_method(
            AvmString::new_utf8(activation.gc(), "moveTo"),
            &[Avm1Value::Number(0.0), Avm1Value::Number(0.0)],
            &mut activation,
            ExecutionReason::Special,
        );
        let _ = hit_catcher.call_method(
            AvmString::new_utf8(activation.gc(), "lineTo"),
            &[Avm1Value::Number(width), Avm1Value::Number(0.0)],
            &mut activation,
            ExecutionReason::Special,
        );
        let _ = hit_catcher.call_method(
            AvmString::new_utf8(activation.gc(), "lineTo"),
            &[Avm1Value::Number(width), Avm1Value::Number(height)],
            &mut activation,
            ExecutionReason::Special,
        );
        let _ = hit_catcher.call_method(
            AvmString::new_utf8(activation.gc(), "lineTo"),
            &[Avm1Value::Number(0.0), Avm1Value::Number(height)],
            &mut activation,
            ExecutionReason::Special,
        );
        let _ = hit_catcher.call_method(
            AvmString::new_utf8(activation.gc(), "endFill"),
            &[],
            &mut activation,
            ExecutionReason::Special,
        );
        let _ = hit_catcher.set(
            AvmString::new_utf8(activation.gc(), "useHandCursor"),
            Avm1Value::Bool(false),
            &mut activation,
        );
        let _ = hit_catcher.set(
            AvmString::new_utf8(activation.gc(), "onPress"),
            Avm1Value::Object(noop_fn),
            &mut activation,
        );
    }

    // Attach WindowChrome
    mount_chrome(
        &mut activation,
        menu_clip,
        menu_id,
        title,
        chrome,
        dialog_kind,
        width,
        height,
        draggable,
        modal,
        cache_static_chrome,
    );

    // Mount WidgetSpec children: mount non-Dropdown widgets first and Dropdown
    // widgets second so every Dropdown and its PopUpManager `_dropdown` list
    // always sit at a higher depth than ScrollingList / GridView / body widgets.
    if let Some(content_root) = create_empty_clip(&mut activation, menu_clip, "__ohContent") {
        for (idx, child) in children.iter().enumerate() {
            let is_dropdown = matches!(child, Value::Object(m) if obj_str(m, "kind") == Some("Dropdown"));
            if !is_dropdown {
                mount_widget(
                    &mut activation,
                    menu_id,
                    content_root,
                    child,
                    colour_table,
                    idx,
                );
            }
        }
        for (idx, child) in children.iter().enumerate() {
            let is_dropdown = matches!(child, Value::Object(m) if obj_str(m, "kind") == Some("Dropdown"));
            if is_dropdown {
                mount_widget(
                    &mut activation,
                    menu_id,
                    content_root,
                    child,
                    colour_table,
                    idx,
                );
            }
        }
    }

    register_with_depth_manager(&mut activation, menu_clip, true);
    Ok(menu_bounds_from_clip(&mut activation, menu_clip))
}

#[allow(clippy::too_many_arguments)]
fn mount_chrome<'gc>(
    activation: &mut Avm1Activation<'_, 'gc>,
    menu_clip: Avm1Object<'gc>,
    menu_id: &str,
    title: &str,
    chrome: &str,
    dialog_kind: &str,
    width: f64,
    height: f64,
    draggable: bool,
    modal: bool,
    cache_static_chrome: bool,
) {
    let symbol = match chrome {
        "StandardFrame" => Some("StandardWindowFrame"),
        "ModernWindow" => Some("window"),
        "ModernSmallWindow" | "DockedPanel" => Some("window_small"),
        "BlankPanel" => Some("window"),
        "DialogShell" => Some(match dialog_kind {
            "Error" | "ErrorDialog" => "ErrorDialog",
            "Input" | "InputDialog" => "InputDialog",
            "DualInput" | "DualInputDialog" => "DualInputDialog",
            "TextArea" | "TextAreaDialog" => "TextAreaDialog",
            "Checkbox" | "CheckboxDialog" => "CheckboxDialog",
            "List" | "ListDialog" => "ListDialog",
            "ButtonList" | "ButtonListDialog" => "ButtonListDialog",
            _ => "DefaultDialog",
        }),
        "Borderless" => None,
        _ => Some("window"),
    };

    let Some(sym) = symbol else {
        return;
    };
    let Some(chrome_clip) = attach_clip(activation, menu_clip, sym, "__ohChrome") else {
        return;
    };

    if chrome == "DialogShell" {
        let _ = chrome_clip.set(
            AvmString::new_utf8(activation.gc(), "titleText"),
            Avm1Value::String(AvmString::new_utf8(activation.gc(), title)),
            activation,
        );
        let _ = chrome_clip.set(
            AvmString::new_utf8(activation.gc(), "dialogWidth"),
            Avm1Value::Number(width),
            activation,
        );
        let _ = chrome_clip.set(
            AvmString::new_utf8(activation.gc(), "dialogHeight"),
            Avm1Value::Number(height),
            activation,
        );
        let _ = chrome_clip.set(
            AvmString::new_utf8(activation.gc(), "modal"),
            Avm1Value::Bool(modal),
            activation,
        );
        let _ = chrome_clip.call_method(
            AvmString::new_utf8(activation.gc(), "Layout"),
            &[],
            activation,
            ExecutionReason::Special,
        );
    } else {
        set_clip_pos_and_size(activation, chrome_clip, 0.0, 0.0, width, height);
        if chrome == "DockedPanel" {
            // `SWTORWindow.CONTENT_BG_OFF`
            let _ = chrome_clip.set(
                AvmString::new_utf8(activation.gc(), "contentBackground"),
                Avm1Value::Number(0.0),
                activation,
            );
        }
        let upper_title = title.to_uppercase();
        let _ = chrome_clip.set(
            AvmString::new_utf8(activation.gc(), "title"),
            Avm1Value::String(AvmString::new_utf8(activation.gc(), title)),
            activation,
        );
        let mut has_title_tf = false;
        if let Ok(tf_val) = chrome_clip.get(
            AvmString::new_utf8(activation.gc(), "textField"),
            activation,
        ) && let Some(tf) = tf_val.as_object(activation)
        {
            let _ = tf.set(
                AvmString::new_utf8(activation.gc(), "text"),
                Avm1Value::String(AvmString::new_utf8(activation.gc(), &upper_title)),
                activation,
            );
            has_title_tf = true;
        }
        if let Ok(content_val) = chrome_clip.get(
            AvmString::new_utf8(activation.gc(), "content"),
            activation,
        ) && let Some(content_obj) = content_val.as_object(activation)
            && let Ok(tf_val) = content_obj.get(
                AvmString::new_utf8(activation.gc(), "textField"),
                activation,
            )
            && let Some(tf) = tf_val.as_object(activation)
        {
            let _ = tf.set(
                AvmString::new_utf8(activation.gc(), "text"),
                Avm1Value::String(AvmString::new_utf8(activation.gc(), &upper_title)),
                activation,
            );
            has_title_tf = true;
        }

        // `bwaui_lib_containers::window` has no `content.textField`; create a crisp
        // 1:1 `SWTOREuro` title TextField on `menu_clip` in the header bar.
        if !has_title_tf && !upper_title.is_empty() {
            let depth = next_depth(activation, menu_clip);
            let title_w = (width - 84.0).max(80.0);
            if let Ok(tf_val) = menu_clip.call_method(
                AvmString::new_utf8(activation.gc(), "createTextField"),
                &[
                    Avm1Value::String(AvmString::new_utf8(activation.gc(), "__ohTitle")),
                    depth,
                    Avm1Value::Number(28.0),
                    Avm1Value::Number(38.0),
                    Avm1Value::Number(title_w),
                    Avm1Value::Number(28.0),
                ],
                activation,
                ExecutionReason::Special,
            ) && let Some(tf) = tf_val.as_object(activation)
            {
                let _ = tf.set(
                    AvmString::new_utf8(activation.gc(), "selectable"),
                    Avm1Value::Bool(false),
                    activation,
                );
                let _ = tf.set(
                    AvmString::new_utf8(activation.gc(), "textColor"),
                    Avm1Value::Number(f64::from(0xE8D8A0)),
                    activation,
                );
                if let Some(tf_cls) = avm1_object_at_path(activation, "TextFormat")
                    && let Ok(fmt_val) = tf_cls.construct(
                        activation,
                        &[
                            Avm1Value::String(AvmString::new_utf8(activation.gc(), "SWTOREuro")),
                            Avm1Value::Number(18.0),
                            Avm1Value::Number(f64::from(0xE8D8A0)),
                        ],
                    )
                {
                    let _ = tf.call_method(
                        AvmString::new_utf8(activation.gc(), "setNewTextFormat"),
                        &[fmt_val],
                        activation,
                        ExecutionReason::Special,
                    );
                    let _ = tf.call_method(
                        AvmString::new_utf8(activation.gc(), "setTextFormat"),
                        &[fmt_val],
                        activation,
                        ExecutionReason::Special,
                    );
                }
                let _ = tf.set(
                    AvmString::new_utf8(activation.gc(), "text"),
                    Avm1Value::String(AvmString::new_utf8(activation.gc(), &upper_title)),
                    activation,
                );
            }
        }
    }

    if cache_static_chrome {
        if let Some(dobj) = chrome_clip.as_display_object() {
            dobj.set_bitmap_cached_preference(true);
        }
        for bg_name in ["background", "mc_bg", "mc_background", "backgroundHeader"] {
            if let Ok(v) = chrome_clip.get(AvmString::new_utf8(activation.gc(), bg_name), activation)
                && let Some(o) = v.as_object(activation)
                && let Some(dobj) = o.as_display_object()
            {
                dobj.set_bitmap_cached_preference(true);
            }
        }
    }

    // Wire close button (`SWTORWindow.closeWindow` event on modern windows, or
    // direct `btnClose` / `mc_closeButton` / `xButtonClose` on legacy chromes).
    let content_obj = chrome_clip
        .get(AvmString::new_utf8(activation.gc(), "content"), activation)
        .ok()
        .and_then(|v| v.as_object(activation));

    let is_swtor_window = chrome_clip
        .get(
            AvmString::new_utf8(activation.gc(), "onClickBtnClose"),
            activation,
        )
        .ok()
        .and_then(|v| v.as_object(activation))
        .is_some()
        && chrome_clip
            .get(
                AvmString::new_utf8(activation.gc(), "addEventListener"),
                activation,
            )
            .ok()
            .and_then(|v| v.as_object(activation))
            .is_some();

    if is_swtor_window {
        let close_listener = create_listener_object(
            activation,
            menu_id,
            "chrome_close",
            "close",
            "null",
            None,
            Some(chrome_clip),
        );
        bind_clik_event(activation, chrome_clip, "closeWindow", close_listener);
    } else {
        let close_btn = chrome_clip
            .get(AvmString::new_utf8(activation.gc(), "btnClose"), activation)
            .ok()
            .and_then(|v| v.as_object(activation))
            .or_else(|| {
                content_obj.and_then(|c| {
                    c.get(AvmString::new_utf8(activation.gc(), "btnClose"), activation)
                        .ok()
                        .and_then(|v| v.as_object(activation))
                })
            })
            .or_else(|| {
                chrome_clip
                    .get(
                        AvmString::new_utf8(activation.gc(), "mc_closeButton"),
                        activation,
                    )
                    .ok()
                    .and_then(|v| v.as_object(activation))
            })
            .or_else(|| {
                chrome_clip
                    .get(
                        AvmString::new_utf8(activation.gc(), "xButtonClose"),
                        activation,
                    )
                    .ok()
                    .and_then(|v| v.as_object(activation))
            });

        if let Some(close_obj) = close_btn {
            bind_button_click_or_release(
                activation,
                close_obj,
                menu_id,
                "chrome_close",
                "close",
                None,
            );
        }
    }

    // Wire titlebar drag (`hit` / `mc_dragArea`)
    if draggable {
        let drag_area = chrome_clip
            .get(AvmString::new_utf8(activation.gc(), "mc_dragArea"), activation)
            .ok()
            .and_then(|v| v.as_object(activation))
            .or_else(|| {
                chrome_clip
                    .get(AvmString::new_utf8(activation.gc(), "hit"), activation)
                    .ok()
                    .and_then(|v| v.as_object(activation))
            })
            .or_else(|| {
                content_obj.and_then(|c| {
                    c.get(AvmString::new_utf8(activation.gc(), "hit"), activation)
                        .ok()
                        .and_then(|v| v.as_object(activation))
                })
            });

        if let Some(drag_obj) = drag_area {
            let _ = drag_obj.set(
                AvmString::new_utf8(activation.gc(), "__ohMenuClip"),
                Avm1Value::Object(menu_clip),
                activation,
            );
            let fn_key = AvmString::new_utf8(activation.gc(), "Function");
            let fn_proto = activation.resolve_prototype([fn_key]);
            let press_fn = FunctionObject::native(titlebar_drag_press).build(
                activation.strings(),
                fn_proto,
                None,
            );
            let release_fn = FunctionObject::native(titlebar_drag_release).build(
                activation.strings(),
                fn_proto,
                None,
            );
            let _ = drag_obj.set(
                AvmString::new_utf8(activation.gc(), "onPress"),
                Avm1Value::Object(press_fn),
                activation,
            );
            let _ = drag_obj.set(
                AvmString::new_utf8(activation.gc(), "onRelease"),
                Avm1Value::Object(release_fn),
                activation,
            );
            let _ = drag_obj.set(
                AvmString::new_utf8(activation.gc(), "onReleaseOutside"),
                Avm1Value::Object(release_fn),
                activation,
            );
        }
    }
}

fn mount_widget<'gc>(
    activation: &mut Avm1Activation<'_, 'gc>,
    menu_id: &str,
    parent: Avm1Object<'gc>,
    spec: &Value,
    colour_table: Option<&BTreeMap<String, Value>>,
    fallback_idx: usize,
) {
    let Value::Object(map) = spec else {
        return;
    };
    let kind = obj_str(map, "kind").unwrap_or("");
    let id = obj_str(map, "id")
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| format!("w_{fallback_idx}"));
    let x = obj_f64(map, "x").unwrap_or(0.0);
    let y = obj_f64(map, "y").unwrap_or(0.0);
    let w = obj_f64(map, "width").unwrap_or(120.0);
    let h = obj_f64(map, "height").unwrap_or(24.0);

    let widget_obj: Option<Avm1Object<'gc>> = match kind {
        "Label" => {
            let text = obj_str(map, "text").unwrap_or("");
            let style = obj_str(map, "style").unwrap_or("Body");
            let depth = next_depth(activation, parent);
            let tf_val = parent
                .call_method(
                    AvmString::new_utf8(activation.gc(), "createTextField"),
                    &[
                        Avm1Value::String(AvmString::new_utf8(activation.gc(), &id)),
                        depth,
                        Avm1Value::Number(x),
                        Avm1Value::Number(y),
                        Avm1Value::Number(w),
                        Avm1Value::Number(h),
                    ],
                    activation,
                    ExecutionReason::Special,
                )
                .ok();
            let tf = tf_val.and_then(|v| v.as_object(activation));
            if let Some(tf_obj) = tf {
                let _ = tf_obj.set(
                    AvmString::new_utf8(activation.gc(), "text"),
                    Avm1Value::String(AvmString::new_utf8(activation.gc(), text)),
                    activation,
                );
                let _ = tf_obj.set(
                    AvmString::new_utf8(activation.gc(), "selectable"),
                    Avm1Value::Bool(false),
                    activation,
                );
                let default_color = match style {
                    "Header" | "HeaderSmall" => colour_table
                        .and_then(|ct| obj_u32(ct, "header"))
                        .unwrap_or(0xE8D8A0),
                    "Money" => 0xFFD700,
                    _ => colour_table
                        .and_then(|ct| obj_u32(ct, "text"))
                        .unwrap_or(0xD8E6F2),
                };
                let _ = tf_obj.set(
                    AvmString::new_utf8(activation.gc(), "textColor"),
                    Avm1Value::Number(f64::from(default_color)),
                    activation,
                );
            }
            tf
        }
        "Button" => {
            let label = obj_str(map, "label").unwrap_or("");
            let skin = obj_str(map, "skin").unwrap_or("NotchedDefault");
            let sound = obj_str(map, "sound");
            let symbol = match skin {
                "NotchedPrimary" | "NotchedDefault" => "btn_notched",
                "NotchedGold" => "btn_notched_big_gold_DL",
                "Standard" => "ButtonWithText",
                "Accept" => "ButtonWithTextAccept",
                "Decline" => "ButtonWithTextDecline",
                "Delete" => "ButtonWithTextDelete",
                "Green" => "ButtonWithTextGreen",
                "Red" => "ButtonWithTextRed",
                "Small" => "btn_small",
                _ => "btn_notched",
            };
            let btn = attach_clip(activation, parent, symbol, &id);
            if let Some(b) = btn {
                set_clip_pos_and_size(activation, b, x, y, w, h);
                let _ = b.set(
                    AvmString::new_utf8(activation.gc(), "label"),
                    Avm1Value::String(AvmString::new_utf8(activation.gc(), label)),
                    activation,
                );
                let _ = b.call_method(
                    AvmString::new_utf8(activation.gc(), "setText"),
                    &[Avm1Value::String(AvmString::new_utf8(activation.gc(), label))],
                    activation,
                    ExecutionReason::Special,
                );
                bind_button_click_or_release(activation, b, menu_id, &id, "click", sound);
            }
            btn
        }
        "Checkbox" => {
            let label = obj_str(map, "label").unwrap_or("");
            let checked = obj_bool(map, "checked").unwrap_or(false);
            let cb = attach_clip(activation, parent, "checkbox_label", &id)
                .or_else(|| attach_clip(activation, parent, "Checkbox", &id))
                .or_else(|| attach_clip(activation, parent, "checkbox", &id));
            if let Some(c) = cb {
                // `checkbox_label` has native bounds ~89x29.25 with
                // `scale9=[50, 59, 26.25, 27.75]`. Never squash `_yscale` below
                // its native height so the checkbox square stays crisp at 1:1.
                let native_h = c
                    .get(AvmString::new_utf8(activation.gc(), "_height"), activation)
                    .ok()
                    .and_then(|v| v.coerce_to_f64(activation).ok())
                    .filter(|nh| nh.is_finite() && *nh > 1.0)
                    .unwrap_or(30.0);
                let target_h = h.max(native_h);
                set_clip_pos_and_size(activation, c, x, y, w, target_h);
                let label_val = Avm1Value::String(AvmString::new_utf8(activation.gc(), label));
                let _ = c.set(
                    AvmString::new_utf8(activation.gc(), "label"),
                    label_val,
                    activation,
                );
                let _ = c.set(
                    AvmString::new_utf8(activation.gc(), "selected"),
                    Avm1Value::Bool(checked),
                    activation,
                );
                if let Ok(tf_val) = c.get(
                    AvmString::new_utf8(activation.gc(), "textField"),
                    activation,
                ) && let Some(tf) = tf_val.as_object(activation)
                {
                    let _ = tf.set(
                        AvmString::new_utf8(activation.gc(), "wordWrap"),
                        Avm1Value::Bool(false),
                        activation,
                    );
                    let _ = tf.set(
                        AvmString::new_utf8(activation.gc(), "multiline"),
                        Avm1Value::Bool(false),
                        activation,
                    );
                    let _ = tf.set(
                        AvmString::new_utf8(activation.gc(), "_width"),
                        Avm1Value::Number((w - 30.0).max(60.0)),
                        activation,
                    );
                    let _ = tf.set(
                        AvmString::new_utf8(activation.gc(), "text"),
                        label_val,
                        activation,
                    );
                }
                let _ = c.call_method(
                    AvmString::new_utf8(activation.gc(), "setLabel"),
                    &[label_val],
                    activation,
                    ExecutionReason::Special,
                );
                let _ = c.call_method(
                    AvmString::new_utf8(activation.gc(), "setIsSelected"),
                    &[Avm1Value::Bool(checked)],
                    activation,
                    ExecutionReason::Special,
                );
                let listener = create_listener_object(
                    activation,
                    menu_id,
                    &id,
                    "change",
                    "selected",
                    None,
                    Some(c),
                );
                bind_clik_event(activation, c, "select", listener);
            }
            cb
        }
        "RadioGroup" => {
            let options = obj_list(map, "options").unwrap_or(&[]);
            let selected = obj_u32(map, "selected").unwrap_or(0) as usize;
            let group = create_empty_clip(activation, parent, &id);
            if let Some(g) = group {
                let _ = g.set(
                    AvmString::new_utf8(activation.gc(), "_x"),
                    Avm1Value::Number(x),
                    activation,
                );
                let _ = g.set(
                    AvmString::new_utf8(activation.gc(), "_y"),
                    Avm1Value::Number(y),
                    activation,
                );
                let _ = g.set(
                    AvmString::new_utf8(activation.gc(), "__ohRadioCount"),
                    Avm1Value::Number(options.len() as f64),
                    activation,
                );
                let scoped_group_name = format!("{menu_id}__{id}");
                let row_h = if options.is_empty() {
                    h
                } else {
                    (h / options.len() as f64).max(20.0)
                };
                for (i, opt) in options.iter().enumerate() {
                    let opt_label = match opt {
                        Value::String(s) => s.as_str(),
                        _ => "",
                    };
                    let rb_name = format!("{id}_{i}");
                    if let Some(rb) = attach_clip(activation, g, "RadioButton", &rb_name) {
                        set_clip_pos_and_size(activation, rb, 0.0, i as f64 * row_h, w, row_h);
                        let _ = rb.set(
                            AvmString::new_utf8(activation.gc(), "groupName"),
                            Avm1Value::String(AvmString::new_utf8(
                                activation.gc(),
                                &scoped_group_name,
                            )),
                            activation,
                        );
                        let opt_val =
                            Avm1Value::String(AvmString::new_utf8(activation.gc(), opt_label));
                        let _ = rb.set(
                            AvmString::new_utf8(activation.gc(), "label"),
                            opt_val,
                            activation,
                        );
                        if let Ok(tf_val) = rb.get(
                            AvmString::new_utf8(activation.gc(), "textField"),
                            activation,
                        ) && let Some(tf) = tf_val.as_object(activation)
                        {
                            let _ = tf.set(
                                AvmString::new_utf8(activation.gc(), "text"),
                                opt_val,
                                activation,
                            );
                        }
                        let _ = rb.set(
                            AvmString::new_utf8(activation.gc(), "selected"),
                            Avm1Value::Bool(i == selected),
                            activation,
                        );
                        let listener = create_listener_object(
                            activation,
                            menu_id,
                            &id,
                            "change",
                            "radio_index",
                            None,
                            Some(rb),
                        );
                        let _ = listener.set(
                            AvmString::new_utf8(activation.gc(), "__ohRadioIndex"),
                            Avm1Value::Number(i as f64),
                            activation,
                        );
                        bind_clik_event(activation, rb, "select", listener);
                    }
                }
            }
            group
        }
        "Slider" => {
            let min = obj_f64(map, "min").unwrap_or(0.0);
            let max = obj_f64(map, "max").unwrap_or(100.0);
            let step = obj_f64(map, "step").unwrap_or(1.0);
            let value = obj_f64(map, "value").unwrap_or(min);
            let sl = attach_clip(activation, parent, "Slider", &id);
            if let Some(s) = sl {
                set_clip_pos_and_size(activation, s, x, y, w, h);
                let _ = s.call_method(
                    AvmString::new_utf8(activation.gc(), "setWidth"),
                    &[Avm1Value::Number(w)],
                    activation,
                    ExecutionReason::Special,
                );
                let _ = s.call_method(
                    AvmString::new_utf8(activation.gc(), "setRange"),
                    &[
                        Avm1Value::Number(min),
                        Avm1Value::Number(max),
                        Avm1Value::Number(step),
                    ],
                    activation,
                    ExecutionReason::Special,
                );
                let _ = s.call_method(
                    AvmString::new_utf8(activation.gc(), "setCurrentValue"),
                    &[Avm1Value::Number(value)],
                    activation,
                    ExecutionReason::Special,
                );
                let _ = s.set(
                    AvmString::new_utf8(activation.gc(), "value"),
                    Avm1Value::Number(value),
                    activation,
                );
                let listener = create_listener_object(
                    activation,
                    menu_id,
                    &id,
                    "change",
                    "value",
                    None,
                    Some(s),
                );
                bind_clik_event(activation, s, "change", listener);
                let handler_fn = listener
                    .get(AvmString::new_utf8(activation.gc(), "onEvent"), activation)
                    .unwrap_or(Avm1Value::Undefined);
                let _ = s.call_method(
                    AvmString::new_utf8(activation.gc(), "setOnValueChanged"),
                    &[Avm1Value::Object(listener), handler_fn],
                    activation,
                    ExecutionReason::Special,
                );
                if let Ok(knob_val) =
                    s.get(AvmString::new_utf8(activation.gc(), "mc_knobButton"), activation)
                    && let Some(knob) = knob_val.as_object(activation)
                {
                    set_listener_metadata(
                        activation,
                        knob,
                        menu_id,
                        &id,
                        "release",
                        "value",
                        None,
                        Some(s),
                    );
                    let fn_key = AvmString::new_utf8(activation.gc(), "Function");
                    let fn_proto = activation.resolve_prototype([fn_key]);
                    if let Ok(orig_rel) =
                        knob.get(AvmString::new_utf8(activation.gc(), "onRelease"), activation)
                        && orig_rel.as_object(activation).is_some()
                    {
                        let _ = knob.set(
                            AvmString::new_utf8(activation.gc(), "__ohOrigRelease"),
                            orig_rel,
                            activation,
                        );
                    }
                    let rel_fn = FunctionObject::native(slider_knob_release_wrapper).build(
                        activation.strings(),
                        fn_proto,
                        None,
                    );
                    let _ = knob.set(
                        AvmString::new_utf8(activation.gc(), "onRelease"),
                        Avm1Value::Object(rel_fn),
                        activation,
                    );

                    if let Ok(orig_rel_out) = knob.get(
                        AvmString::new_utf8(activation.gc(), "onReleaseOutside"),
                        activation,
                    ) && orig_rel_out.as_object(activation).is_some()
                    {
                        let _ = knob.set(
                            AvmString::new_utf8(activation.gc(), "__ohOrigReleaseOutside"),
                            orig_rel_out,
                            activation,
                        );
                    }
                    let rel_out_fn =
                        FunctionObject::native(slider_knob_release_outside_wrapper).build(
                            activation.strings(),
                            fn_proto,
                            None,
                        );
                    let _ = knob.set(
                        AvmString::new_utf8(activation.gc(), "onReleaseOutside"),
                        Avm1Value::Object(rel_out_fn),
                        activation,
                    );
                }
            }
            sl
        }
        "Dropdown" => {
            let items = obj_list(map, "items").unwrap_or(&[]);
            let selected = obj_u32(map, "selected").unwrap_or(0);
            let dd = attach_clip(activation, parent, "dropDownMenuWithLabel", &id)
                .or_else(|| attach_clip(activation, parent, "dropDownMenu", &id))
                .or_else(|| attach_clip(activation, parent, "Pulldown", &id));
            if let Some(d) = dd {
                let btn_h = h.clamp(24.0, 32.0);
                let row_count = (items.len().clamp(1, 10)) as f64;
                set_clip_pos_and_size(activation, d, x, y, w, btn_h);
                // Override `DropdownMenu` prototype defaults (`offsetX = 2`,
                // `offsetY = -10`, `extent = -4`, `_dropdownWidth = -1`) so
                // the popup matches the full button width and opens flush
                // below the button without overlapping it.
                let _ = d.set(
                    AvmString::new_utf8(activation.gc(), "dropdownWidth"),
                    Avm1Value::Number(w),
                    activation,
                );
                let _ = d.set(
                    AvmString::new_utf8(activation.gc(), "offsetX"),
                    Avm1Value::Number(0.0),
                    activation,
                );
                let _ = d.set(
                    AvmString::new_utf8(activation.gc(), "offsetY"),
                    Avm1Value::Number(0.0),
                    activation,
                );
                let _ = d.set(
                    AvmString::new_utf8(activation.gc(), "extent"),
                    Avm1Value::Number(0.0),
                    activation,
                );
                let _ = d.set(
                    AvmString::new_utf8(activation.gc(), "rowCount"),
                    Avm1Value::Number(row_count),
                    activation,
                );
                let _ = d.set(
                    AvmString::new_utf8(activation.gc(), "__ohDropdownWidth"),
                    Avm1Value::Number(w),
                    activation,
                );
                let _ = d.set(
                    AvmString::new_utf8(activation.gc(), "__ohDropdownBtnHeight"),
                    Avm1Value::Number(btn_h),
                    activation,
                );
                let _ = d.set(
                    AvmString::new_utf8(activation.gc(), "__ohDropdownRowCount"),
                    Avm1Value::Number(row_count),
                    activation,
                );
                let _ = d.set(
                    AvmString::new_utf8(activation.gc(), "dropdown"),
                    Avm1Value::String(AvmString::new_utf8(activation.gc(), "dropDownList")),
                    activation,
                );
                let _ = d.set(
                    AvmString::new_utf8(activation.gc(), "itemRenderer"),
                    Avm1Value::String(AvmString::new_utf8(activation.gc(), "dropDownItemRenderer")),
                    activation,
                );
                let dp_items: Vec<Avm1Value<'_>> = items
                    .iter()
                    .enumerate()
                    .map(|(idx, v)| match v {
                        Value::String(s) => {
                            let obj = Avm1Object::new(
                                &activation.context.strings,
                                Some(activation.prototypes().object),
                            );
                            let _ = obj.set(
                                AvmString::new_utf8(activation.gc(), "label"),
                                Avm1Value::String(AvmString::new_utf8(activation.gc(), s)),
                                activation,
                            );
                            let _ = obj.set(
                                AvmString::new_utf8(activation.gc(), "data"),
                                Avm1Value::Number(idx as f64),
                                activation,
                            );
                            Avm1Value::Object(obj)
                        }
                        _ => value_to_avm1(activation, v),
                    })
                    .collect();
                let dp = Avm1ArrayBuilder::new(activation).with(dp_items);
                let _ = d.set(
                    AvmString::new_utf8(activation.gc(), "dataProvider"),
                    Avm1Value::Object(dp),
                    activation,
                );
                let _ = d.set(
                    AvmString::new_utf8(activation.gc(), "selectedIndex"),
                    Avm1Value::Number(f64::from(selected)),
                    activation,
                );
                if let Some(sel_label) = items.get(selected as usize).and_then(|v| match v {
                    Value::String(s) => Some(s.as_str()),
                    Value::Object(m) => obj_str(m, "label"),
                    _ => None,
                }) {
                    let lbl_val = Avm1Value::String(AvmString::new_utf8(activation.gc(), sel_label));
                    let _ = d.set(
                        AvmString::new_utf8(activation.gc(), "label"),
                        lbl_val,
                        activation,
                    );
                    if let Ok(tf_val) = d.get(
                        AvmString::new_utf8(activation.gc(), "textField"),
                        activation,
                    ) && let Some(tf) = tf_val.as_object(activation)
                    {
                        let _ = tf.set(
                            AvmString::new_utf8(activation.gc(), "text"),
                            lbl_val,
                            activation,
                        );
                    }
                }
                let _ = d.call_method(
                    AvmString::new_utf8(activation.gc(), "invalidateData"),
                    &[],
                    activation,
                    ExecutionReason::Special,
                );
                let listener = create_listener_object(
                    activation,
                    menu_id,
                    &id,
                    "change",
                    "selectedIndex",
                    None,
                    Some(d),
                );
                bind_clik_event(activation, d, "change", listener);

                // Wrap `d.open()` so every time the dropdown opens (via click,
                // keyboard, or script), `_dropdown` is sized to full button
                // width, given an opaque dark slate backdrop, positioned flush
                // below the button, and raised above all sibling widgets.
                let fn_key = AvmString::new_utf8(activation.gc(), "Function");
                let fn_proto = activation.resolve_prototype([fn_key]);
                if let Ok(orig_open) = d.get(AvmString::new_utf8(activation.gc(), "open"), activation)
                    && orig_open.as_object(activation).is_some()
                {
                    let _ = d.set(
                        AvmString::new_utf8(activation.gc(), "__ohOrigOpen"),
                        orig_open,
                        activation,
                    );
                    let open_wrap = FunctionObject::native(dropdown_open_wrapper).build(
                        activation.strings(),
                        fn_proto,
                        None,
                    );
                    let _ = d.set(
                        AvmString::new_utf8(activation.gc(), "open"),
                        Avm1Value::Object(open_wrap),
                        activation,
                    );
                }

                style_and_raise_dropdown_popup(activation, d);
                let raise_listener = Avm1Object::new(
                    &activation.context.strings,
                    Some(activation.prototypes().object),
                );
                let _ = raise_listener.set(
                    AvmString::new_utf8(activation.gc(), "__ohTarget"),
                    Avm1Value::Object(d),
                    activation,
                );
                let raise_fn = FunctionObject::native(dropdown_raise_popup_handler).build(
                    activation.strings(),
                    fn_proto,
                    None,
                );
                let _ = raise_listener.set(
                    AvmString::new_utf8(activation.gc(), "onEvent"),
                    Avm1Value::Object(raise_fn),
                    activation,
                );
                bind_clik_event(activation, d, "press", raise_listener);
                bind_clik_event(activation, d, "click", raise_listener);
            }
            dd
        }
        "TextInput" => {
            let text = obj_str(map, "text").unwrap_or("");
            let placeholder = obj_str(map, "placeholder").unwrap_or("");
            let max_chars = obj_u32(map, "max_chars").unwrap_or(0);
            let ti = attach_clip(activation, parent, "TextInput", &id);
            if let Some(t) = ti {
                set_clip_pos_and_size(activation, t, x, y, w, h);
                let _ = t.set(
                    AvmString::new_utf8(activation.gc(), "text"),
                    Avm1Value::String(AvmString::new_utf8(activation.gc(), text)),
                    activation,
                );
                let _ = t.set(
                    AvmString::new_utf8(activation.gc(), "defaultText"),
                    Avm1Value::String(AvmString::new_utf8(activation.gc(), placeholder)),
                    activation,
                );
                if max_chars > 0 {
                    let _ = t.set(
                        AvmString::new_utf8(activation.gc(), "maxChars"),
                        Avm1Value::Number(f64::from(max_chars)),
                        activation,
                    );
                }
                let change_l = create_listener_object(
                    activation,
                    menu_id,
                    &id,
                    "change",
                    "text",
                    None,
                    Some(t),
                );
                bind_clik_event(activation, t, "change", change_l);
                let submit_l = create_listener_object(
                    activation,
                    menu_id,
                    &id,
                    "submit",
                    "text",
                    None,
                    Some(t),
                );
                bind_clik_event(activation, t, "keyDownEnter", submit_l);
                bind_clik_event(activation, t, "textInput", submit_l);
            }
            ti
        }
        "SearchBar" => {
            let query = obj_str(map, "query").unwrap_or("");
            let sb = attach_clip(activation, parent, "search", &id)
                .or_else(|| attach_clip(activation, parent, "TextInput", &id));
            if let Some(s) = sb {
                set_clip_pos_and_size(activation, s, x, y, w, h);
                let query_val = Avm1Value::String(AvmString::new_utf8(activation.gc(), query));
                let default_val =
                    Avm1Value::String(AvmString::new_utf8(activation.gc(), "Search..."));
                // `bwaui_library_components::search` wraps an inner `textInput` and
                // exposes `label` (delegating to `textInput.text`) + `itemChanged`/`itemClick`.
                if let Ok(ti_val) =
                    s.get(AvmString::new_utf8(activation.gc(), "textInput"), activation)
                    && let Some(ti) = ti_val.as_object(activation)
                {
                    let _ = ti.set(
                        AvmString::new_utf8(activation.gc(), "text"),
                        query_val,
                        activation,
                    );
                    let _ = ti.set(
                        AvmString::new_utf8(activation.gc(), "defaultText"),
                        default_val,
                        activation,
                    );
                    let _ = s.set(
                        AvmString::new_utf8(activation.gc(), "label"),
                        query_val,
                        activation,
                    );
                } else {
                    let _ = s.set(
                        AvmString::new_utf8(activation.gc(), "text"),
                        query_val,
                        activation,
                    );
                    let _ = s.set(
                        AvmString::new_utf8(activation.gc(), "defaultText"),
                        default_val,
                        activation,
                    );
                    let _ = s.set(
                        AvmString::new_utf8(activation.gc(), "label"),
                        query_val,
                        activation,
                    );
                }
                let change_l = create_listener_object(
                    activation,
                    menu_id,
                    &id,
                    "change",
                    "text",
                    None,
                    Some(s),
                );
                bind_clik_event(activation, s, "itemChanged", change_l);
                bind_clik_event(activation, s, "change", change_l);
                let enter_l = create_listener_object(
                    activation,
                    menu_id,
                    &id,
                    "submit",
                    "text",
                    None,
                    Some(s),
                );
                bind_clik_event(activation, s, "itemClick", enter_l);
                bind_clik_event(activation, s, "enter", enter_l);
            }
            sb
        }
        "TabBar" => {
            let tabs = obj_list(map, "tabs").unwrap_or(&[]);
            let active = obj_u32(map, "active").unwrap_or(0);
            let tb = attach_clip(activation, parent, "Tabs", &id)
                .or_else(|| attach_clip(activation, parent, "ButtonBar", &id));
            if let Some(t) = tb {
                set_clip_pos_and_size(activation, t, x, y, w, h);
                for (idx, tab) in tabs.iter().enumerate() {
                    let tab_args = Avm1ArrayBuilder::new(activation)
                        .with([Avm1Value::Number(idx as f64)]);
                    let _ = t.call_method(
                        AvmString::new_utf8(activation.gc(), "addTab"),
                        &[value_to_avm1(activation, tab), Avm1Value::Object(tab_args)],
                        activation,
                        ExecutionReason::Special,
                    );
                }
                let dp = Avm1ArrayBuilder::new(activation)
                    .with(tabs.iter().map(|v| value_to_avm1(activation, v)));
                let _ = t.set(
                    AvmString::new_utf8(activation.gc(), "dataProvider"),
                    Avm1Value::Object(dp),
                    activation,
                );
                let _ = t.call_method(
                    AvmString::new_utf8(activation.gc(), "selectTabByIndex"),
                    &[Avm1Value::Number(f64::from(active))],
                    activation,
                    ExecutionReason::Special,
                );
                let _ = t.set(
                    AvmString::new_utf8(activation.gc(), "selectedIndex"),
                    Avm1Value::Number(f64::from(active)),
                    activation,
                );
                let _ = t.call_method(
                    AvmString::new_utf8(activation.gc(), "doLayout"),
                    &[],
                    activation,
                    ExecutionReason::Special,
                );
                let listener = create_listener_object(
                    activation,
                    menu_id,
                    &id,
                    "tab_select",
                    "selectedIndex",
                    None,
                    Some(t),
                );
                bind_clik_event(activation, t, "change", listener);
                let handler_fn = listener
                    .get(AvmString::new_utf8(activation.gc(), "onEvent"), activation)
                    .unwrap_or(Avm1Value::Undefined);
                let _ = t.call_method(
                    AvmString::new_utf8(activation.gc(), "setOnChangedSelectedCallback"),
                    &[Avm1Value::Object(listener), handler_fn],
                    activation,
                    ExecutionReason::Special,
                );
            }
            tb
        }
        "ScrollingList" => {
            let rows = obj_list(map, "rows").unwrap_or(&[]);
            let raw_renderer = obj_str(map, "item_renderer").unwrap_or("OldListItemRenderer");
            let renderer = if raw_renderer.is_empty() || raw_renderer == "longListItem" {
                "OldListItemRenderer"
            } else {
                raw_renderer
            };
            let list = attach_clip(activation, parent, "ScrollingList", &id);
            if let Some(l) = list {
                set_clip_pos_and_size(activation, l, x, y, w, h);
                let _ = l.set(
                    AvmString::new_utf8(activation.gc(), "itemRenderer"),
                    Avm1Value::String(AvmString::new_utf8(activation.gc(), renderer)),
                    activation,
                );
                let _ = l.set(
                    AvmString::new_utf8(activation.gc(), "scrollBar"),
                    Avm1Value::String(AvmString::new_utf8(activation.gc(), "scrollBarMed")),
                    activation,
                );
                let dp = Avm1ArrayBuilder::new(activation)
                    .with(rows.iter().map(|v| value_to_avm1(activation, v)));
                let _ = l.set(
                    AvmString::new_utf8(activation.gc(), "dataProvider"),
                    Avm1Value::Object(dp),
                    activation,
                );
                let _ = l.call_method(
                    AvmString::new_utf8(activation.gc(), "invalidateData"),
                    &[],
                    activation,
                    ExecutionReason::Special,
                );
                let sel_l = create_listener_object(
                    activation,
                    menu_id,
                    &id,
                    "row_select",
                    "event_index",
                    None,
                    Some(l),
                );
                bind_clik_event(activation, l, "itemClick", sel_l);
                let dbl_l = create_listener_object(
                    activation,
                    menu_id,
                    &id,
                    "row_double_click",
                    "event_index",
                    None,
                    Some(l),
                );
                bind_clik_event(activation, l, "itemDoubleClick", dbl_l);
            }
            list
        }
        "GridView" => {
            let columns = obj_list(map, "columns").unwrap_or(&[]);
            let rows = obj_list(map, "rows").unwrap_or(&[]);
            let gv = attach_clip(activation, parent, "GridView", &id);
            if let Some(g) = gv {
                set_clip_pos_and_size(activation, g, x, y, w, h);
                let cols_arr = Avm1ArrayBuilder::new(activation)
                    .with(columns.iter().map(|v| value_to_avm1(activation, v)));
                let _ = g.call_method(
                    AvmString::new_utf8(activation.gc(), "updateSettings"),
                    &[cols_arr.into()],
                    activation,
                    ExecutionReason::Special,
                );
                let rows_arr = Avm1ArrayBuilder::new(activation)
                    .with(rows.iter().map(|v| value_to_avm1(activation, v)));
                let _ = g.call_method(
                    AvmString::new_utf8(activation.gc(), "setData"),
                    &[rows_arr.into()],
                    activation,
                    ExecutionReason::Special,
                );
                let sel_l = create_listener_object(
                    activation,
                    menu_id,
                    &id,
                    "row_select",
                    "arg0",
                    None,
                    Some(g),
                );
                let sel_fn = sel_l
                    .get(AvmString::new_utf8(activation.gc(), "onEvent"), activation)
                    .unwrap_or(Avm1Value::Undefined);
                let _ = g.call_method(
                    AvmString::new_utf8(activation.gc(), "setCallBack"),
                    &[sel_fn, Avm1Value::Object(sel_l)],
                    activation,
                    ExecutionReason::Special,
                );
                let dbl_l = create_listener_object(
                    activation,
                    menu_id,
                    &id,
                    "row_double_click",
                    "arg0",
                    None,
                    Some(g),
                );
                let dbl_fn = dbl_l
                    .get(AvmString::new_utf8(activation.gc(), "onEvent"), activation)
                    .unwrap_or(Avm1Value::Undefined);
                let _ = g.call_method(
                    AvmString::new_utf8(activation.gc(), "setDoubleClickCallBack"),
                    &[dbl_fn, Avm1Value::Object(dbl_l)],
                    activation,
                    ExecutionReason::Special,
                );
            }
            gv
        }
        "ProgressBar" => {
            let skin = obj_str(map, "skin").unwrap_or("Hueable");
            let fraction = obj_f64(map, "fraction").unwrap_or(0.0).clamp(0.0, 1.0);
            let tint_rgb = obj_u32(map, "tint_rgb");
            let symbol = match skin {
                "Health" => "health",
                "Cast" => "cast",
                "Xp" => "xp",
                "Green" => "greenLabeled",
                "Gold" => "goldbar",
                _ => "hueable",
            };
            let pb = attach_clip(activation, parent, symbol, &id);
            if let Some(p) = pb {
                set_clip_pos_and_size(activation, p, x, y, w, h);
                apply_progress_bar_state(activation, p, fraction, tint_rgb);
            }
            pb
        }
        "IconSlot" | "icon_slot" => {
            let image_url = obj_str(map, "image_url").unwrap_or("");
            let quality = obj_u32(map, "quality").unwrap_or(0);
            let count = obj_u32(map, "count").unwrap_or(1);
            let clickable = obj_bool(map, "clickable").unwrap_or(false);
            let label = obj_str(map, "label").unwrap_or("");
            let selected = obj_bool(map, "selected").unwrap_or(false);
            let alpha = obj_f64(map, "alpha");
            let slot = attach_clip(activation, parent, "IconSlot", &id)
                .or_else(|| attach_clip(activation, parent, "ConversionSlot", &id));
            if let Some(s) = slot {
                set_clip_pos_and_size(activation, s, x, y, w, h);
                let _ = s.set(
                    AvmString::new_utf8(activation.gc(), "__ohWidth"),
                    Avm1Value::Number(w),
                    activation,
                );
                let _ = s.set(
                    AvmString::new_utf8(activation.gc(), "__ohHeight"),
                    Avm1Value::Number(h),
                    activation,
                );
                if !image_url.is_empty() {
                    apply_icon_slot_image(activation, s, image_url);
                }
                if count > 1 {
                    let _ = s.call_method(
                        AvmString::new_utf8(activation.gc(), "setQuantityText"),
                        &[Avm1Value::String(AvmString::new_utf8(
                            activation.gc(),
                            &count.to_string(),
                        ))],
                        activation,
                        ExecutionReason::Special,
                    );
                }
                if quality > 0 {
                    let _ = s.set(
                        AvmString::new_utf8(activation.gc(), "quality"),
                        Avm1Value::Number(f64::from(quality)),
                        activation,
                    );
                }
                if clickable {
                    let _ = s.set(
                        AvmString::new_utf8(activation.gc(), "useHandCursor"),
                        Avm1Value::Bool(true),
                        activation,
                    );
                    bind_button_click_or_release(activation, s, menu_id, &id, "click", None);
                }
                if !label.is_empty() {
                    let depth = next_depth(activation, s);
                    if let Ok(tf_val) = s.call_method(
                        AvmString::new_utf8(activation.gc(), "createTextField"),
                        &[
                            Avm1Value::String(AvmString::new_utf8(
                                activation.gc(),
                                "__ohSlotLabel",
                            )),
                            depth,
                            Avm1Value::Number(0.0),
                            Avm1Value::Number((h - 16.0).max(0.0)),
                            Avm1Value::Number(w.max(40.0)),
                            Avm1Value::Number(18.0),
                        ],
                        activation,
                        ExecutionReason::Special,
                    ) && let Some(tf) = tf_val.as_object(activation)
                    {
                        let _ = tf.set(
                            AvmString::new_utf8(activation.gc(), "selectable"),
                            Avm1Value::Bool(false),
                            activation,
                        );
                        let _ = tf.set(
                            AvmString::new_utf8(activation.gc(), "textColor"),
                            Avm1Value::Number(f64::from(0xD8E6F2)),
                            activation,
                        );
                        let _ = tf.set(
                            AvmString::new_utf8(activation.gc(), "text"),
                            Avm1Value::String(AvmString::new_utf8(activation.gc(), label)),
                            activation,
                        );
                    }
                }
                if selected {
                    update_selection_border(activation, s, true);
                }
                if let Some(a) = alpha {
                    let _ = s.set(
                        AvmString::new_utf8(activation.gc(), "_alpha"),
                        Avm1Value::Number(a.clamp(0.0, 100.0)),
                        activation,
                    );
                }
            }
            slot
        }
        "Divider" => {
            let style = obj_str(map, "style").unwrap_or("FadeBoth");
            let symbol = match style {
                "Solid" => "hr",
                "Dashed" => "hrDashed",
                "Fade" => "hrFade",
                "Bracket" => "hrBracket",
                "Double" => "hrx2",
                "Vertical" => "gridDivider",
                _ => "hrFadeBoth",
            };
            let div = attach_clip(activation, parent, symbol, &id);
            if let Some(d) = div {
                set_clip_pos_and_size(activation, d, x, y, w, h);
            }
            div
        }
        "Viewport" | "viewport" => {
            let image_url = obj_str(map, "image_url").unwrap_or("");
            let vp = create_empty_clip(activation, parent, &id);
            if let Some(v) = vp {
                let _ = v.set(
                    AvmString::new_utf8(activation.gc(), "_x"),
                    Avm1Value::Number(x),
                    activation,
                );
                let _ = v.set(
                    AvmString::new_utf8(activation.gc(), "_y"),
                    Avm1Value::Number(y),
                    activation,
                );
                let _ = v.set(
                    AvmString::new_utf8(activation.gc(), "__ohWidth"),
                    Avm1Value::Number(w),
                    activation,
                );
                let _ = v.set(
                    AvmString::new_utf8(activation.gc(), "__ohHeight"),
                    Avm1Value::Number(h),
                    activation,
                );
                draw_rect_clip(activation, v, w, h, Some((0, 0.0)), None);
                load_viewport_bitmap(activation, v, image_url, w, h);

                set_listener_metadata(
                    activation,
                    v,
                    menu_id,
                    &id,
                    "drag",
                    "null",
                    None,
                    Some(v),
                );
                let _ = v.set(
                    AvmString::new_utf8(activation.gc(), "useHandCursor"),
                    Avm1Value::Bool(false),
                    activation,
                );
                let fn_key = AvmString::new_utf8(activation.gc(), "Function");
                let fn_proto = activation.resolve_prototype([fn_key]);
                let press_fn = FunctionObject::native(viewport_press_handler).build(
                    activation.strings(),
                    fn_proto,
                    None,
                );
                let move_fn = FunctionObject::native(viewport_mouse_move_handler).build(
                    activation.strings(),
                    fn_proto,
                    None,
                );
                let release_fn = FunctionObject::native(viewport_release_handler).build(
                    activation.strings(),
                    fn_proto,
                    None,
                );
                let _ = v.set(
                    AvmString::new_utf8(activation.gc(), "onPress"),
                    Avm1Value::Object(press_fn),
                    activation,
                );
                let _ = v.set(
                    AvmString::new_utf8(activation.gc(), "onMouseMove"),
                    Avm1Value::Object(move_fn),
                    activation,
                );
                let _ = v.set(
                    AvmString::new_utf8(activation.gc(), "onRelease"),
                    Avm1Value::Object(release_fn),
                    activation,
                );
                let _ = v.set(
                    AvmString::new_utf8(activation.gc(), "onReleaseOutside"),
                    Avm1Value::Object(release_fn),
                    activation,
                );
                register_mouse_wheel_listener(activation, menu_id, &id, v);
            }
            vp
        }
        "ColorSwatch" | "color_swatch" => {
            let rgb = obj_u32(map, "rgb").unwrap_or(0);
            let selected = obj_bool(map, "selected").unwrap_or(false);
            let clickable = obj_bool(map, "clickable").unwrap_or(false);
            let sw = create_empty_clip(activation, parent, &id);
            if let Some(s) = sw {
                let _ = s.set(
                    AvmString::new_utf8(activation.gc(), "_x"),
                    Avm1Value::Number(x),
                    activation,
                );
                let _ = s.set(
                    AvmString::new_utf8(activation.gc(), "_y"),
                    Avm1Value::Number(y),
                    activation,
                );
                let _ = s.set(
                    AvmString::new_utf8(activation.gc(), "__ohWidth"),
                    Avm1Value::Number(w),
                    activation,
                );
                let _ = s.set(
                    AvmString::new_utf8(activation.gc(), "__ohHeight"),
                    Avm1Value::Number(h),
                    activation,
                );
                draw_color_swatch(activation, s, w, h, rgb, selected);
                let _ = s.set(
                    AvmString::new_utf8(activation.gc(), "useHandCursor"),
                    Avm1Value::Bool(clickable),
                    activation,
                );
                if clickable {
                    bind_button_click_or_release(activation, s, menu_id, &id, "click", None);
                }
            }
            sw
        }
        "ColorGrid" | "color_grid" => {
            let cols = obj_u32(map, "cols").unwrap_or(1).max(1);
            let rows = obj_u32(map, "rows").unwrap_or(1).max(1);
            let colors = obj_u32_list(map, "colors");
            let selected = obj_i32(map, "selected");
            let cg = create_empty_clip(activation, parent, &id);
            if let Some(g) = cg {
                let _ = g.set(
                    AvmString::new_utf8(activation.gc(), "_x"),
                    Avm1Value::Number(x),
                    activation,
                );
                let _ = g.set(
                    AvmString::new_utf8(activation.gc(), "_y"),
                    Avm1Value::Number(y),
                    activation,
                );
                let _ = g.set(
                    AvmString::new_utf8(activation.gc(), "__ohWidth"),
                    Avm1Value::Number(w),
                    activation,
                );
                let _ = g.set(
                    AvmString::new_utf8(activation.gc(), "__ohHeight"),
                    Avm1Value::Number(h),
                    activation,
                );
                let _ = g.set(
                    AvmString::new_utf8(activation.gc(), "__ohCols"),
                    Avm1Value::Number(f64::from(cols)),
                    activation,
                );
                let _ = g.set(
                    AvmString::new_utf8(activation.gc(), "__ohRows"),
                    Avm1Value::Number(f64::from(rows)),
                    activation,
                );
                draw_color_grid(
                    activation,
                    g,
                    menu_id,
                    &id,
                    w,
                    h,
                    cols,
                    rows,
                    &colors,
                    selected,
                );
            }
            cg
        }
        "Container" | "container" => {
            let visible = obj_bool(map, "visible").unwrap_or(true);
            let wheel_events = obj_bool(map, "wheel_events").unwrap_or(false);
            let sub_children = obj_list(map, "children").unwrap_or(&[]);
            let cont = create_empty_clip(activation, parent, &id);
            if let Some(c) = cont {
                let _ = c.set(
                    AvmString::new_utf8(activation.gc(), "_x"),
                    Avm1Value::Number(x),
                    activation,
                );
                let _ = c.set(
                    AvmString::new_utf8(activation.gc(), "_y"),
                    Avm1Value::Number(y),
                    activation,
                );
                let _ = c.set(
                    AvmString::new_utf8(activation.gc(), "_visible"),
                    Avm1Value::Bool(visible),
                    activation,
                );
                let _ = c.set(
                    AvmString::new_utf8(activation.gc(), "__ohWidth"),
                    Avm1Value::Number(w),
                    activation,
                );
                let _ = c.set(
                    AvmString::new_utf8(activation.gc(), "__ohHeight"),
                    Avm1Value::Number(h),
                    activation,
                );
                if wheel_events {
                    register_mouse_wheel_listener(activation, menu_id, &id, c);
                }
                for (i, sub) in sub_children.iter().enumerate() {
                    let is_dropdown = matches!(sub, Value::Object(m) if obj_str(m, "kind") == Some("Dropdown"));
                    if !is_dropdown {
                        mount_widget(activation, menu_id, c, sub, colour_table, i);
                    }
                }
                for (i, sub) in sub_children.iter().enumerate() {
                    let is_dropdown = matches!(sub, Value::Object(m) if obj_str(m, "kind") == Some("Dropdown"));
                    if is_dropdown {
                        mount_widget(activation, menu_id, c, sub, colour_table, i);
                    }
                }
            }
            cont
        }
        _ => None,
    };

    if let Some(obj) = widget_obj {
        if matches!(
            kind,
            "Button"
                | "Checkbox"
                | "Dropdown"
                | "TextInput"
                | "SearchBar"
                | "Slider"
                | "ProgressBar"
                | "Label"
                | "Divider"
        ) {
            align_widget_visual_center(activation, obj, y, h);
            if kind == "Dropdown" {
                style_and_raise_dropdown_popup(activation, obj);
            }
        }
        activation
            .context
            .external_interface
            .register_custom_menu_widget(menu_id, &id, obj);
    }
}

fn apply_progress_bar_state<'gc>(
    activation: &mut Avm1Activation<'_, 'gc>,
    bar: Avm1Object<'gc>,
    fraction: f64,
    tint_rgb: Option<u32>,
) {
    let pct = fraction.clamp(0.0, 1.0) * 100.0;
    let _ = bar.set(
        AvmString::new_utf8(activation.gc(), "value"),
        Avm1Value::Number(fraction.clamp(0.0, 1.0)),
        activation,
    );
    if let Ok(inner_val) = bar.get(AvmString::new_utf8(activation.gc(), "mc_bar"), activation)
        && let Some(inner) = inner_val.as_object(activation)
    {
        let _ = inner.set(
            AvmString::new_utf8(activation.gc(), "_xscale"),
            Avm1Value::Number(pct),
            activation,
        );
        if let Some(rgb) = tint_rgb
            && let Some(dobj) = inner.as_display_object()
        {
            apply_tint_rgb(dobj, rgb);
        }
    } else if let Some(rgb) = tint_rgb
        && let Some(dobj) = bar.as_display_object()
    {
        apply_tint_rgb(dobj, rgb);
    }
}

fn apply_icon_slot_image<'gc>(
    activation: &mut Avm1Activation<'_, 'gc>,
    slot: Avm1Object<'gc>,
    image_url: &str,
) {
    let _ = slot.call_method(
        AvmString::new_utf8(activation.gc(), "setSlotIcon"),
        &[Avm1Value::String(AvmString::new_utf8(
            activation.gc(),
            image_url,
        ))],
        activation,
        ExecutionReason::Special,
    );
    if let Ok(icon_val) = slot.get(AvmString::new_utf8(activation.gc(), "mc_icon"), activation)
        && let Some(icon_obj) = icon_val.as_object(activation)
    {
        let _ = icon_obj.call_method(
            AvmString::new_utf8(activation.gc(), "loadMovie"),
            &[Avm1Value::String(AvmString::new_utf8(
                activation.gc(),
                image_url,
            ))],
            activation,
            ExecutionReason::Special,
        );
    }
}

/// Applies `MenuPatch` items (`Value::List`) in O(1) per widget and calls
/// `invalidateData()` / `invalidate()`. Returns the number of patches applied.
pub fn patch_custom_menu(
    context: &mut UpdateContext<'_>,
    menu_id: &str,
    patches: Value,
) -> usize {
    let Value::List(list) = patches else {
        return 0;
    };
    let Some(base_clip) = context.stage.root_clip() else {
        return 0;
    };
    let mut activation = Avm1Activation::from_nothing(
        context,
        Avm1ActivationIdentifier::root("[PatchCustomMenu]"),
        base_clip,
    );
    let mut applied = 0usize;

    for item in list {
        let Value::Object(map) = item else {
            continue;
        };
        let Some(kind) = obj_str(&map, "kind") else {
            continue;
        };
        let Some(widget_id) = obj_str(&map, "widget_id") else {
            continue;
        };
        let Some(widget) = activation
            .context
            .external_interface
            .get_custom_menu_widget(menu_id, widget_id)
        else {
            continue;
        };

        match kind {
            "SetText" => {
                let text = obj_str(&map, "text").unwrap_or("");
                let avm_s = Avm1Value::String(AvmString::new_utf8(activation.gc(), text));
                if let Ok(ti_val) = widget.get(
                    AvmString::new_utf8(activation.gc(), "textInput"),
                    &mut activation,
                ) && let Some(ti) = ti_val.as_object(&mut activation)
                {
                    let _ = ti.set(
                        AvmString::new_utf8(activation.gc(), "text"),
                        avm_s,
                        &mut activation,
                    );
                } else {
                    let _ = widget.set(
                        AvmString::new_utf8(activation.gc(), "text"),
                        avm_s,
                        &mut activation,
                    );
                }
                let _ = widget.set(
                    AvmString::new_utf8(activation.gc(), "label"),
                    avm_s,
                    &mut activation,
                );
                if let Ok(tf_val) = widget.get(
                    AvmString::new_utf8(activation.gc(), "textField"),
                    &mut activation,
                ) && let Some(tf) = tf_val.as_object(&mut activation)
                {
                    let _ = tf.set(
                        AvmString::new_utf8(activation.gc(), "text"),
                        avm_s,
                        &mut activation,
                    );
                }
                if let Ok(slot_tf_val) = widget.get(
                    AvmString::new_utf8(activation.gc(), "__ohSlotLabel"),
                    &mut activation,
                ) && let Some(slot_tf) = slot_tf_val.as_object(&mut activation)
                {
                    let _ = slot_tf.set(
                        AvmString::new_utf8(activation.gc(), "text"),
                        avm_s,
                        &mut activation,
                    );
                }
                let _ = widget.call_method(
                    AvmString::new_utf8(activation.gc(), "setText"),
                    &[avm_s],
                    &mut activation,
                    ExecutionReason::Special,
                );
                let _ = widget.call_method(
                    AvmString::new_utf8(activation.gc(), "setLabel"),
                    &[avm_s],
                    &mut activation,
                    ExecutionReason::Special,
                );
                let _ = widget.call_method(
                    AvmString::new_utf8(activation.gc(), "invalidate"),
                    &[],
                    &mut activation,
                    ExecutionReason::Special,
                );
                applied += 1;
            }
            "SetChecked" => {
                let checked = obj_bool(&map, "checked").unwrap_or(false);
                let _ = widget.set(
                    AvmString::new_utf8(activation.gc(), "selected"),
                    Avm1Value::Bool(checked),
                    &mut activation,
                );
                let _ = widget.call_method(
                    AvmString::new_utf8(activation.gc(), "setIsSelected"),
                    &[Avm1Value::Bool(checked)],
                    &mut activation,
                    ExecutionReason::Special,
                );
                let _ = widget.call_method(
                    AvmString::new_utf8(activation.gc(), "invalidate"),
                    &[],
                    &mut activation,
                    ExecutionReason::Special,
                );
                applied += 1;
            }
            "SetValue" => {
                let value = obj_f64(&map, "value").unwrap_or(0.0);
                let _ = widget.set(
                    AvmString::new_utf8(activation.gc(), "value"),
                    Avm1Value::Number(value),
                    &mut activation,
                );
                let _ = widget.set(
                    AvmString::new_utf8(activation.gc(), "selectedIndex"),
                    Avm1Value::Number(value),
                    &mut activation,
                );
                if value >= 0.0
                    && let Ok(dp_val) = widget.get(
                        AvmString::new_utf8(activation.gc(), "dataProvider"),
                        &mut activation,
                    )
                    && let Some(dp) = dp_val.as_object(&mut activation)
                {
                    let idx_key = AvmString::new_utf8(
                        activation.gc(),
                        &(value as usize).to_string(),
                    );
                    if let Ok(item_val) = dp.get(idx_key, &mut activation) {
                        let lbl_val = if let Some(item_obj) = item_val.as_object(&mut activation) {
                            item_obj
                                .get(
                                    AvmString::new_utf8(activation.gc(), "label"),
                                    &mut activation,
                                )
                                .ok()
                                .filter(|v| !matches!(v, Avm1Value::Undefined | Avm1Value::Null))
                        } else if matches!(item_val, Avm1Value::String(_)) {
                            Some(item_val)
                        } else {
                            None
                        };
                        if let Some(lbl) = lbl_val {
                            let _ = widget.set(
                                AvmString::new_utf8(activation.gc(), "label"),
                                lbl,
                                &mut activation,
                            );
                            if let Ok(tf_val) = widget.get(
                                AvmString::new_utf8(activation.gc(), "textField"),
                                &mut activation,
                            ) && let Some(tf) = tf_val.as_object(&mut activation)
                            {
                                let _ = tf.set(
                                    AvmString::new_utf8(activation.gc(), "text"),
                                    lbl,
                                    &mut activation,
                                );
                            }
                        }
                    }
                    let _ = widget.call_method(
                        AvmString::new_utf8(activation.gc(), "invalidateData"),
                        &[],
                        &mut activation,
                        ExecutionReason::Special,
                    );
                }
                let _ = widget.call_method(
                    AvmString::new_utf8(activation.gc(), "setCurrentValue"),
                    &[Avm1Value::Number(value)],
                    &mut activation,
                    ExecutionReason::Special,
                );
                if let Ok(cnt_val) = widget.get(
                    AvmString::new_utf8(activation.gc(), "__ohRadioCount"),
                    &mut activation,
                ) && let Ok(cnt) = cnt_val.coerce_to_f64(&mut activation)
                    && cnt.is_finite()
                    && cnt > 0.0
                {
                    let target_idx = if value.is_finite() && value >= 0.0 {
                        Some(value as usize)
                    } else {
                        None
                    };
                    let n = (cnt as usize).min(256);
                    for i in 0..n {
                        if target_idx == Some(i) {
                            continue;
                        }
                        let rb_name = format!("{widget_id}_{i}");
                        if let Ok(rb_val) = widget.get(
                            AvmString::new_utf8(activation.gc(), &rb_name),
                            &mut activation,
                        ) && let Some(rb) = rb_val.as_object(&mut activation)
                        {
                            let _ = rb.set(
                                AvmString::new_utf8(activation.gc(), "selected"),
                                Avm1Value::Bool(false),
                                &mut activation,
                            );
                            let _ = rb.call_method(
                                AvmString::new_utf8(activation.gc(), "invalidate"),
                                &[],
                                &mut activation,
                                ExecutionReason::Special,
                            );
                        }
                    }
                    if let Some(i) = target_idx.filter(|&idx| idx < n) {
                        let rb_name = format!("{widget_id}_{i}");
                        if let Ok(rb_val) = widget.get(
                            AvmString::new_utf8(activation.gc(), &rb_name),
                            &mut activation,
                        ) && let Some(rb) = rb_val.as_object(&mut activation)
                        {
                            let _ = rb.set(
                                AvmString::new_utf8(activation.gc(), "selected"),
                                Avm1Value::Bool(true),
                                &mut activation,
                            );
                            let _ = rb.call_method(
                                AvmString::new_utf8(activation.gc(), "invalidate"),
                                &[],
                                &mut activation,
                                ExecutionReason::Special,
                            );
                        }
                    }
                }
                let _ = widget.call_method(
                    AvmString::new_utf8(activation.gc(), "invalidate"),
                    &[],
                    &mut activation,
                    ExecutionReason::Special,
                );
                applied += 1;
            }
            "SetRows" => {
                let rows = obj_list(&map, "rows").unwrap_or(&[]);
                let is_dropdown = widget
                    .get(
                        AvmString::new_utf8(activation.gc(), "__ohDropdownWidth"),
                        &mut activation,
                    )
                    .ok()
                    .and_then(|v| v.coerce_to_f64(&mut activation).ok())
                    .is_some_and(|v| v.is_finite());
                let dp = Avm1ArrayBuilder::new(&mut activation).with(
                    rows.iter().enumerate().map(|(idx, v)| match v {
                        Value::String(s) if is_dropdown => {
                            let obj = Avm1Object::new(
                                &activation.context.strings,
                                Some(activation.prototypes().object),
                            );
                            let _ = obj.set(
                                AvmString::new_utf8(activation.gc(), "label"),
                                Avm1Value::String(AvmString::new_utf8(activation.gc(), s)),
                                &mut activation,
                            );
                            let _ = obj.set(
                                AvmString::new_utf8(activation.gc(), "data"),
                                Avm1Value::Number(idx as f64),
                                &mut activation,
                            );
                            Avm1Value::Object(obj)
                        }
                        _ => value_to_avm1(&mut activation, v),
                    }),
                );
                let dp_val: Avm1Value<'_> = dp.into();
                let _ = widget.set(
                    AvmString::new_utf8(activation.gc(), "dataProvider"),
                    dp_val,
                    &mut activation,
                );
                let _ = widget.call_method(
                    AvmString::new_utf8(activation.gc(), "setData"),
                    &[dp_val],
                    &mut activation,
                    ExecutionReason::Special,
                );
                let _ = widget.call_method(
                    AvmString::new_utf8(activation.gc(), "invalidateData"),
                    &[],
                    &mut activation,
                    ExecutionReason::Special,
                );
                let _ = widget.call_method(
                    AvmString::new_utf8(activation.gc(), "invalidate"),
                    &[],
                    &mut activation,
                    ExecutionReason::Special,
                );
                applied += 1;
            }
            "SetVisible" => {
                let visible = obj_bool(&map, "visible").unwrap_or(true);
                let _ = widget.set(
                    AvmString::new_utf8(activation.gc(), "_visible"),
                    Avm1Value::Bool(visible),
                    &mut activation,
                );
                let _ = widget.set(
                    AvmString::new_utf8(activation.gc(), "visible"),
                    Avm1Value::Bool(visible),
                    &mut activation,
                );
                applied += 1;
            }
            "SetEnabled" => {
                let enabled = obj_bool(&map, "enabled").unwrap_or(true);
                let _ = widget.set(
                    AvmString::new_utf8(activation.gc(), "disabled"),
                    Avm1Value::Bool(!enabled),
                    &mut activation,
                );
                let _ = widget.set(
                    AvmString::new_utf8(activation.gc(), "enabled"),
                    Avm1Value::Bool(enabled),
                    &mut activation,
                );
                let _ = widget.call_method(
                    AvmString::new_utf8(activation.gc(), "setIsDisabled"),
                    &[Avm1Value::Bool(!enabled)],
                    &mut activation,
                    ExecutionReason::Special,
                );
                let _ = widget.call_method(
                    AvmString::new_utf8(activation.gc(), "setEnabled"),
                    &[Avm1Value::Bool(enabled)],
                    &mut activation,
                    ExecutionReason::Special,
                );
                let _ = widget.call_method(
                    AvmString::new_utf8(activation.gc(), "invalidate"),
                    &[],
                    &mut activation,
                    ExecutionReason::Special,
                );
                applied += 1;
            }
            "SetImage" => {
                let image_url = obj_str(&map, "image_url").unwrap_or("");
                let is_viewport = widget
                    .get(
                        AvmString::new_utf8(activation.gc(), "__ohViewportBmp"),
                        &mut activation,
                    )
                    .ok()
                    .and_then(|v| v.as_object(&mut activation))
                    .is_some();
                if is_viewport {
                    let w = widget
                        .get(
                            AvmString::new_utf8(activation.gc(), "__ohWidth"),
                            &mut activation,
                        )
                        .ok()
                        .and_then(|v| v.coerce_to_f64(&mut activation).ok())
                        .filter(|v| v.is_finite() && *v > 0.0)
                        .unwrap_or(100.0);
                    let h = widget
                        .get(
                            AvmString::new_utf8(activation.gc(), "__ohHeight"),
                            &mut activation,
                        )
                        .ok()
                        .and_then(|v| v.coerce_to_f64(&mut activation).ok())
                        .filter(|v| v.is_finite() && *v > 0.0)
                        .unwrap_or(100.0);
                    load_viewport_bitmap(&mut activation, widget, image_url, w, h);
                } else {
                    apply_icon_slot_image(&mut activation, widget, image_url);
                }
                applied += 1;
            }
            "SetProgress" => {
                let fraction = obj_f64(&map, "fraction").unwrap_or(0.0);
                let tint_rgb = obj_u32(&map, "tint_rgb");
                apply_progress_bar_state(&mut activation, widget, fraction, tint_rgb);
                applied += 1;
            }
            "SetColor" | "set_color" => {
                let rgb = obj_u32(&map, "rgb").unwrap_or(0);
                let selected = obj_bool(&map, "selected").unwrap_or_else(|| {
                    widget
                        .get(
                            AvmString::new_utf8(activation.gc(), "__ohSelected"),
                            &mut activation,
                        )
                        .is_ok_and(|v| v.as_bool(activation.swf_version()))
                });
                let w = widget
                    .get(
                        AvmString::new_utf8(activation.gc(), "__ohWidth"),
                        &mut activation,
                    )
                    .ok()
                    .and_then(|v| v.coerce_to_f64(&mut activation).ok())
                    .filter(|v| v.is_finite() && *v > 0.0)
                    .unwrap_or(32.0);
                let h = widget
                    .get(
                        AvmString::new_utf8(activation.gc(), "__ohHeight"),
                        &mut activation,
                    )
                    .ok()
                    .and_then(|v| v.coerce_to_f64(&mut activation).ok())
                    .filter(|v| v.is_finite() && *v > 0.0)
                    .unwrap_or(32.0);
                draw_color_swatch(&mut activation, widget, w, h, rgb, selected);
                applied += 1;
            }
            "SetColors" | "set_colors" => {
                let colors = obj_u32_list(&map, "colors");
                let selected = obj_i32(&map, "selected");
                let w = widget
                    .get(
                        AvmString::new_utf8(activation.gc(), "__ohWidth"),
                        &mut activation,
                    )
                    .ok()
                    .and_then(|v| v.coerce_to_f64(&mut activation).ok())
                    .filter(|v| v.is_finite() && *v > 0.0)
                    .unwrap_or(100.0);
                let h = widget
                    .get(
                        AvmString::new_utf8(activation.gc(), "__ohHeight"),
                        &mut activation,
                    )
                    .ok()
                    .and_then(|v| v.coerce_to_f64(&mut activation).ok())
                    .filter(|v| v.is_finite() && *v > 0.0)
                    .unwrap_or(100.0);
                let cols = widget
                    .get(
                        AvmString::new_utf8(activation.gc(), "__ohCols"),
                        &mut activation,
                    )
                    .ok()
                    .and_then(|v| v.coerce_to_f64(&mut activation).ok())
                    .filter(|v| v.is_finite() && *v >= 1.0)
                    .map(|v| v as u32)
                    .unwrap_or(1);
                let rows = widget
                    .get(
                        AvmString::new_utf8(activation.gc(), "__ohRows"),
                        &mut activation,
                    )
                    .ok()
                    .and_then(|v| v.coerce_to_f64(&mut activation).ok())
                    .filter(|v| v.is_finite() && *v >= 1.0)
                    .map(|v| v as u32)
                    .unwrap_or(1);
                draw_color_grid(
                    &mut activation,
                    widget,
                    menu_id,
                    widget_id,
                    w,
                    h,
                    cols,
                    rows,
                    &colors,
                    selected,
                );
                applied += 1;
            }
            "SetTextColor" | "set_text_color" => {
                let rgb = obj_u32(&map, "rgb").unwrap_or(0xD8E6F2) & 0xFFFFFF;
                let _ = widget.set(
                    AvmString::new_utf8(activation.gc(), "textColor"),
                    Avm1Value::Number(f64::from(rgb)),
                    &mut activation,
                );
                if let Ok(tf_val) = widget.get(
                    AvmString::new_utf8(activation.gc(), "textField"),
                    &mut activation,
                ) && let Some(tf) = tf_val.as_object(&mut activation)
                {
                    let _ = tf.set(
                        AvmString::new_utf8(activation.gc(), "textColor"),
                        Avm1Value::Number(f64::from(rgb)),
                        &mut activation,
                    );
                }
                applied += 1;
            }
            "SetAlpha" | "set_alpha" => {
                let alpha = obj_f64(&map, "alpha").unwrap_or(100.0).clamp(0.0, 100.0);
                let _ = widget.set(
                    AvmString::new_utf8(activation.gc(), "_alpha"),
                    Avm1Value::Number(alpha),
                    &mut activation,
                );
                applied += 1;
            }
            "SetSelected" | "set_selected" => {
                let selected = obj_bool(&map, "selected").unwrap_or(false);
                let _ = widget.set(
                    AvmString::new_utf8(activation.gc(), "selected"),
                    Avm1Value::Bool(selected),
                    &mut activation,
                );
                let _ = widget.call_method(
                    AvmString::new_utf8(activation.gc(), "setIsSelected"),
                    &[Avm1Value::Bool(selected)],
                    &mut activation,
                    ExecutionReason::Special,
                );
                if widget
                    .get(
                        AvmString::new_utf8(activation.gc(), "__ohRgb"),
                        &mut activation,
                    )
                    .ok()
                    .and_then(|v| v.coerce_to_f64(&mut activation).ok())
                    .is_some_and(|v| v.is_finite())
                {
                    let rgb = obj_u32(
                        &[(
                            "rgb".to_string(),
                            Value::Number(
                                widget
                                    .get(
                                        AvmString::new_utf8(activation.gc(), "__ohRgb"),
                                        &mut activation,
                                    )
                                    .ok()
                                    .and_then(|v| v.coerce_to_f64(&mut activation).ok())
                                    .unwrap_or(0.0),
                            ),
                        )]
                        .into_iter()
                        .collect(),
                        "rgb",
                    )
                    .unwrap_or(0);
                    let w = widget
                        .get(
                            AvmString::new_utf8(activation.gc(), "__ohWidth"),
                            &mut activation,
                        )
                        .ok()
                        .and_then(|v| v.coerce_to_f64(&mut activation).ok())
                        .filter(|v| v.is_finite() && *v > 0.0)
                        .unwrap_or(32.0);
                    let h = widget
                        .get(
                            AvmString::new_utf8(activation.gc(), "__ohHeight"),
                            &mut activation,
                        )
                        .ok()
                        .and_then(|v| v.coerce_to_f64(&mut activation).ok())
                        .filter(|v| v.is_finite() && *v > 0.0)
                        .unwrap_or(32.0);
                    draw_color_swatch(&mut activation, widget, w, h, rgb, selected);
                } else {
                    update_selection_border(&mut activation, widget, selected);
                }
                let _ = widget.call_method(
                    AvmString::new_utf8(activation.gc(), "invalidate"),
                    &[],
                    &mut activation,
                    ExecutionReason::Special,
                );
                applied += 1;
            }
            "SetQuality" | "set_quality" => {
                let quality = obj_u32(&map, "quality").unwrap_or(0);
                let _ = widget.set(
                    AvmString::new_utf8(activation.gc(), "quality"),
                    Avm1Value::Number(f64::from(quality)),
                    &mut activation,
                );
                let _ = widget.call_method(
                    AvmString::new_utf8(activation.gc(), "setQuality"),
                    &[Avm1Value::Number(f64::from(quality))],
                    &mut activation,
                    ExecutionReason::Special,
                );
                let _ = widget.call_method(
                    AvmString::new_utf8(activation.gc(), "invalidate"),
                    &[],
                    &mut activation,
                    ExecutionReason::Special,
                );
                applied += 1;
            }
            "SetFocus" | "set_focus" => {
                let focus_target = widget
                    .get(
                        AvmString::new_utf8(activation.gc(), "textInput"),
                        &mut activation,
                    )
                    .ok()
                    .and_then(|v| v.as_object(&mut activation))
                    .or_else(|| {
                        widget
                            .get(
                                AvmString::new_utf8(activation.gc(), "textField"),
                                &mut activation,
                            )
                            .ok()
                            .and_then(|v| v.as_object(&mut activation))
                    })
                    .unwrap_or(widget);
                if let Some(sel) = avm1_object_at_path(&mut activation, "Selection") {
                    let _ = sel.call_method(
                        AvmString::new_utf8(activation.gc(), "setFocus"),
                        &[Avm1Value::Object(focus_target)],
                        &mut activation,
                        ExecutionReason::Special,
                    );
                }
                applied += 1;
            }
            _ => {}
        }
    }

    applied
}

/// Shows or hides `_root.openheroMenuHost.<menu_id>`. When hidden, clears
/// `onEnterFrame` handlers on the menu subtree so hidden menus cost zero
/// tick/render time. Returns stage bounds when visible or `None` when hidden.
pub fn set_custom_menu_visible(
    context: &mut UpdateContext<'_>,
    menu_id: &str,
    visible: bool,
) -> Option<[f32; 4]> {
    let base_clip = context.stage.root_clip()?;
    let mut activation = Avm1Activation::from_nothing(
        context,
        Avm1ActivationIdentifier::root("[SetCustomMenuVisible]"),
        base_clip,
    );
    let path = format!("_root.{HOST_NAME}.{menu_id}");
    let menu_obj = avm1_object_at_path(&mut activation, &path)?;
    let was_visible = menu_obj
        .get(
            AvmString::new_utf8(activation.gc(), "_visible"),
            &mut activation,
        )
        .map_or(true, |v| v.as_bool(activation.swf_version()));
    if !visible {
        close_open_dropdowns(&mut activation, menu_id);
        let _ = menu_obj.call_method(
            AvmString::new_utf8(activation.gc(), "stopDrag"),
            &[],
            &mut activation,
            ExecutionReason::Special,
        );
        if was_visible {
            clear_menu_focus(&mut activation, menu_obj);
        }
    }
    if let Ok(blocker_val) = menu_obj.get(
        AvmString::new_utf8(activation.gc(), "__ohModalBlocker"),
        &mut activation,
    ) && let Some(blocker) = blocker_val.as_object(&mut activation)
    {
        let _ = blocker.set(
            AvmString::new_utf8(activation.gc(), "_visible"),
            Avm1Value::Bool(visible),
            &mut activation,
        );
    }
    let _ = menu_obj.set(
        AvmString::new_utf8(activation.gc(), "_visible"),
        Avm1Value::Bool(visible),
        &mut activation,
    );
    let _ = menu_obj.set(
        AvmString::new_utf8(activation.gc(), "visible"),
        Avm1Value::Bool(visible),
        &mut activation,
    );
    if !visible {
        if let Some(dobj) = menu_obj.as_display_object() {
            clear_on_enter_frame_recursive(dobj, &mut activation);
        }
        return None;
    }
    if let Some(dobj) = menu_obj.as_display_object() {
        restore_on_enter_frame_recursive(dobj, &mut activation);
    }
    Some(menu_bounds_from_clip(&mut activation, menu_obj))
}

/// Disposes any `img://rtt_*` `BitmapData` instances owned by the menu, removes
/// it from `DepthManager`, calls `removeMovieClip()`, and clears lookup entries.
pub fn unmount_custom_menu(context: &mut UpdateContext<'_>, menu_id: &str) -> bool {
    let Some(base_clip) = context.stage.root_clip() else {
        return false;
    };
    let mut activation = Avm1Activation::from_nothing(
        context,
        Avm1ActivationIdentifier::root("[UnmountCustomMenu]"),
        base_clip,
    );
    let path = format!("_root.{HOST_NAME}.{menu_id}");
    let Some(menu_obj) = avm1_object_at_path(&mut activation, &path) else {
        activation
            .context
            .external_interface
            .remove_custom_menu_widgets(menu_id);
        return false;
    };

    let was_visible = menu_obj
        .get(
            AvmString::new_utf8(activation.gc(), "_visible"),
            &mut activation,
        )
        .map_or(true, |v| v.as_bool(activation.swf_version()));
    close_open_dropdowns(&mut activation, menu_id);
    let _ = menu_obj.call_method(
        AvmString::new_utf8(activation.gc(), "stopDrag"),
        &[],
        &mut activation,
        ExecutionReason::Special,
    );
    if was_visible {
        clear_menu_focus(&mut activation, menu_obj);
    }

    cleanup_mouse_listeners(&mut activation, menu_obj);

    if let Ok(blocker_val) = menu_obj.get(
        AvmString::new_utf8(activation.gc(), "__ohModalBlocker"),
        &mut activation,
    ) && let Some(blocker) = blocker_val.as_object(&mut activation)
    {
        let _ = blocker.call_method(
            AvmString::new_utf8(activation.gc(), "removeMovieClip"),
            &[],
            &mut activation,
            ExecutionReason::Special,
        );
    }

    if let Some(dobj) = menu_obj.as_display_object() {
        let mc = activation.gc();
        activation
            .context
            .external_interface
            .dispose_rtt_bitmaps_for_clip(mc, dobj);
    }

    register_with_depth_manager(&mut activation, menu_obj, false);
    let _ = menu_obj.call_method(
        AvmString::new_utf8(activation.gc(), "removeMovieClip"),
        &[],
        &mut activation,
        ExecutionReason::Special,
    );
    activation
        .context
        .external_interface
        .remove_custom_menu_widgets(menu_id);
    true
}
