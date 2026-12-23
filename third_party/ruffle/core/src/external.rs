use crate::avm1::Value as Avm1Value;
use crate::avm1::{Activation as Avm1Activation, ActivationIdentifier as Avm1ActivationIdentifier};
use crate::avm1::{ArrayBuilder as Avm1ArrayBuilder, Error as Avm1Error, Object as Avm1Object};
use crate::avm2::activation::Activation as Avm2Activation;
use crate::avm2::error::Error as Avm2Error;
use crate::avm2::object::{
    ArrayObject as Avm2ArrayObject, FunctionObject as Avm2FunctionObject,
    ScriptObject as Avm2ScriptObject, TObject as _,
};
use crate::avm2::{Avm2, FunctionArgs, Value as Avm2Value};
use crate::context::UpdateContext;
use crate::display_object::TDisplayObject as _;
use crate::string::AvmString;
use gc_arena::Collect;
use std::borrow::Cow;
use std::collections::BTreeMap;
use std::rc::Rc;

/// An intermediate format of representing shared data between ActionScript and elsewhere.
///
/// Regardless of the capabilities of both sides, all data will be translated to this potentially
/// lossy format. Any recursion or additional metadata in ActionScript will not be translated.
#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    Undefined,
    Null,
    Bool(bool),
    Number(f64),
    String(String),
    Object(BTreeMap<String, Value>),
    List(Vec<Value>),
}

impl From<AvmString<'_>> for Value {
    fn from(string: AvmString<'_>) -> Self {
        Value::String(string.to_string())
    }
}

impl From<String> for Value {
    fn from(string: String) -> Self {
        Value::String(string)
    }
}

impl From<&'static str> for Value {
    fn from(string: &'static str) -> Self {
        Value::String(string.into())
    }
}

impl From<bool> for Value {
    fn from(value: bool) -> Self {
        Value::Bool(value)
    }
}

impl From<f64> for Value {
    fn from(value: f64) -> Self {
        Value::Number(value)
    }
}

impl From<f32> for Value {
    fn from(value: f32) -> Self {
        Value::Number(f64::from(value))
    }
}

impl From<u8> for Value {
    fn from(value: u8) -> Self {
        Value::Number(f64::from(value))
    }
}

impl From<i16> for Value {
    fn from(value: i16) -> Self {
        Value::Number(f64::from(value))
    }
}

impl From<u16> for Value {
    fn from(value: u16) -> Self {
        Value::Number(f64::from(value))
    }
}

impl From<i32> for Value {
    fn from(value: i32) -> Self {
        Value::Number(f64::from(value))
    }
}

impl From<i64> for Value {
    fn from(value: i64) -> Self {
        Value::Number(value as f64)
    }
}

impl From<u32> for Value {
    fn from(value: u32) -> Self {
        Value::Number(f64::from(value))
    }
}

impl From<usize> for Value {
    fn from(value: usize) -> Self {
        Value::Number(value as f64)
    }
}

impl From<BTreeMap<String, Value>> for Value {
    fn from(value: BTreeMap<String, Value>) -> Self {
        Value::Object(value)
    }
}

impl From<Vec<Value>> for Value {
    fn from(value: Vec<Value>) -> Self {
        Value::List(value)
    }
}

impl Value {
    pub fn from_avm1<'gc>(
        activation: &mut Avm1Activation<'_, 'gc>,
        value: Avm1Value<'gc>,
    ) -> Result<Value, Avm1Error<'gc>> {
        Ok(match value {
            Avm1Value::Undefined => Value::Undefined,
            Avm1Value::Null => Value::Null,
            Avm1Value::Bool(value) => value.into(),
            Avm1Value::Number(value) => value.into(),
            Avm1Value::String(value) => Value::String(value.to_string()),
            // FA-01: preserve MovieClip references as their target path string
            // instead of silently dropping them to Value::Null.
            Avm1Value::MovieClip(mc) => Value::String(mc.path().to_string()),
            Avm1Value::Object(object) if object.is_native_array() => {
                let length = object.length(activation)?;
                let values: Result<Vec<_>, Avm1Error<'gc>> = (0..length)
                    .map(|i| {
                        let element = object.get_element(activation, i);
                        Value::from_avm1(activation, element)
                    })
                    .collect();
                Value::List(values?)
            }
            Avm1Value::Object(object) => {
                let keys = object.get_keys(activation, false);
                let mut values = BTreeMap::new();
                for key in keys {
                    let value = object.get(key, activation)?;
                    values.insert(key.to_string(), Value::from_avm1(activation, value)?);
                }
                Value::Object(values)
            }
        })
    }

    pub fn into_avm1<'gc>(self, activation: &mut Avm1Activation<'_, 'gc>) -> Avm1Value<'gc> {
        self.into_avm1_with(activation, true)
    }

    /// The value as Scaleform's Invoke and SetVariable hand it to a movie,
    /// with every string kept as it is. Flash Player's ExternalInterface
    /// turns a blank string into "null" for movies before SWF 9, and
    /// [`Value::into_avm1`] copies that. Scaleform has no such rule, so a
    /// game that clears a text line by sending "" or " " would otherwise
    /// print "null" in it. (OpenHero patch.)
    pub fn into_avm1_direct<'gc>(self, activation: &mut Avm1Activation<'_, 'gc>) -> Avm1Value<'gc> {
        self.into_avm1_with(activation, false)
    }

    fn into_avm1_with<'gc>(
        self,
        activation: &mut Avm1Activation<'_, 'gc>,
        blank_is_null: bool,
    ) -> Avm1Value<'gc> {
        match self {
            Value::Undefined => Avm1Value::Undefined,
            Value::Null => Avm1Value::Null,
            Value::Bool(value) => Avm1Value::Bool(value),
            Value::Number(value) => Avm1Value::Number(value),
            Value::String(value) => {
                let value =
                    if blank_is_null && activation.swf_version() < 9 && value.trim().is_empty() {
                        Cow::Borrowed("null")
                    } else {
                        Cow::Owned(value)
                    };

                Avm1Value::String(AvmString::new_utf8(activation.gc(), value))
            }
            Value::Object(values) => {
                let object = Avm1Object::new(
                    &activation.context.strings,
                    Some(activation.prototypes().object),
                );
                for (key, value) in values {
                    let key = AvmString::new_utf8(activation.gc(), key);
                    let _ = object.set(
                        key,
                        value.into_avm1_with(activation, blank_is_null),
                        activation,
                    );
                }
                object.into()
            }
            Value::List(values) => Avm1ArrayBuilder::new(activation)
                .with(
                    values
                        .iter()
                        .map(|value| value.to_owned().into_avm1_with(activation, blank_is_null)),
                )
                .into(),
        }
    }

    pub fn from_avm2<'gc>(
        activation: &mut Avm2Activation<'_, 'gc>,
        value: Avm2Value<'gc>,
    ) -> Result<Value, Avm2Error<'gc>> {
        Ok(match value {
            Avm2Value::Undefined => Value::Undefined,
            Avm2Value::Null => Value::Null,
            Avm2Value::Bool(value) => value.into(),
            Avm2Value::Number(value) => value.into(),
            Avm2Value::Integer(value) => value.into(),
            Avm2Value::String(value) => Value::String(value.to_string()),
            Avm2Value::Object(obj) => {
                if let Some(array) = obj.as_array_storage() {
                    let length = array.length();
                    let values = (0..length)
                        .map(|i| {
                            // FIXME - is this right?
                            let element = array.get(i).unwrap_or(Avm2Value::Null);
                            Value::from_avm2(activation, element)
                        })
                        .collect::<Result<Vec<Value>, Avm2Error>>()?;
                    Value::List(values)
                } else if obj.as_script_object().is_some() {
                    let mut values = BTreeMap::new();

                    let mut last_index = obj.get_next_enumerant(0, activation)?;
                    while last_index != 0 {
                        let name = obj
                            .get_enumerant_name(last_index, activation)?
                            .coerce_to_string(activation)?;
                        let value = obj.get_enumerant_value(last_index, activation)?;

                        values.insert(name.to_string(), Value::from_avm2(activation, value)?);

                        last_index = obj.get_next_enumerant(last_index, activation)?;
                    }

                    Value::Object(values)
                } else {
                    tracing::warn!("from_avm2 needs to be implemented for Avm2Value::Object");
                    Value::Null
                }
            }
        })
    }

    pub fn into_avm2<'gc>(self, context: &mut UpdateContext<'gc>) -> Avm2Value<'gc> {
        match self {
            Value::Undefined => Avm2Value::Undefined,
            Value::Null => Avm2Value::Null,
            Value::Bool(value) => Avm2Value::Bool(value),
            Value::Number(value) => Avm2Value::Number(value),
            Value::String(value) => Avm2Value::String(AvmString::new_utf8(context.gc(), value)),
            Value::Object(values) => {
                let obj = Avm2ScriptObject::new_object(context);

                for (key, value) in values.into_iter() {
                    let key = AvmString::new_utf8(context.gc(), key);
                    let value = value.into_avm2(context);
                    obj.set_dynamic_property(key, value, context.gc());
                }
                Avm2Value::Object(obj)
            }
            Value::List(values) => {
                let storage = values
                    .iter()
                    .map(|value| value.to_owned().into_avm2(context))
                    .collect();

                Avm2ArrayObject::from_storage(context, storage).into()
            }
        }
    }
}

#[derive(Collect, Clone)]
#[collect(no_drop)]
pub enum Callback<'gc> {
    Avm1 {
        this: Avm1Value<'gc>,
        method: Avm1Object<'gc>,
    },
    Avm2 {
        method: Avm2FunctionObject<'gc>,
    },
}

impl<'gc> Callback<'gc> {
    pub fn call(
        &self,
        context: &mut UpdateContext<'gc>,
        name: &str,
        args: impl IntoIterator<Item = Value>,
    ) -> Value {
        match self {
            Callback::Avm1 { this, method } => {
                if let Some(base_clip) = context.stage.root_clip() {
                    let mut activation = Avm1Activation::from_nothing(
                        context,
                        Avm1ActivationIdentifier::root("[ExternalInterface]"),
                        base_clip,
                    );
                    let args: Vec<Avm1Value> = args
                        .into_iter()
                        // FA-02: preserve empty/whitespace strings in AVM1 callbacks.
                        .map(|v| v.into_avm1_direct(&mut activation))
                        .collect();
                    let name = AvmString::new_utf8(activation.gc(), name);
                    if let Ok(result) = method
                        .call(name, &mut activation, *this, &args)
                        .and_then(|value| Value::from_avm1(&mut activation, value))
                    {
                        return result;
                    }
                }
                Value::Null
            }
            Callback::Avm2 { method } => {
                let domain = context
                    .library
                    .library_for_movie(*context.root_swf)
                    .unwrap()
                    .avm2_domain();
                let mut activation = Avm2Activation::from_domain(context, domain);
                let args: Vec<Avm2Value> = args
                    .into_iter()
                    .map(|v| v.into_avm2(activation.context))
                    .collect();

                let result = method.call(
                    &mut activation,
                    Avm2Value::Null,
                    FunctionArgs::from_slice(&args),
                );
                match result.and_then(|value| Value::from_avm2(&mut activation, value)) {
                    Ok(result) => result,
                    Err(err) => {
                        Avm2::uncaught_error(
                            &mut activation,
                            None, // TODO do we need to set this?
                            err,
                            "Error in AVM2 external interface callback",
                        );
                        Value::Null
                    }
                }
            }
        }
    }
}

pub trait FsCommandProvider {
    fn on_fs_command(&self, command: &str, args: &str) -> bool;
}

pub struct NullFsCommandProvider;

impl FsCommandProvider for NullFsCommandProvider {
    fn on_fs_command(&self, _command: &str, _args: &str) -> bool {
        false
    }
}

pub trait ExternalInterfaceProvider {
    fn call_method(&self, context: &mut UpdateContext<'_>, name: &str, args: &[Value]) -> Value;

    fn on_callback_available(&self, name: &str);

    fn get_id(&self) -> Option<String>;
}

pub struct NullExternalInterfaceProvider;

#[derive(Collect, Clone)]
#[collect(no_drop)]
struct RttBitmapEntry<'gc> {
    bitmap: crate::bitmap::bitmap_data::BitmapData<'gc>,
    owner: Option<crate::display_object::DisplayObject<'gc>>,
}

impl<'gc> RttBitmapEntry<'gc> {
    fn is_alive(&self) -> bool {
        if self.bitmap.disposed() {
            return false;
        }
        if let Some(owner) = self.owner {
            if owner.avm1_removed() || owner.parent().is_none() {
                return false;
            }
        }
        true
    }
}

#[derive(Collect)]
#[collect(no_drop)]
pub struct ExternalInterface<'gc> {
    #[collect(require_static)]
    provider: Option<Rc<dyn ExternalInterfaceProvider>>,
    callbacks: BTreeMap<String, Callback<'gc>>,
    #[collect(require_static)]
    fs_commands: Box<dyn FsCommandProvider>,
    /// Live `img://rtt_*` BitmapData handles keyed by lowercase base address (before `:w,h`).
    rtt_bitmaps: BTreeMap<String, Vec<RttBitmapEntry<'gc>>>,
    /// Per-Player text translator hook (FA-14). Falls back to `TEXT_TRANSLATOR` if `None`.
    #[collect(require_static)]
    text_translator: Option<TextTranslator>,
    /// Per-Player `img://` image provider hook (FA-14 / AS-03). Falls back to `IMAGE_PROVIDER` if `None`.
    #[collect(require_static)]
    image_provider: Option<ImageProvider>,
    /// Per-movie creation timestamp used by `_root.getTimerExt`.
    #[collect(require_static)]
    movie_start: std::time::Instant,
    /// O(1) lookup table for custom menu widgets: `menu_id -> (widget_id -> Avm1Object)`.
    custom_menu_widgets: BTreeMap<String, BTreeMap<String, Avm1Object<'gc>>>,
}

impl<'gc> ExternalInterface<'gc> {
    pub fn new(
        provider: Option<Box<dyn ExternalInterfaceProvider>>,
        fs_commands: Box<dyn FsCommandProvider>,
    ) -> Self {
        Self {
            provider: provider.map(Rc::from),
            callbacks: Default::default(),
            fs_commands,
            rtt_bitmaps: BTreeMap::new(),
            text_translator: None,
            image_provider: None,
            movie_start: std::time::Instant::now(),
            custom_menu_widgets: BTreeMap::new(),
        }
    }

    pub fn set_text_translator(&mut self, translator: Option<TextTranslator>) {
        self.text_translator = translator;
    }

    pub fn text_translator(&self) -> Option<&TextTranslator> {
        self.text_translator.as_ref()
    }

    pub fn set_image_provider(&mut self, provider: Option<ImageProvider>) {
        self.image_provider = provider;
    }

    pub fn image_provider(&self) -> Option<&ImageProvider> {
        self.image_provider.as_ref()
    }

    pub fn elapsed_ms_f64(&self) -> f64 {
        self.movie_start.elapsed().as_secs_f64() * 1000.0
    }

    pub fn register_rtt_bitmap(
        &mut self,
        base_address: String,
        bitmap: crate::bitmap::bitmap_data::BitmapData<'gc>,
        owner: Option<crate::display_object::DisplayObject<'gc>>,
    ) {
        let entry = self.rtt_bitmaps.entry(base_address).or_default();
        entry.retain(|e| e.is_alive());
        entry.push(RttBitmapEntry { bitmap, owner });
    }

    /// Prune disposed or unloaded-owner `img://rtt_*` bitmap entries (FA-18).
    pub fn prune_rtt_bitmaps(&mut self) {
        self.rtt_bitmaps.retain(|_, list| {
            list.retain(|e| e.is_alive());
            !list.is_empty()
        });
    }

    /// Dispose and prune any `img://rtt_*` `BitmapData` instances owned by `root_clip`
    /// or any of its descendants.
    pub fn dispose_rtt_bitmaps_for_clip(
        &mut self,
        mc: &gc_arena::Mutation<'gc>,
        root_clip: crate::display_object::DisplayObject<'gc>,
    ) {
        fn is_descendant_or_self<'gc>(
            dobj: crate::display_object::DisplayObject<'gc>,
            ancestor: crate::display_object::DisplayObject<'gc>,
        ) -> bool {
            let mut cur = Some(dobj);
            while let Some(node) = cur {
                if crate::display_object::DisplayObject::ptr_eq(node, ancestor) {
                    return true;
                }
                cur = node.parent();
            }
            false
        }

        self.rtt_bitmaps.retain(|_, list| {
            list.retain(|e| {
                if let Some(owner) = e.owner
                    && is_descendant_or_self(owner, root_clip)
                {
                    e.bitmap.dispose(mc);
                    return false;
                }
                e.is_alive()
            });
            !list.is_empty()
        });
    }

    pub fn register_custom_menu_widget(
        &mut self,
        menu_id: &str,
        widget_id: &str,
        obj: Avm1Object<'gc>,
    ) {
        self.custom_menu_widgets
            .entry(menu_id.to_string())
            .or_default()
            .insert(widget_id.to_string(), obj);
    }

    pub fn get_custom_menu_widget(
        &self,
        menu_id: &str,
        widget_id: &str,
    ) -> Option<Avm1Object<'gc>> {
        self.custom_menu_widgets
            .get(menu_id)
            .and_then(|m| m.get(widget_id).copied())
    }

    pub fn custom_menu_widgets_for(&self, menu_id: &str) -> Vec<Avm1Object<'gc>> {
        self.custom_menu_widgets
            .get(menu_id)
            .map(|m| m.values().copied().collect())
            .unwrap_or_default()
    }

    pub fn remove_custom_menu_widgets(&mut self, menu_id: &str) {
        self.custom_menu_widgets.remove(menu_id);
    }

    /// The lookup key of an `img://rtt_*` address: lower case, without its
    /// `:w,h` size.
    fn rtt_key(base_address: &str) -> String {
        let rest = base_address.strip_prefix("img://").unwrap_or(base_address);
        let raw_path = match rest.rsplit_once(':') {
            Some((path, size)) if size.contains(',') => path,
            _ => rest,
        };
        format!(
            "img://{}",
            raw_path
                .replace('\\', "/")
                .trim_start_matches('/')
                .to_ascii_lowercase()
        )
    }

    /// The live bitmaps the movie holds for an `img://rtt_*` address, for a
    /// host that writes their textures on the GPU itself.
    pub fn rtt_bitmap_list(
        &mut self,
        base_address: &str,
    ) -> Vec<crate::bitmap::bitmap_data::BitmapData<'gc>> {
        let Some(list) = self.rtt_bitmaps.get_mut(&Self::rtt_key(base_address)) else {
            return Vec::new();
        };
        list.retain(|e| e.is_alive());
        list.iter().map(|e| e.bitmap).collect()
    }

    pub fn update_rtt_bitmap(
        &mut self,
        mc: &gc_arena::Mutation<'gc>,
        base_address: &str,
        width: u32,
        height: u32,
        rgba: &[u8],
    ) -> bool {
        let key = Self::rtt_key(base_address);
        let Some(list) = self.rtt_bitmaps.get_mut(&key) else {
            return false;
        };
        list.retain(|e| e.is_alive());
        if list.is_empty() {
            return false;
        }
        for entry in list.iter() {
            let bmp = entry.bitmap;
            let dst_w = bmp.width();
            let dst_h = bmp.height();
            if dst_w == width && dst_h == height {
                let pixels: Vec<crate::bitmap::bitmap_data::Color> = rgba
                    .chunks_exact(4)
                    .map(|p| {
                        crate::bitmap::bitmap_data::Color::rgba(p[0], p[1], p[2], p[3])
                            .to_premultiplied_alpha(true)
                    })
                    .collect();
                bmp.replace_pixels(mc, dst_w, dst_h, pixels);
            } else if dst_w > 0 && dst_h > 0 && width > 0 && height > 0 {
                let mut pixels = Vec::with_capacity((dst_w * dst_h) as usize);
                for y in 0..dst_h {
                    let sy =
                        ((y as u64 * height as u64) / dst_h as u64).min(height as u64 - 1) as usize;
                    for x in 0..dst_w {
                        let sx = ((x as u64 * width as u64) / dst_w as u64).min(width as u64 - 1)
                            as usize;
                        let i = (sy * width as usize + sx) * 4;
                        let c = if i + 3 < rgba.len() {
                            crate::bitmap::bitmap_data::Color::rgba(
                                rgba[i],
                                rgba[i + 1],
                                rgba[i + 2],
                                rgba[i + 3],
                            )
                            .to_premultiplied_alpha(true)
                        } else {
                            crate::bitmap::bitmap_data::Color::rgba(0, 0, 0, 0)
                        };
                        pixels.push(c);
                    }
                }
                bmp.replace_pixels(mc, dst_w, dst_h, pixels);
            }
        }
        true
    }

    pub fn set_provider(&mut self, provider: Option<Box<dyn ExternalInterfaceProvider>>) {
        self.provider = provider.map(Rc::from);
    }

    pub fn add_callback(&mut self, name: String, callback: Callback<'gc>) {
        self.callbacks.insert(name.clone(), callback);
        if let Some(provider) = &self.provider {
            provider.on_callback_available(&name);
        }
    }

    pub fn remove_callback(&mut self, name: String) {
        self.callbacks.remove(&name);
    }

    pub fn get_callback(&self, name: &str) -> Option<Callback<'gc>> {
        self.callbacks.get(name).cloned()
    }

    pub fn call_method(context: &mut UpdateContext<'gc>, name: &str, args: &[Value]) -> Value {
        let provider = context.external_interface.provider.clone();
        if let Some(provider) = &provider {
            provider.call_method(context, name, args)
        } else {
            Value::Undefined
        }
    }

    pub fn available(&self) -> bool {
        self.provider.is_some()
    }

    pub fn get_id(&self) -> Option<String> {
        self.provider.as_ref().and_then(|p| p.get_id())
    }

    pub fn invoke_fs_command(&self, command: &str, args: &str) -> bool {
        self.fs_commands.on_fs_command(command, args)
    }
}

/// Unified AVM1 dotted-path resolver (FA-03).
/// Handles `_root`, `_level0`, and `_global` prefixes consistently.
/// When `default_root` is true, unprefixed paths start at `_root`; otherwise `_global`.
/// When `create_missing` is true, missing intermediate segments are created as plain AVM1 Objects.
pub(crate) fn resolve_avm1_path_object<'gc>(
    activation: &mut Avm1Activation<'_, 'gc>,
    segments: &[&str],
    default_root: bool,
    create_missing: bool,
) -> Option<Avm1Object<'gc>> {
    let (mut object, rest) = match segments.first().copied() {
        Some("_root") | Some("_level0") => {
            let root = activation.context.stage.root_clip()?;
            (root.object1()?, &segments[1..])
        }
        Some("_global") => (activation.global_object(), &segments[1..]),
        _ if default_root => {
            let root = activation.context.stage.root_clip()?;
            (root.object1()?, segments)
        }
        _ => (activation.global_object(), segments),
    };
    for &part in rest {
        let name = AvmString::new_utf8(activation.gc(), part);
        match object
            .get(name, activation)
            .ok()
            .and_then(|v| v.as_object(activation))
        {
            Some(next) => object = next,
            None if create_missing => {
                let fresh = Avm1Object::new(
                    &activation.context.strings,
                    Some(activation.prototypes().object),
                );
                object
                    .set(name, Avm1Value::Object(fresh), activation)
                    .ok()?;
                object = fresh;
            }
            None => return None,
        }
    }
    Some(object)
}

/// Walk a dotted path from `_global` (or `_root`/`_level0` when the path starts
/// with `_root` or `_level0`) to an AVM1 object. Used by hosts that drive a
/// movie's own ActionScript, the way Scaleform's Invoke and SetVariable do.
pub(crate) fn avm1_object_at_path<'gc>(
    activation: &mut Avm1Activation<'_, 'gc>,
    path: &str,
) -> Option<Avm1Object<'gc>> {
    let parts: Vec<&str> = path.split('.').filter(|p| !p.is_empty()).collect();
    resolve_avm1_path_object(activation, &parts, false, false)
}

/// Scaleform's aux button events, which Flash does not have: a right
/// press or release over a clip calls `onPressAux` / `onReleaseAux`
/// (`mouseIdx`, `keyboardOrMouse`, `buttonIdx` = 1 for the right button) on
/// the hovered clip, or the nearest parent that has one. SWTOR's icon
/// buttons (`as.ConversionIconButton`) take their right clicks this way:
/// using an item, removing a stamp. Returns whether a handler ran.
pub fn call_avm1_aux_button(context: &mut UpdateContext<'_>, release: bool) -> bool {
    use crate::display_object::TInteractiveObject as _;
    let Some(hovered) = context.mouse_data.hovered else {
        return false;
    };
    let Some(base_clip) = context.stage.root_clip() else {
        return false;
    };
    let mut activation = Avm1Activation::from_nothing(
        context,
        Avm1ActivationIdentifier::root("[AuxButton]"),
        base_clip,
    );
    let name = AvmString::new_utf8(
        activation.gc(),
        if release { "onReleaseAux" } else { "onPressAux" },
    );
    let mut at = Some(hovered.as_displayobject());
    while let Some(d) = at {
        if let Some(object) = d.object1()
            && let Ok(handler) = object.get(name, &mut activation)
            && matches!(handler, Avm1Value::Object(_))
        {
            let args = [
                Avm1Value::Number(0.0),
                Avm1Value::Number(0.0),
                Avm1Value::Number(1.0),
            ];
            let _ = object.call_method(
                name,
                &args,
                &mut activation,
                crate::avm1::ExecutionReason::Special,
            );
            return true;
        }
        at = d.parent();
    }
    false
}

/// SWTOR's drag and drop (`as.Dragger`) places a dropped icon through
/// Scaleform's mouse-target lookups, which leave a drop on an Outfitter
/// slot unplaced here. Called after a left release: while the dragger
/// still carries an icon and the topmost clip under the mouse is (inside)
/// `bwaui_panel_outfitter`'s `mcOutfitSlot<n>`, the dragger's own
/// `endDrag(n + 1, CON_DRAGGER_PLAYER_OUTFIT)` drops it there. Returns
/// whether it did.
pub fn finish_swtor_outfit_drop(context: &mut UpdateContext<'_>) -> bool {
    use crate::display_object::TDisplayObject as _;
    const CON_DRAGGER_PLAYER_OUTFIT: f64 = 21.0;
    let Some(base_clip) = context.stage.root_clip() else {
        return false;
    };
    let mut activation = Avm1Activation::from_nothing(
        context,
        Avm1ActivationIdentifier::root("[OutfitDrop]"),
        base_clip,
    );
    let Some(dragger) = avm1_object_at_path(&mut activation, "as.Dragger") else {
        return false;
    };
    let dragging_k = AvmString::new_utf8(activation.gc(), "m_isDragging");
    let version = activation.swf_version();
    let dragging = dragger
        .get(dragging_k, &mut activation)
        .is_ok_and(|v| v.as_bool(version));
    let top = crate::avm1::globals::mouse::top_most_entity(&mut activation);
    if !dragging {
        return false;
    }
    let Some(top) = top else {
        return false;
    };
    let mut slot = None;
    let mut in_outfitter = false;
    let mut at = Some(top);
    while let Some(d) = at {
        let name = d.name().map(|n| n.to_string()).unwrap_or_default();
        if slot.is_none()
            && let Some(n) = name
                .strip_prefix("mcOutfitSlot")
                .and_then(|n| n.parse::<u32>().ok())
        {
            slot = Some(n);
        }
        if name == "bwaui_panel_outfitter" {
            in_outfitter = true;
        }
        at = d.parent();
    }
    let (Some(slot), true) = (slot, in_outfitter) else {
        return false;
    };
    let end_k = AvmString::new_utf8(activation.gc(), "endDrag");
    dragger
        .call_method(
            end_k,
            &[
                Avm1Value::Number(f64::from(slot + 1)),
                Avm1Value::Number(CON_DRAGGER_PLAYER_OUTFIT),
            ],
            &mut activation,
            crate::avm1::ExecutionReason::Special,
        )
        .is_ok()
}

/// SWTOR's holocom (`as.ConversationAlertManager`) listens for its
/// buttons' `click` with `addEventListener("click", this, "onClickBtn")`
/// on `bwaui_holocall`'s plain `HoloButton` clips, which only Scaleform's
/// runtime turns into a click. Here each loaded button's `onRelease` calls
/// the manager's own `onClickBtn` instead, once. Returns how many buttons
/// it bound this time.
pub fn bind_holocom_buttons(context: &mut UpdateContext<'_>) -> usize {
    let Some(base_clip) = context.stage.root_clip() else {
        return 0;
    };
    let mut activation = Avm1Activation::from_nothing(
        context,
        Avm1ActivationIdentifier::root("[HolocomButtons]"),
        base_clip,
    );
    let Some(manager) = avm1_object_at_path(
        &mut activation,
        "as.ConversationAlertManager.m_alertManager",
    ) else {
        return 0;
    };
    let Some(delegate_cls) = avm1_object_at_path(&mut activation, "mx.utils.Delegate") else {
        return 0;
    };
    let click_k = AvmString::new_utf8(activation.gc(), "onClickBtn");
    let Ok(click_fn) = manager.get(click_k, &mut activation) else {
        return 0;
    };
    if !matches!(click_fn, Avm1Value::Object(_)) {
        return 0;
    }
    let bound_k = AvmString::new_utf8(activation.gc(), "__openhero_click_bound");
    let release_k = AvmString::new_utf8(activation.gc(), "onRelease");
    let create_k = AvmString::new_utf8(activation.gc(), "create");
    let mut bound = 0;
    for name in ["btnHolocom", "btnComlink"] {
        let key = AvmString::new_utf8(activation.gc(), name);
        let Some(button) = manager
            .get(key, &mut activation)
            .ok()
            .and_then(|v| v.coerce_to_object(&mut activation).ok().flatten())
        else {
            continue;
        };
        if button
            .get(bound_k, &mut activation)
            .is_ok_and(|v| v.as_bool(activation.swf_version()))
        {
            continue;
        }
        if let Ok(handler) = delegate_cls.call_method(
            create_k,
            &[Avm1Value::Object(manager), click_fn],
            &mut activation,
            crate::avm1::ExecutionReason::Special,
        ) {
            let _ = button.set(release_k, handler, &mut activation);
            let _ = button.set(bound_k, Avm1Value::Bool(true), &mut activation);
            bound += 1;
        }
    }
    bound
}

/// Call `method` on the object at `path` with `args`, as the game's code
/// would. Returns `None` when the object is not there.
pub fn call_avm1_path(
    context: &mut UpdateContext<'_>,
    path: &str,
    method: &str,
    args: Vec<Value>,
) -> Option<Value> {
    let base_clip = context.stage.root_clip()?;
    let mut activation = Avm1Activation::from_nothing(
        context,
        Avm1ActivationIdentifier::root("[HostInvoke]"),
        base_clip,
    );
    let object = avm1_object_at_path(&mut activation, path)?;
    let args: Vec<Avm1Value> = args
        .into_iter()
        .map(|v| v.into_avm1_direct(&mut activation))
        .collect();
    let name = AvmString::new_utf8(activation.gc(), method);
    let result = object
        .call_method(
            name,
            &args,
            &mut activation,
            crate::avm1::ExecutionReason::Special,
        )
        .ok()?;
    Value::from_avm1(&mut activation, result).ok()
}

/// Set `name` on the object at `path`, running any `watch` handlers the
/// movie put on it, as Scaleform's SetVariable does.
pub fn set_avm1_path(
    context: &mut UpdateContext<'_>,
    path: &str,
    name: &str,
    value: Value,
) -> bool {
    let Some(base_clip) = context.stage.root_clip() else {
        return false;
    };
    let mut activation = Avm1Activation::from_nothing(
        context,
        Avm1ActivationIdentifier::root("[HostSetVariable]"),
        base_clip,
    );
    let Some(object) = avm1_object_at_path(&mut activation, path) else {
        return false;
    };
    let value = value.into_avm1_direct(&mut activation);
    let name = AvmString::new_utf8(activation.gc(), name);
    object.set(name, value, &mut activation).is_ok()
}

/// One line per display object under `_root`, down to `max_depth` levels:
/// name, position, world bounds in pixels and visibility. A debugging aid for
/// hosts that drive a movie with no visual of their own.
pub fn dump_display_tree(context: &mut UpdateContext<'_>, max_depth: usize) -> String {
    use crate::display_object::{BoundsMode, TDisplayObjectContainer as _};
    fn walk(
        object: crate::display_object::DisplayObject<'_>,
        depth: usize,
        max_depth: usize,
        out: &mut String,
    ) {
        let bounds = object.world_bounds(BoundsMode::Engine);
        let name = object.name().map(|n| n.to_string()).unwrap_or_default();
        out.push_str(&format!(
            "{:indent$}{} x={} y={} bounds=({},{})-({},{}) visible={}\n",
            "",
            name,
            object.x().to_pixels(),
            object.y().to_pixels(),
            bounds.x_min.to_pixels(),
            bounds.y_min.to_pixels(),
            bounds.x_max.to_pixels(),
            bounds.y_max.to_pixels(),
            object.visible(),
            indent = depth * 2
        ));
        if depth < max_depth
            && let Some(container) = object.as_container()
        {
            for child in container.iter_render_list() {
                walk(child, depth + 1, max_depth, out);
            }
        }
    }
    let mut out = String::new();
    if let Some(root) = context.stage.root_clip() {
        walk(root, 0, max_depth, &mut out);
    }
    out
}

/// State of `PreferencesWindow`'s `OpenHero -> Menubar` page for docking a
/// Bevy drag-and-drop panel onto `mc_scrollListMask`.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct PrefsDockState {
    pub open: bool,
    pub menubar_page_active: bool,
    pub testing_page_active: bool,
    pub rect: Option<[f32; 4]>,
    pub char_sheet_open: bool,
    pub char_sheet_rect: Option<[f32; 4]>,
    pub char_select_play_rect: Option<[f32; 4]>,
}

fn transform_bounds_to_pixels(
    b: swf::Rectangle<swf::Twips>,
    vm: ruffle_render::matrix::Matrix,
) -> [f32; 4] {
    let p0 = vm * swf::Point::new(b.x_min, b.y_min);
    let p1 = vm * swf::Point::new(b.x_max, b.y_max);
    [
        p0.x.to_pixels() as f32,
        p0.y.to_pixels() as f32,
        p1.x.to_pixels() as f32,
        p1.y.to_pixels() as f32,
    ]
}

fn find_rtt_clip_recursive<'gc>(
    dobj: crate::display_object::DisplayObject<'gc>,
    activation: &mut Avm1Activation<'_, 'gc>,
    rtt_name: &str,
) -> Option<crate::display_object::DisplayObject<'gc>> {
    use crate::display_object::{TDisplayObject as _, TDisplayObjectContainer as _};
    if !dobj.visible() {
        return None;
    }
    if let Some(obj) = dobj.object1()
        && let Ok(rtt_val) = obj.get(AvmString::new_utf8(activation.gc(), "_rtt"), activation)
        && let Ok(rtt_s) = rtt_val.coerce_to_string(activation)
        && rtt_s.to_utf8_lossy() == rtt_name
    {
        return Some(dobj);
    }
    if let Some(container) = dobj.as_container() {
        for child in container.iter_render_list() {
            if let Some(found) = find_rtt_clip_recursive(child, activation, rtt_name) {
                return Some(found);
            }
        }
    }
    None
}

fn find_character_sheet_rect<'gc>(activation: &mut Avm1Activation<'_, 'gc>) -> Option<[f32; 4]> {
    use crate::display_object::{TDisplayObject as _, TDisplayObjectContainer as _};
    let root = activation.context.stage.root_clip()?.as_container()?;
    let mut found_layout = None;
    for child in root.iter_render_list() {
        if !child.visible() {
            continue;
        }
        let Some(raw_name) = child.name() else {
            continue;
        };
        let name = raw_name.to_utf8_lossy();
        if !name.starts_with("panelwindow") {
            continue;
        }
        // Walk `panelwindow -> windowContainer -> window -> content -> panelBase -> container -> bwaui_layout_charactersheet`.
        let mut cur = child;
        let mut ok = true;
        for step in [
            "panelwindow",
            "windowContainer",
            "window",
            "content",
            "panelBase",
            "container",
            "bwaui_layout_charactersheet",
        ] {
            let Some(container) = cur.as_container() else {
                ok = false;
                break;
            };
            let Some(next) =
                container.child_by_name(crate::string::WStr::from_units(step.as_bytes()), false)
            else {
                ok = false;
                break;
            };
            if !next.visible() {
                ok = false;
                break;
            }
            cur = next;
        }
        if ok {
            found_layout = Some(cur);
            break;
        }
    }
    let layout_dobj = found_layout?;
    let vr_dobj = find_rtt_clip_recursive(layout_dobj, activation, "rtt_csheet_pc")?;
    let vm = activation.context.stage.view_matrix();

    let cont_dobj = vr_dobj
        .as_container()
        .and_then(|c| c.child_by_name(crate::string::WStr::from_units(b"container"), false))
        .filter(|d| d.visible());

    if let Some(cont) = cont_dobj {
        if let Some(cont_obj) = cont.object1() {
            let _ = cont_obj.set(
                AvmString::new_utf8(activation.gc(), "_alpha"),
                Avm1Value::Number(0.0),
                activation,
            );
        }
        let rect = transform_bounds_to_pixels(
            cont.world_bounds(crate::display_object::BoundsMode::Engine),
            vm,
        );
        if (rect[2] - rect[0]) > 40.0 && (rect[3] - rect[1]) > 40.0 {
            return Some(rect);
        }
    }

    let vr_rect = transform_bounds_to_pixels(
        vr_dobj.world_bounds(crate::display_object::BoundsMode::Engine),
        vm,
    );
    if (vr_rect[2] - vr_rect[0]) > 40.0 && (vr_rect[3] - vr_rect[1]) > 40.0 {
        Some(vr_rect)
    } else {
        None
    }
}

fn find_char_select_play_rect<'gc>(activation: &mut Avm1Activation<'_, 'gc>) -> Option<[f32; 4]> {
    use crate::display_object::TDisplayObject as _;
    let sp = avm1_object_at_path(
        activation,
        "as.CharacterSelect.SelectionPanel._selectionPanelInstance",
    )?;
    let mc = sp
        .get(
            AvmString::new_utf8(activation.gc(), "m_movieClip"),
            activation,
        )
        .ok()
        .and_then(|v| v.as_object(activation))?;
    if !mc.as_display_object().is_some_and(|d| d.visible()) {
        return None;
    }

    // Hide the bottom SelectionPanel.btnPlay if present.
    for holder in [mc, sp] {
        if let Ok(bp_val) = holder.get(AvmString::new_utf8(activation.gc(), "btnPlay"), activation)
            && let Some(bp) = bp_val.as_object(activation)
        {
            let _ = bp.set(
                AvmString::new_utf8(activation.gc(), "_visible"),
                Avm1Value::Bool(false),
                activation,
            );
        }
    }

    let lst = mc
        .get(
            AvmString::new_utf8(activation.gc(), "lstCharacters"),
            activation,
        )
        .ok()
        .and_then(|v| v.as_object(activation))
        .or_else(|| {
            sp.get(
                AvmString::new_utf8(activation.gc(), "lstCharacters"),
                activation,
            )
            .ok()
            .and_then(|v| v.as_object(activation))
        })?;
    let renderers = lst
        .get(AvmString::new_utf8(activation.gc(), "renderers"), activation)
        .ok()
        .and_then(|v| v.as_object(activation))
        .or_else(|| {
            lst.get(
                AvmString::new_utf8(activation.gc(), "m_renderers"),
                activation,
            )
            .ok()
            .and_then(|v| v.as_object(activation))
        })?;

    let len = renderers.length(activation).unwrap_or(0).clamp(0, 64);
    let vm = activation.context.stage.view_matrix();
    let mut result = None;
    for i in 0..len {
        let Some(r) = renderers
            .get_element(activation, i)
            .coerce_to_object(activation)
            .ok()
            .flatten()
        else {
            continue;
        };
        let selected = r
            .get(AvmString::new_utf8(activation.gc(), "_selected"), activation)
            .is_ok_and(|v| v.as_bool(activation.swf_version()));
        let nested_vis = r
            .get(
                AvmString::new_utf8(activation.gc(), "mcNestedPlayState"),
                activation,
            )
            .ok()
            .and_then(|v| v.as_object(activation))
            .and_then(|m| {
                m.get(AvmString::new_utf8(activation.gc(), "_visible"), activation)
                    .ok()
            })
            .is_some_and(|v| v.as_bool(activation.swf_version()));
        let Ok(bp_val) = r.get(AvmString::new_utf8(activation.gc(), "btnPlay"), activation) else {
            continue;
        };
        let Some(bp) = bp_val.as_object(activation) else {
            continue;
        };
        if selected && nested_vis {
            let _ = bp.set(
                AvmString::new_utf8(activation.gc(), "_alpha"),
                Avm1Value::Number(0.0),
                activation,
            );
            let _ = bp.set(
                AvmString::new_utf8(activation.gc(), "enabled"),
                Avm1Value::Bool(false),
                activation,
            );
            if result.is_none()
                && let Some(bp_dobj) = bp.as_display_object()
            {
                let rect = transform_bounds_to_pixels(
                    bp_dobj.world_bounds(crate::display_object::BoundsMode::Engine),
                    vm,
                );
                if (rect[2] - rect[0]) > 10.0 && (rect[3] - rect[1]) > 10.0 {
                    result = Some(rect);
                }
            }
        } else {
            let _ = bp.set(
                AvmString::new_utf8(activation.gc(), "_alpha"),
                Avm1Value::Number(100.0),
                activation,
            );
            let _ = bp.set(
                AvmString::new_utf8(activation.gc(), "enabled"),
                Avm1Value::Bool(true),
                activation,
            );
        }
    }
    result
}

fn find_prefs_window<'gc>(activation: &mut Avm1Activation<'_, 'gc>) -> Option<Avm1Object<'gc>> {
    if let Some(cls) = avm1_object_at_path(
        activation,
        "as.UI.Window.PreferencesWindow.PreferencesWindow",
    ) {
        let k = AvmString::new_utf8(activation.gc(), "m_preferencesWindow");
        if let Ok(v) = cls.get(k, activation)
            && let Some(o) = v.coerce_to_object(activation).ok().flatten()
        {
            return Some(o);
        }
    }
    let wm_cls = avm1_object_at_path(activation, "as.UI.Window.WindowManager.WindowManager")?;
    let get_wm = AvmString::new_utf8(activation.gc(), "getWindowManager");
    let wm_val = wm_cls
        .call_method(
            get_wm,
            &[],
            activation,
            crate::avm1::ExecutionReason::Special,
        )
        .ok()?;
    let wm = wm_val.coerce_to_object(activation).ok().flatten()?;
    let get_win = AvmString::new_utf8(activation.gc(), "getWindow");
    let pref_name = AvmString::new_utf8(activation.gc(), "PreferencesWindow");
    let win_val = wm
        .call_method(
            get_win,
            &[Avm1Value::String(pref_name)],
            activation,
            crate::avm1::ExecutionReason::Special,
        )
        .ok()?;
    win_val.coerce_to_object(activation).ok().flatten()
}

/// Diagnostic helper for `dump_prefs_tree`: prints `m_categories` and
/// drag-state fields on `PreferencesWindow`.
pub fn debug_prefs_info(context: &mut UpdateContext<'_>) {
    let Some(base_clip) = context.stage.root_clip() else {
        return;
    };
    let mut activation = Avm1Activation::from_nothing(
        context,
        Avm1ActivationIdentifier::root("[DebugPrefsInfo]"),
        base_clip,
    );
    let Some(win) = find_prefs_window(&mut activation) else {
        eprintln!("PREFS win NOT FOUND");
        return;
    };
    fn get_s<'gc>(act: &mut Avm1Activation<'_, 'gc>, obj: Avm1Object<'gc>, k: &str) -> String {
        let key = AvmString::new_utf8(act.gc(), k);
        format!("{:?}", obj.get(key, act).ok())
    }
    eprintln!(
        "PREFS win: dragEnabled={} dragArea={} tabs={}",
        get_s(&mut activation, win, "m_windowDragEnabled"),
        get_s(&mut activation, win, "m_dragAreaMC"),
        get_s(&mut activation, win, "m_currentTab"),
    );
    let cat_k = AvmString::new_utf8(activation.gc(), "m_categories");
    if let Ok(cat_v) = win.get(cat_k, &mut activation)
        && let Some(cat) = cat_v.coerce_to_object(&mut activation).ok().flatten()
    {
        let dp_k = AvmString::new_utf8(activation.gc(), "dataProvider");
        let dp_len = cat
            .get(dp_k, &mut activation)
            .ok()
            .and_then(|v| v.coerce_to_object(&mut activation).ok().flatten())
            .and_then(|o| o.length(&mut activation).ok());
        let ren_k = AvmString::new_utf8(activation.gc(), "renderers");
        let ren_obj = cat
            .get(ren_k, &mut activation)
            .ok()
            .and_then(|v| v.coerce_to_object(&mut activation).ok().flatten());
        let ren_len = ren_obj.and_then(|o| o.length(&mut activation).ok());
        eprintln!("PREFS m_categories: dp_len={dp_len:?} ren_len={ren_len:?}");
        if let Some(ro) = ren_obj {
            let r0 = ro.get_element(&mut activation, 0);
            if let Some(r0o) = r0.coerce_to_object(&mut activation).ok().flatten() {
                eprintln!(
                    "PREFS renderer0: init={} data={} ir={} vis={}",
                    get_s(&mut activation, r0o, "initialized"),
                    get_s(&mut activation, r0o, "data"),
                    get_s(&mut activation, r0o, "ir"),
                    get_s(&mut activation, r0o, "_visible"),
                );
            }
        }
    }
}

/// Reads `PreferencesWindow`'s current tab/page and `mc_scrollListMask` bounds.
pub fn prefs_dock_state(context: &mut UpdateContext<'_>) -> PrefsDockState {
    let Some(base_clip) = context.stage.root_clip() else {
        return PrefsDockState::default();
    };
    let mut activation = Avm1Activation::from_nothing(
        context,
        Avm1ActivationIdentifier::root("[PrefsDockState]"),
        base_clip,
    );
    let char_sheet_rect = find_character_sheet_rect(&mut activation);
    let char_sheet_open = char_sheet_rect.is_some();
    let char_select_play_rect = find_char_select_play_rect(&mut activation);
    let Some(win) = find_prefs_window(&mut activation) else {
        return PrefsDockState {
            char_sheet_open,
            char_sheet_rect,
            char_select_play_rect,
            ..PrefsDockState::default()
        };
    };
    let is_vis_key = AvmString::new_utf8(activation.gc(), "isVisible");
    let open = win
        .call_method(
            is_vis_key,
            &[],
            &mut activation,
            crate::avm1::ExecutionReason::Special,
        )
        .is_ok_and(|v| v.as_bool(activation.swf_version()));
    if !open {
        return PrefsDockState {
            char_sheet_open,
            char_sheet_rect,
            char_select_play_rect,
            ..PrefsDockState::default()
        };
    }

    // Populate the left-hand category list if ScrollingList wiped dataProvider
    // during its late constructor initialization.
    let cat_k = AvmString::new_utf8(activation.gc(), "m_categories");
    if let Ok(cat_v) = win.get(cat_k, &mut activation)
        && let Some(cat) = cat_v.coerce_to_object(&mut activation).ok().flatten()
    {
        let dp_k = AvmString::new_utf8(activation.gc(), "dataProvider");
        let dp_len = cat
            .get(dp_k, &mut activation)
            .ok()
            .and_then(|v| v.coerce_to_object(&mut activation).ok().flatten())
            .and_then(|o| o.length(&mut activation).ok())
            .unwrap_or(0);
        if dp_len == 0 {
            let tab_k = AvmString::new_utf8(activation.gc(), "m_currentTab");
            let tab_map_k = AvmString::new_utf8(activation.gc(), "m_tabMap");
            let pages_k = AvmString::new_utf8(activation.gc(), "m_currentlySelectedPage");
            if let Ok(tab_val) = win.get(tab_k, &mut activation)
                && let Ok(tab_str) = tab_val.coerce_to_string(&mut activation)
                && let Ok(tm_val) = win.get(tab_map_k, &mut activation)
                && let Some(tm) = tm_val.coerce_to_object(&mut activation).ok().flatten()
                && let Ok(page_map) = tm.get(tab_str, &mut activation)
                && matches!(page_map, Avm1Value::Object(_))
            {
                let cur_page = win
                    .get(pages_k, &mut activation)
                    .ok()
                    .and_then(|v| v.coerce_to_object(&mut activation).ok().flatten())
                    .and_then(|o| o.get(tab_str, &mut activation).ok())
                    .unwrap_or(Avm1Value::Undefined);
                let add_l = AvmString::new_utf8(activation.gc(), "addEventListener");
                let rem_l = AvmString::new_utf8(activation.gc(), "removeEventListener");
                let ev_k = AvmString::new_utf8(activation.gc(), "itemClick");
                let cb_k = AvmString::new_utf8(activation.gc(), "onCategorySelected");
                let _ = cat.call_method(
                    rem_l,
                    &[
                        Avm1Value::String(ev_k),
                        Avm1Value::Object(win),
                        Avm1Value::String(cb_k),
                    ],
                    &mut activation,
                    crate::avm1::ExecutionReason::Special,
                );
                let _ = cat.call_method(
                    add_l,
                    &[
                        Avm1Value::String(ev_k),
                        Avm1Value::Object(win),
                        Avm1Value::String(cb_k),
                    ],
                    &mut activation,
                    crate::avm1::ExecutionReason::Special,
                );
                let pop_k = AvmString::new_utf8(activation.gc(), "populateCategories");
                let _ = win.call_method(
                    pop_k,
                    &[page_map, cur_page],
                    &mut activation,
                    crate::avm1::ExecutionReason::Special,
                );
            }
        }
    }

    // Enable title-bar dragging via WindowBase's onMouseStartTrack / onMouseEndTrack.
    let drag_flag_k = AvmString::new_utf8(activation.gc(), "__openhero_drag_enabled");
    if !win
        .get(drag_flag_k, &mut activation)
        .is_ok_and(|v| v.as_bool(activation.swf_version()))
    {
        let _ = win.set(drag_flag_k, Avm1Value::Bool(true), &mut activation);
        let wd_k = AvmString::new_utf8(activation.gc(), "m_windowDragEnabled");
        let _ = win.set(wd_k, Avm1Value::Bool(true), &mut activation);
        let da_k = AvmString::new_utf8(activation.gc(), "m_dragAreaMC");
        if let Ok(da_v) = win.get(da_k, &mut activation)
            && let Some(da) = da_v.coerce_to_object(&mut activation).ok().flatten()
            && let Some(delegate_cls) = avm1_object_at_path(&mut activation, "mx.utils.Delegate")
        {
            let create_k = AvmString::new_utf8(activation.gc(), "create");
            let start_k = AvmString::new_utf8(activation.gc(), "onMouseStartTrack");
            let end_k = AvmString::new_utf8(activation.gc(), "onMouseEndTrack");
            if let Ok(start_fn) = win.get(start_k, &mut activation)
                && let Ok(bound_start) = delegate_cls.call_method(
                    create_k,
                    &[Avm1Value::Object(win), start_fn],
                    &mut activation,
                    crate::avm1::ExecutionReason::Special,
                )
            {
                let press_k = AvmString::new_utf8(activation.gc(), "onPress");
                let _ = da.set(press_k, bound_start, &mut activation);
            }
            if let Ok(end_fn) = win.get(end_k, &mut activation)
                && let Ok(bound_end) = delegate_cls.call_method(
                    create_k,
                    &[Avm1Value::Object(win), end_fn],
                    &mut activation,
                    crate::avm1::ExecutionReason::Special,
                )
            {
                let rel_k = AvmString::new_utf8(activation.gc(), "onRelease");
                let rel_out_k = AvmString::new_utf8(activation.gc(), "onReleaseOutside");
                let _ = da.set(rel_k, bound_end, &mut activation);
                let _ = da.set(rel_out_k, bound_end, &mut activation);
            }
        }
    }
    let tab_key = AvmString::new_utf8(activation.gc(), "m_currentTab");
    let cur_tab = win
        .get(tab_key, &mut activation)
        .ok()
        .and_then(|v| v.coerce_to_string(&mut activation).ok())
        .map(|s| s.to_utf8_lossy().into_owned());
    let mut page_active = false;
    let mut testing_active = false;
    if cur_tab.as_deref() == Some("OpenHero") {
        let pages_key = AvmString::new_utf8(activation.gc(), "m_currentlySelectedPage");
        if let Ok(pages_val) = win.get(pages_key, &mut activation)
            && let Ok(Some(pages_obj)) = pages_val.coerce_to_object(&mut activation)
        {
            let oh_key = AvmString::new_utf8(activation.gc(), "OpenHero");
            if let Ok(page_val) = pages_obj.get(oh_key, &mut activation)
                && let Ok(page_str) = page_val.coerce_to_string(&mut activation)
            {
                let page = page_str.to_utf8_lossy();
                page_active = page == "Menubar";
                testing_active = page == "Testing";
            }
        }
    }
    let mask_key = AvmString::new_utf8(activation.gc(), "m_scrollListMask");
    let mask_obj = win
        .get(mask_key, &mut activation)
        .ok()
        .and_then(|v| v.coerce_to_object(&mut activation).ok().flatten())
        .and_then(|o| o.as_display_object());
    if let Some(parent) = mask_obj
        .and_then(|d| d.parent())
        .and_then(|p| p.as_container())
    {
        use crate::display_object::TDisplayObjectContainer as _;
        if let Some(area) =
            parent.child_by_name(crate::string::WStr::from_units(b"mc_pageScrollArea"), false)
        {
            area.set_visible(activation.context, !page_active);
        }
    }
    let rect = mask_obj.map(|d| {
        let b = d.world_bounds(crate::display_object::BoundsMode::Engine);
        let vm = activation.context.stage.view_matrix();
        let p0 = vm * swf::Point::new(b.x_min, b.y_min);
        let p1 = vm * swf::Point::new(b.x_max, b.y_max);
        [
            p0.x.to_pixels() as f32,
            p0.y.to_pixels() as f32,
            p1.x.to_pixels() as f32,
            p1.y.to_pixels() as f32,
        ]
    });
    PrefsDockState {
        open,
        menubar_page_active: page_active,
        testing_page_active: testing_active,
        rect,
        char_sheet_open,
        char_sheet_rect,
        char_select_play_rect,
    }
}

/// A token's number, whatever markup it is in (`<font ...>3</font>`).
fn token_number(token: &str) -> Option<f64> {
    let mut text = String::new();
    let mut inside = false;
    for c in token.chars() {
        match c {
            '<' => inside = true,
            '>' => inside = false,
            ',' => {}
            c if !inside => text.push(c),
            _ => {}
        }
    }
    text.trim().parse().ok()
}

/// Expand simple `<<N>>` and Lingoona conditional/plural tokens:
/// `<<N[one/many]>>` and `<<N[none/one/many]>>`.
fn expand_lingoona_tokens(template: &str, tokens: &[String]) -> String {
    let mut out = String::with_capacity(template.len());
    let mut rest = template;
    while let Some(open) = rest.find("<<") {
        out.push_str(&rest[..open]);
        let after_open = &rest[open + 2..];
        let Some(close) = after_open.find(">>") else {
            out.push_str(&rest[open..]);
            return out;
        };
        let tag = &after_open[..close];
        rest = &after_open[close + 2..];

        let digits = tag.bytes().take_while(u8::is_ascii_digit).count();
        if digits == 0 {
            out.push_str("<<");
            out.push_str(tag);
            out.push_str(">>");
            continue;
        }
        let Ok(idx) = tag[..digits].parse::<usize>() else {
            continue;
        };
        let tok = idx
            .checked_sub(1)
            .and_then(|i| tokens.get(i))
            .map(String::as_str)
            .unwrap_or("");
        let suffix = tag[digits..].trim_start();
        if let Some(inner) = suffix.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
            let branches: Vec<&str> = inner.split('/').collect();
            let chosen = if branches.len() >= 2 {
                let one = |n: f64| (n - 1.0).abs() < 1e-6;
                match (token_number(tok), branches.as_slice()) {
                    (Some(n), [none, ..]) if branches.len() > 2 && n.abs() < 1e-6 => *none,
                    (Some(n), [_, single, many, ..]) => {
                        if one(n) {
                            *single
                        } else {
                            *many
                        }
                    }
                    (Some(n), [_, many]) if !one(n) => *many,
                    _ => branches[0],
                }
            } else {
                branches.first().copied().unwrap_or("")
            };
            let formatted = chosen
                .replace("$d", tok)
                .replace("%d", tok)
                .replace("$s", tok)
                .replace("%s", tok);
            out.push_str(&formatted);
        } else {
            out.push_str(tok);
        }
    }
    out.push_str(rest);
    out
}

fn localize_with_tokens_fn<'gc>(
    activation: &mut Avm1Activation<'_, 'gc>,
    _this: Avm1Object<'gc>,
    args: &[Avm1Value<'gc>],
) -> Result<Avm1Value<'gc>, Avm1Error<'gc>> {
    let table = args
        .first()
        .and_then(|v| v.coerce_to_string(activation).ok())
        .map(|s| s.to_utf8_lossy().into_owned())
        .unwrap_or_default();
    let id = args
        .get(1)
        .and_then(|v| v.coerce_to_f64(activation).ok())
        .map(|n| n as u64)
        .unwrap_or(0);
    let key = if table.is_empty() {
        format!("loc:{id}")
    } else {
        format!("loc:{id}:{table}")
    };
    let Some(template) = activation
        .context
        .external_interface
        .text_translator()
        .and_then(|f| f(&key))
        .or_else(|| TEXT_TRANSLATOR.get().and_then(|f| f(&key)))
    else {
        return Ok(Avm1Value::String(AvmString::new_utf8(activation.gc(), "")));
    };
    let mut tokens = Vec::with_capacity(args.len().saturating_sub(2));
    for arg in args.iter().skip(2) {
        let tok = arg
            .coerce_to_string(activation)
            .map(|s| s.to_utf8_lossy().into_owned())
            .unwrap_or_default();
        tokens.push(tok);
    }
    let text = expand_lingoona_tokens(&template, &tokens);
    Ok(Avm1Value::String(AvmString::new_utf8(
        activation.gc(),
        text,
    )))
}

/// Bind SWTOR's `as.Localize.localizeStringWithTokens` (which is an empty stub
/// in `ui_hud.swf`, normally replaced by the C++ engine) to `TEXT_TRANSLATOR`.
pub fn install_localize_with_tokens(context: &mut UpdateContext<'_>) {
    let Some(base_clip) = context.stage.root_clip() else {
        return;
    };
    let mut activation = Avm1Activation::from_nothing(
        context,
        Avm1ActivationIdentifier::root("[InstallLocalizeWithTokens]"),
        base_clip,
    );
    let Some(loc) = avm1_object_at_path(&mut activation, "as.Localize") else {
        return;
    };
    let fn_key = AvmString::new_utf8(activation.gc(), "Function");
    let fn_proto = activation.resolve_prototype([fn_key]);
    let cb = crate::avm1::FunctionObject::native(localize_with_tokens_fn).build(
        activation.strings(),
        fn_proto,
        None,
    );
    let key = AvmString::new_utf8(activation.gc(), "localizeStringWithTokens");
    let _ = loc.set(key, Avm1Value::Object(cb), &mut activation);
}

fn forward_root_native<'gc>(
    activation: &mut Avm1Activation<'_, 'gc>,
    name: &str,
    args: &[Avm1Value<'gc>],
) -> Result<Avm1Value<'gc>, Avm1Error<'gc>> {
    let ext_args = args
        .iter()
        .map(|a| Value::from_avm1(activation, a.to_owned()))
        .collect::<Result<Vec<_>, _>>()?;
    let result = ExternalInterface::call_method(activation.context, name, &ext_args);
    Ok(result.into_avm1_direct(activation))
}

fn root_enumerate_profiles<'gc>(
    act: &mut Avm1Activation<'_, 'gc>,
    _this: Avm1Object<'gc>,
    args: &[Avm1Value<'gc>],
) -> Result<Avm1Value<'gc>, Avm1Error<'gc>> {
    forward_root_native(act, "openhero_enumerateProfiles", args)
}

fn root_profile_exist<'gc>(
    act: &mut Avm1Activation<'_, 'gc>,
    _this: Avm1Object<'gc>,
    args: &[Avm1Value<'gc>],
) -> Result<Avm1Value<'gc>, Avm1Error<'gc>> {
    forward_root_native(act, "openhero_profileExist", args)
}

fn root_set_gui_option<'gc>(
    act: &mut Avm1Activation<'_, 'gc>,
    _this: Avm1Object<'gc>,
    args: &[Avm1Value<'gc>],
) -> Result<Avm1Value<'gc>, Avm1Error<'gc>> {
    forward_root_native(act, "openhero_setGUIOption", args)
}

fn root_save_gui_profile<'gc>(
    act: &mut Avm1Activation<'_, 'gc>,
    _this: Avm1Object<'gc>,
    args: &[Avm1Value<'gc>],
) -> Result<Avm1Value<'gc>, Avm1Error<'gc>> {
    forward_root_native(act, "openhero_saveGUIProfile", args)
}

fn root_load_gui_profile<'gc>(
    act: &mut Avm1Activation<'_, 'gc>,
    _this: Avm1Object<'gc>,
    args: &[Avm1Value<'gc>],
) -> Result<Avm1Value<'gc>, Avm1Error<'gc>> {
    forward_root_native(act, "openhero_loadGUIProfile", args)
}

fn root_delete_gui_profile<'gc>(
    act: &mut Avm1Activation<'_, 'gc>,
    _this: Avm1Object<'gc>,
    args: &[Avm1Value<'gc>],
) -> Result<Avm1Value<'gc>, Avm1Error<'gc>> {
    forward_root_native(act, "openhero_deleteGUIProfile", args)
}

fn root_get_timer_ext<'gc>(
    activation: &mut Avm1Activation<'_, 'gc>,
    _this: Avm1Object<'gc>,
    _args: &[Avm1Value<'gc>],
) -> Result<Avm1Value<'gc>, Avm1Error<'gc>> {
    let ms = activation.context.external_interface.elapsed_ms_f64();
    Ok(Avm1Value::Number(ms))
}

/// Validates an email string against `.+@.+\..+` without line breaks.
fn is_valid_email_format(email: &str) -> bool {
    if email.contains('\n') || email.contains('\r') {
        return false;
    }
    for (idx, ch) in email.char_indices() {
        if ch == '@' && idx > 0 {
            let domain = &email[idx + 1..];
            if let Some(dot) = domain.rfind('.')
                && dot > 0
                && dot + 1 < domain.len()
            {
                return true;
            }
        }
    }
    false
}

fn root_verify_email_format<'gc>(
    activation: &mut Avm1Activation<'_, 'gc>,
    _this: Avm1Object<'gc>,
    args: &[Avm1Value<'gc>],
) -> Result<Avm1Value<'gc>, Avm1Error<'gc>> {
    let Some(arg) = args.first() else {
        return Ok(Avm1Value::Bool(false));
    };
    let s = arg.coerce_to_string(activation)?;
    Ok(Avm1Value::Bool(is_valid_email_format(&s.to_utf8_lossy())))
}

fn root_decode_hyperlink<'gc>(
    act: &mut Avm1Activation<'_, 'gc>,
    _this: Avm1Object<'gc>,
    args: &[Avm1Value<'gc>],
) -> Result<Avm1Value<'gc>, Avm1Error<'gc>> {
    if args.len() != 1 || !matches!(args.first(), Some(Avm1Value::String(_))) {
        return Ok(Avm1Value::Undefined);
    }
    forward_root_native(act, "openhero_decodeHyperlink", args)
}

fn root_decode_hyperlink_aux<'gc>(
    act: &mut Avm1Activation<'_, 'gc>,
    _this: Avm1Object<'gc>,
    args: &[Avm1Value<'gc>],
) -> Result<Avm1Value<'gc>, Avm1Error<'gc>> {
    if args.len() != 1 || !matches!(args.first(), Some(Avm1Value::String(_))) {
        return Ok(Avm1Value::Undefined);
    }
    forward_root_native(act, "openhero_decodeHyperlinkAux", args)
}

fn root_decode_hyperlink_format<'gc>(
    act: &mut Avm1Activation<'_, 'gc>,
    _this: Avm1Object<'gc>,
    args: &[Avm1Value<'gc>],
) -> Result<Avm1Value<'gc>, Avm1Error<'gc>> {
    if args.len() != 1 || !matches!(args.first(), Some(Avm1Value::String(_))) {
        return Ok(Avm1Value::Undefined);
    }
    forward_root_native(act, "openhero_decodeHyperlinkFormat", args)
}

fn root_set_nameplates_screen_scale<'gc>(
    act: &mut Avm1Activation<'_, 'gc>,
    _this: Avm1Object<'gc>,
    args: &[Avm1Value<'gc>],
) -> Result<Avm1Value<'gc>, Avm1Error<'gc>> {
    forward_root_native(act, "openhero_setNameplatesScreenScale", args)
}

fn avm1_get_f64<'gc>(
    activation: &mut Avm1Activation<'_, 'gc>,
    obj: Avm1Object<'gc>,
    name: &str,
) -> Option<f64> {
    let key = AvmString::new_utf8(activation.gc(), name);
    let val = obj.get(key, activation).ok()?;
    let n = val.coerce_to_f64(activation).ok()?;
    n.is_finite().then_some(n)
}

fn avm1_get_bool<'gc>(
    activation: &mut Avm1Activation<'_, 'gc>,
    obj: Avm1Object<'gc>,
    name: &str,
) -> bool {
    let key = AvmString::new_utf8(activation.gc(), name);
    obj.get(key, activation)
        .ok()
        .map(|v| v.as_bool(activation.swf_version()))
        .unwrap_or(false)
}

fn avm1_get_obj<'gc>(
    activation: &mut Avm1Activation<'_, 'gc>,
    obj: Avm1Object<'gc>,
    name: &str,
) -> Option<Avm1Object<'gc>> {
    let key = AvmString::new_utf8(activation.gc(), name);
    let val = obj.get(key, activation).ok()?;
    val.as_object(activation)
}

/// Projects and gutters circular minimap icons for a Scaleform `MapContainer`.
/// `MapContainer.updateIconsRound()`: the HUD copies `_root.updateIconsRound`
/// onto `MapContainer.prototype` and calls it as a method with no argument
/// (`MapContainer.updateIcons`), so the container is `this`; a container
/// passed as the first argument is taken too. The HUD's own stand-in returns
/// `true`, and `updateIcons` keeps calling every tick until the call returns
/// exactly `true`: this answers `true` once the icons are placed, and `false`
/// while the container has no bounds yet (`setBounds` has not run).
fn root_update_icons_round<'gc>(
    activation: &mut Avm1Activation<'_, 'gc>,
    this: Avm1Object<'gc>,
    args: &[Avm1Value<'gc>],
) -> Result<Avm1Value<'gc>, Avm1Error<'gc>> {
    let container = args
        .first()
        .and_then(|v| v.as_object(activation))
        .unwrap_or(this);
    let Some(id_list) = avm1_get_obj(activation, container, "m_distanceSortedMapIconIDList") else {
        return Ok(Avm1Value::Bool(true));
    };
    let list_len = avm1_get_f64(activation, id_list, "length")
        .map(|n| n.max(0.0) as usize)
        .unwrap_or(0);
    if list_len == 0 {
        return Ok(Avm1Value::Bool(true));
    }

    let quest_map = avm1_get_obj(activation, container, "m_questIconIDMap");
    let icon_map = avm1_get_obj(activation, container, "m_mapIconIDMap");
    let center_obj = avm1_get_obj(activation, container, "m_centerPoint");
    let center_x = center_obj
        .and_then(|c| avm1_get_f64(activation, c, "x"))
        .unwrap_or(0.0);
    let center_y = center_obj
        .and_then(|c| avm1_get_f64(activation, c, "y"))
        .unwrap_or(0.0);
    let scaled_w = avm1_get_f64(activation, container, "m_scaledWidth").unwrap_or(0.0);
    let scaled_h = avm1_get_f64(activation, container, "m_scaledHeight").unwrap_or(0.0);
    let x_range = avm1_get_f64(activation, container, "m_xRange").unwrap_or(0.0);
    let y_range = avm1_get_f64(activation, container, "m_yRange").unwrap_or(0.0);
    if !(x_range.abs() >= 1e-9 && y_range.abs() >= 1e-9) {
        return Ok(Avm1Value::Bool(false));
    }
    let min_x = avm1_get_f64(activation, container, "m_minX").unwrap_or(0.0);
    let min_y = avm1_get_f64(activation, container, "m_minY").unwrap_or(0.0);
    let clip_radius_sq = avm1_get_f64(activation, container, "m_clipRadiusSquared").unwrap_or(0.0);
    let max_gutter = avm1_get_f64(activation, container, "m_maxNumberOfIconsToGutter")
        .map(|n| n.max(0.0) as usize)
        .unwrap_or(0);
    let edge_radius = avm1_get_f64(activation, container, "m_edgeRadius").unwrap_or(0.0);

    let scale_x = (1.0 / x_range) * scaled_w;
    let scale_y = (1.0 / y_range) * scaled_h;
    let mut gutter_count = 0usize;

    let k_x = AvmString::new_utf8(activation.gc(), "x");
    let k_y = AvmString::new_utf8(activation.gc(), "y");
    let k_mc_x = AvmString::new_utf8(activation.gc(), "_x");
    let k_mc_y = AvmString::new_utf8(activation.gc(), "_y");
    let k_mc_rot = AvmString::new_utf8(activation.gc(), "_rotation");
    let k_is_on_screen = AvmString::new_utf8(activation.gc(), "m_isOnScreen");
    let k_is_in_gutter = AvmString::new_utf8(activation.gc(), "m_isInGutter");
    let k_rotation = AvmString::new_utf8(activation.gc(), "m_rotation");
    let k_on_return = AvmString::new_utf8(activation.gc(), "onReturnToScreen");
    let k_on_leave = AvmString::new_utf8(activation.gc(), "onLeaveScreen");
    let k_on_enter_gutter = AvmString::new_utf8(activation.gc(), "onEnterGutter");
    let k_on_leave_gutter = AvmString::new_utf8(activation.gc(), "onLeaveGutter");

    for i in 0..list_len {
        let idx_k = AvmString::new_utf8(activation.gc(), i.to_string());
        let Ok(id_val) = id_list.get(idx_k, activation) else {
            continue;
        };
        let Ok(id_str) = id_val.coerce_to_string(activation) else {
            continue;
        };
        let icon = quest_map
            .and_then(|m| m.get(id_str, activation).ok())
            .and_then(|v| v.as_object(activation))
            .or_else(|| {
                icon_map
                    .and_then(|m| m.get(id_str, activation).ok())
                    .and_then(|v| v.as_object(activation))
            });
        let Some(icon) = icon else {
            continue;
        };
        if avm1_get_bool(activation, icon, "m_isFiltered") {
            continue;
        }
        let Some(world_x) = avm1_get_f64(activation, icon, "m_worldPositionX") else {
            continue;
        };
        let Some(world_y) = avm1_get_f64(activation, icon, "m_worldPositionY") else {
            continue;
        };

        let px = (world_x - min_x) * scale_x;
        let py = (world_y - min_y) * scale_y;
        let dx = px - center_x;
        let dy = py - center_y;
        let dist_sq = dx * dx + dy * dy;

        let was_on_screen = avm1_get_bool(activation, icon, "m_isOnScreen");
        let was_in_gutter = avm1_get_bool(activation, icon, "m_isInGutter");
        let pos_obj = avm1_get_obj(activation, icon, "m_position");
        let mc_obj = avm1_get_obj(activation, icon, "m_movieClip");

        if dist_sq <= clip_radius_sq {
            if !was_on_screen {
                let _ = icon.set(k_is_on_screen, Avm1Value::Bool(true), activation);
                if was_in_gutter {
                    let _ = icon.set(k_is_in_gutter, Avm1Value::Bool(false), activation);
                    let _ = icon.call_method(
                        k_on_leave_gutter,
                        &[],
                        activation,
                        crate::avm1::ExecutionReason::Special,
                    );
                }
                let _ = icon.call_method(
                    k_on_return,
                    &[],
                    activation,
                    crate::avm1::ExecutionReason::Special,
                );
            }
            if let Some(pos) = pos_obj {
                let _ = pos.set(k_x, Avm1Value::Number(px), activation);
                let _ = pos.set(k_y, Avm1Value::Number(py), activation);
            }
            if let Some(mc) = mc_obj {
                let _ = mc.set(k_mc_x, Avm1Value::Number(px), activation);
                let _ = mc.set(k_mc_y, Avm1Value::Number(py), activation);
            }
        } else {
            if was_on_screen {
                let _ = icon.set(k_is_on_screen, Avm1Value::Bool(false), activation);
                let _ = icon.call_method(
                    k_on_leave,
                    &[],
                    activation,
                    crate::avm1::ExecutionReason::Special,
                );
            }
            let arrow_off_screen = avm1_get_bool(activation, icon, "m_arrowIfOffScreen");
            if arrow_off_screen && gutter_count < max_gutter && dist_sq > 0.0 {
                gutter_count += 1;
                let dist = dist_sq.sqrt();
                let gx = (dx / dist) * edge_radius + center_x;
                let gy = (dy / dist) * edge_radius + center_y;
                if !was_in_gutter {
                    let _ = icon.set(k_is_in_gutter, Avm1Value::Bool(true), activation);
                    let _ = icon.call_method(
                        k_on_enter_gutter,
                        &[],
                        activation,
                        crate::avm1::ExecutionReason::Special,
                    );
                }
                if let Some(pos) = pos_obj {
                    let _ = pos.set(k_x, Avm1Value::Number(gx), activation);
                    let _ = pos.set(k_y, Avm1Value::Number(gy), activation);
                }
                if avm1_get_bool(activation, icon, "m_shouldRotate") {
                    let angle = dy.atan2(dx).to_degrees() + 90.0;
                    let _ = icon.set(k_rotation, Avm1Value::Number(angle), activation);
                    if let Some(mc) = mc_obj {
                        let _ = mc.set(k_mc_rot, Avm1Value::Number(angle), activation);
                    }
                }
                if let Some(mc) = mc_obj {
                    let _ = mc.set(k_mc_x, Avm1Value::Number(gx), activation);
                    let _ = mc.set(k_mc_y, Avm1Value::Number(gy), activation);
                }
            } else if was_in_gutter {
                let _ = icon.set(k_is_in_gutter, Avm1Value::Bool(false), activation);
                let _ = icon.call_method(
                    k_on_leave_gutter,
                    &[],
                    activation,
                    crate::avm1::ExecutionReason::Special,
                );
            }
        }
    }
    Ok(Avm1Value::Bool(true))
}

/// Bind the 13 standard SWTOR native `_root.*` host functions (GUI profile
/// manager, localization, timer, circular minimap icon projection, email
/// validation, and hyperlink decoders). Returns `true` when `_root` was
/// present and bound.
pub fn bind_root_host_functions(context: &mut UpdateContext<'_>) -> bool {
    let Some(base_clip) = context.stage.root_clip() else {
        return false;
    };
    let mut activation = Avm1Activation::from_nothing(
        context,
        Avm1ActivationIdentifier::root("[BindRootHostFunctions]"),
        base_clip,
    );
    let Some(root_obj) = base_clip.object1_or_undef().as_object(&mut activation) else {
        return false;
    };
    let fn_key = AvmString::new_utf8(activation.gc(), "Function");
    let fn_proto = activation.resolve_prototype([fn_key]);
    type NativeFn = for<'gc> fn(
        &mut Avm1Activation<'_, 'gc>,
        Avm1Object<'gc>,
        &[Avm1Value<'gc>],
    ) -> Result<Avm1Value<'gc>, Avm1Error<'gc>>;
    let bindings: [(&str, NativeFn); 13] = [
        ("enumerateProfiles", root_enumerate_profiles),
        ("profileExist", root_profile_exist),
        ("setGUIOption", root_set_gui_option),
        ("saveGUIProfile", root_save_gui_profile),
        ("loadGUIProfile", root_load_gui_profile),
        ("deleteGUIProfile", root_delete_gui_profile),
        ("localizeStringWithTokens", localize_with_tokens_fn),
        ("getTimerExt", root_get_timer_ext),
        ("updateIconsRound", root_update_icons_round),
        ("verifyEmailFormat", root_verify_email_format),
        ("decodeHyperlink", root_decode_hyperlink),
        ("decodeHyperlinkAux", root_decode_hyperlink_aux),
        ("decodeHyperlinkFormat", root_decode_hyperlink_format),
    ];
    for (name, f) in bindings {
        let cb = crate::avm1::FunctionObject::native(f).build(activation.strings(), fn_proto, None);
        let key = AvmString::new_utf8(activation.gc(), name);
        let _ = root_obj.set(key, Avm1Value::Object(cb), &mut activation);
    }
    true
}

/// Bind `_root.setNameplatesScreenScale` exclusively on the nameplate movie.
pub fn bind_nameplate_host_functions(context: &mut UpdateContext<'_>) -> bool {
    let Some(base_clip) = context.stage.root_clip() else {
        return false;
    };
    let mut activation = Avm1Activation::from_nothing(
        context,
        Avm1ActivationIdentifier::root("[BindNameplateHostFunctions]"),
        base_clip,
    );
    let Some(root_obj) = base_clip.object1_or_undef().as_object(&mut activation) else {
        return false;
    };
    let fn_key = AvmString::new_utf8(activation.gc(), "Function");
    let fn_proto = activation.resolve_prototype([fn_key]);
    let cb = crate::avm1::FunctionObject::native(root_set_nameplates_screen_scale).build(
        activation.strings(),
        fn_proto,
        None,
    );
    let key = AvmString::new_utf8(activation.gc(), "setNameplatesScreenScale");
    let _ = root_obj.set(key, Avm1Value::Object(cb), &mut activation);
    true
}

/// Invoke `_root.onCustomFunctionsReady()` if ActionScript has defined it.
/// Returns `true` when the callback existed and was invoked.
pub fn invoke_custom_functions_ready(context: &mut UpdateContext<'_>) -> bool {
    let Some(base_clip) = context.stage.root_clip() else {
        return false;
    };
    let mut activation = Avm1Activation::from_nothing(
        context,
        Avm1ActivationIdentifier::root("[InvokeCustomFunctionsReady]"),
        base_clip,
    );
    let Some(root_obj) = base_clip.object1_or_undef().as_object(&mut activation) else {
        return false;
    };
    let ready_key = AvmString::new_utf8(activation.gc(), "onCustomFunctionsReady");
    if root_obj
        .get(ready_key, &mut activation)
        .ok()
        .and_then(|v| v.as_object(&mut activation))
        .is_some()
    {
        let _ = root_obj.call_method(
            ready_key,
            &[],
            &mut activation,
            crate::avm1::ExecutionReason::Special,
        );
        return true;
    }
    false
}

/// Bind all SWTOR native `_root.*` host functions and invoke
/// `_root.onCustomFunctionsReady()` when present.
pub fn install_layout_editor_hooks(context: &mut UpdateContext<'_>) {
    if bind_root_host_functions(context) {
        let _ = invoke_custom_functions_ready(context);
    }
}

/// Parse and apply `fscommand("setVarAndCache", "<path>;;<type>;;<value>")`
/// synchronously onto the active movie.
pub fn apply_set_var_and_cache(context: &mut UpdateContext<'_>, args: &str) -> bool {
    let Some((var_path, rest)) = args.split_once(";;") else {
        return false;
    };
    let Some((type_tag, raw_val)) = rest.split_once(";;") else {
        return false;
    };
    let var_path = var_path.trim();
    if var_path.is_empty() {
        return false;
    }
    let val = if type_tag.trim().eq_ignore_ascii_case("number") {
        Value::Number(raw_val.trim().parse::<f64>().unwrap_or(0.0))
    } else if type_tag.trim().eq_ignore_ascii_case("boolean") {
        Value::Bool(raw_val.trim().eq_ignore_ascii_case("true") || raw_val.trim() == "1")
    } else {
        Value::String(raw_val.to_string())
    };
    set_avm1_variable_path(context, var_path, val)
}

/// Set a dot-separated AVM1 variable path (such as `_root.foo.bar`,
/// `_level0.foo.bar`, `_global.foo.bar`, or `as.Vars.myFlag`) on the movie,
/// used by `fscommand("setVarAndCache", ...)`. Missing intermediate objects
/// are created automatically (FA-03).
pub fn set_avm1_variable_path(context: &mut UpdateContext<'_>, path: &str, value: Value) -> bool {
    let Some(base_clip) = context.stage.root_clip() else {
        return false;
    };
    let trimmed = path.trim();
    if trimmed.is_empty() {
        return false;
    }
    let parts: Vec<&str> = trimmed.split('.').filter(|s| !s.is_empty()).collect();
    if parts.is_empty() {
        return false;
    }
    let mut activation = Avm1Activation::from_nothing(
        context,
        Avm1ActivationIdentifier::root("[SetAvm1VariablePath]"),
        base_clip,
    );
    let parent_segments = &parts[..parts.len() - 1];
    let Some(cur) = resolve_avm1_path_object(&mut activation, parent_segments, true, true) else {
        return false;
    };
    let leaf = AvmString::new_utf8(activation.gc(), parts[parts.len() - 1]);
    let avm1_val = value.into_avm1_direct(&mut activation);
    cur.set(leaf, avm1_val, &mut activation).is_ok()
}

/// Ensure `_root.__openhero_nameplates` exists as an AVM1 object map so
/// created `Nameplate` instances remain GC-rooted across frames.
fn nameplate_registry<'gc>(
    activation: &mut Avm1Activation<'_, 'gc>,
    root_obj: Avm1Object<'gc>,
) -> Option<Avm1Object<'gc>> {
    let reg_k = AvmString::new_utf8(activation.gc(), "__openhero_nameplates");
    if let Ok(existing) = root_obj.get(reg_k, activation)
        && let Some(obj) = existing.as_object(activation)
    {
        return Some(obj);
    }
    let obj_proto = activation.prototypes().object;
    let map = Avm1Object::new(&activation.context.strings, Some(obj_proto));
    let _ = root_obj.set(reg_k, Avm1Value::Object(map), activation);
    Some(map)
}

/// Create or update one floating Scaleform nameplate inside `bwaui_nameplates.gfx`
/// using the native `createNameplate` / `getMovieClip` contract.
#[allow(clippy::too_many_arguments)]
pub fn sync_nameplate(
    context: &mut UpdateContext<'_>,
    id: u64,
    x: f64,
    y: f64,
    scale_pct: f64,
    depth_order: i32,
    visible: bool,
    name: &str,
    title: &str,
    health_ratio: f64,
    // 0 the player and companion (green), 1 neutral (yellow), 2 hostile
    // (red), 3 any other friend (blue).
    attitude: u8,
    selected: bool,
) -> bool {
    let Some(base_clip) = context.stage.root_clip() else {
        return false;
    };
    let mut activation = Avm1Activation::from_nothing(
        context,
        Avm1ActivationIdentifier::root("[SyncNameplate]"),
        base_clip,
    );
    let Some(root_obj) = base_clip.object1_or_undef().as_object(&mut activation) else {
        return false;
    };
    let Some(registry) = nameplate_registry(&mut activation, root_obj) else {
        return false;
    };
    let id_k = AvmString::new_utf8(activation.gc(), id.to_string());
    let np = match registry
        .get(id_k, &mut activation)
        .ok()
        .and_then(|v| v.as_object(&mut activation))
    {
        Some(existing) => existing,
        None => {
            let create_k = AvmString::new_utf8(activation.gc(), "createNameplate");
            let created = root_obj
                .call_method(
                    create_k,
                    &[Avm1Value::Number(id as f64)],
                    &mut activation,
                    crate::avm1::ExecutionReason::Special,
                )
                .ok()
                .and_then(|v| v.as_object(&mut activation))
                .or_else(|| {
                    let loader = avm1_object_at_path(&mut activation, "as.Loader.NameplateLoader")?;
                    let get_k = AvmString::new_utf8(activation.gc(), "getNameplateLoader");
                    let inst = loader
                        .call_method(
                            get_k,
                            &[],
                            &mut activation,
                            crate::avm1::ExecutionReason::Special,
                        )
                        .ok()?
                        .as_object(&mut activation)?;
                    inst.call_method(
                        create_k,
                        &[Avm1Value::Number(id as f64)],
                        &mut activation,
                        crate::avm1::ExecutionReason::Special,
                    )
                    .ok()?
                    .as_object(&mut activation)
                });
            let Some(created) = created else {
                return false;
            };
            let _ = registry.set(id_k, Avm1Value::Object(created), &mut activation);
            created
        }
    };

    let prev_name_k = AvmString::new_utf8(activation.gc(), "__oh_name");
    let prev_title_k = AvmString::new_utf8(activation.gc(), "__oh_title");
    let prev_sel_k = AvmString::new_utf8(activation.gc(), "__oh_sel");
    let prev_hostile_k = AvmString::new_utf8(activation.gc(), "__oh_hostile");
    let prev_name = np
        .get(prev_name_k, &mut activation)
        .ok()
        .and_then(|v| v.coerce_to_string(&mut activation).ok())
        .map(|s| s.to_utf8_lossy().into_owned())
        .unwrap_or_default();
    let prev_title = np
        .get(prev_title_k, &mut activation)
        .ok()
        .and_then(|v| v.coerce_to_string(&mut activation).ok())
        .map(|s| s.to_utf8_lossy().into_owned())
        .unwrap_or_default();
    let prev_sel = avm1_get_bool(&mut activation, np, "__oh_sel");
    let prev_attitude = np
        .get(prev_hostile_k, &mut activation)
        .ok()
        .and_then(|v| v.coerce_to_f64(&mut activation).ok())
        .unwrap_or(-1.0);

    if prev_name != name || prev_title != title {
        let name_s = AvmString::new_utf8(activation.gc(), name);
        let title_s = AvmString::new_utf8(activation.gc(), title);
        let m_name_k = AvmString::new_utf8(activation.gc(), "m_name");
        let m_title_k = AvmString::new_utf8(activation.gc(), "m_title");
        let _ = np.set(m_name_k, Avm1Value::String(name_s), &mut activation);
        let _ = np.set(m_title_k, Avm1Value::String(title_s), &mut activation);
        let _ = np.set(prev_name_k, Avm1Value::String(name_s), &mut activation);
        let _ = np.set(prev_title_k, Avm1Value::String(title_s), &mut activation);
        let show_hp_k = AvmString::new_utf8(activation.gc(), "m_alwaysShowHP");
        let _ = np.set(show_hp_k, Avm1Value::Bool(true), &mut activation);
        let upd_text_k = AvmString::new_utf8(activation.gc(), "updateText");
        let _ = np.call_method(
            upd_text_k,
            &[],
            &mut activation,
            crate::avm1::ExecutionReason::Special,
        );
    }

    // Selection and reaction colour, once the plate's own clips exist (before
    // `m_loaded` its arrow and name box are not there to take them), and
    // again whenever they change. `setIsSelected` takes the movie's
    // `NP_SELECTEDSTATE_*` (1 none, 2 the target) and shows the arrow only
    // over the target; `setTextColor` (0..1 a channel) colours the name and
    // bars: red for an enemy, blue for a friendly NPC, green for the player
    // and the companion.
    let applied_k = AvmString::new_utf8(activation.gc(), "__oh_applied");
    let applied = avm1_get_bool(&mut activation, np, "__oh_applied");
    let loaded = avm1_get_bool(&mut activation, np, "m_loaded");
    if loaded && (!applied || prev_sel != selected || prev_attitude != f64::from(attitude)) {
        let sel_k = AvmString::new_utf8(activation.gc(), "m_selectedState");
        // `setIsSelected` does nothing when the state is already the one asked.
        let _ = np.set(sel_k, Avm1Value::Undefined, &mut activation);
        let set_sel_k = AvmString::new_utf8(activation.gc(), "setIsSelected");
        let _ = np.call_method(
            set_sel_k,
            &[Avm1Value::Number(if selected { 2.0 } else { 1.0 })],
            &mut activation,
            crate::avm1::ExecutionReason::Special,
        );
        let (r, g, b) = match attitude {
            2 => (1.0, 0.15, 0.15),
            1 => (1.0, 0.85, 0.15),
            3 => (0.25, 0.5, 1.0),
            _ => (0.15, 1.0, 0.2),
        };
        let colour_k = AvmString::new_utf8(activation.gc(), "setTextColor");
        let _ = np.call_method(
            colour_k,
            &[
                Avm1Value::Number(r),
                Avm1Value::Number(g),
                Avm1Value::Number(b),
                Avm1Value::Number(1.0),
            ],
            &mut activation,
            crate::avm1::ExecutionReason::Special,
        );
        let upd_colors_k = AvmString::new_utf8(activation.gc(), "updateColors");
        let _ = np.call_method(
            upd_colors_k,
            &[],
            &mut activation,
            crate::avm1::ExecutionReason::Special,
        );
        let _ = np.set(prev_sel_k, Avm1Value::Bool(selected), &mut activation);
        let _ = np.set(
            prev_hostile_k,
            Avm1Value::Number(f64::from(attitude)),
            &mut activation,
        );
        let _ = np.set(applied_k, Avm1Value::Bool(true), &mut activation);
    }

    // Health through the plate's own `setMaxHealth`/`setHealth`, which draw
    // its bar under the name (SWTOR shows it at full health too, its own
    // `m_alwaysShowHP`); out of a thousand, as the ratio is all there is.
    if loaded {
        let hp = (health_ratio.clamp(0.0, 1.0) * 1000.0).round();
        let shown_hp_k = AvmString::new_utf8(activation.gc(), "__oh_hp");
        let shown_hp = np
            .get(shown_hp_k, &mut activation)
            .ok()
            .and_then(|v| match v {
                Avm1Value::Number(n) => Some(n),
                _ => None,
            });
        if shown_hp != Some(hp) {
            for (method, value) in [
                ("setAlwaysShowHP", Avm1Value::Bool(true)),
                ("setMaxHealth", Avm1Value::Number(1000.0)),
                ("setHealth", Avm1Value::Number(hp)),
            ] {
                let k = AvmString::new_utf8(activation.gc(), method);
                let _ = np.call_method(
                    k,
                    &[value],
                    &mut activation,
                    crate::avm1::ExecutionReason::Special,
                );
            }
            // The bar's place under the name is laid out with it shown.
            let layout_k = AvmString::new_utf8(activation.gc(), "doLayout");
            let _ = np.call_method(
                layout_k,
                &[],
                &mut activation,
                crate::avm1::ExecutionReason::Special,
            );
            let _ = np.set(shown_hp_k, Avm1Value::Number(hp), &mut activation);
        }
    }

    let get_mc_k = AvmString::new_utf8(activation.gc(), "getMovieClip");
    let mc = np
        .call_method(
            get_mc_k,
            &[],
            &mut activation,
            crate::avm1::ExecutionReason::Special,
        )
        .ok()
        .and_then(|v| v.as_object(&mut activation))
        .or_else(|| avm1_get_obj(&mut activation, np, "m_movieClip"));

    if let Some(mc) = mc {
        let k_x = AvmString::new_utf8(activation.gc(), "_x");
        let k_y = AvmString::new_utf8(activation.gc(), "_y");
        let k_xs = AvmString::new_utf8(activation.gc(), "_xscale");
        let k_ys = AvmString::new_utf8(activation.gc(), "_yscale");
        let k_vis = AvmString::new_utf8(activation.gc(), "_visible");
        let _ = mc.set(k_x, Avm1Value::Number(x), &mut activation);
        let _ = mc.set(k_y, Avm1Value::Number(y), &mut activation);
        let _ = mc.set(k_xs, Avm1Value::Number(scale_pct), &mut activation);
        let _ = mc.set(k_ys, Avm1Value::Number(scale_pct), &mut activation);
        let _ = mc.set(k_vis, Avm1Value::Bool(visible), &mut activation);
        if depth_order >= 0 {
            let swap_k = AvmString::new_utf8(activation.gc(), "swapDepths");
            let _ = mc.call_method(
                swap_k,
                &[Avm1Value::Number(f64::from(depth_order))],
                &mut activation,
                crate::avm1::ExecutionReason::Special,
            );
        }
        // Keep health bar fill scaled to `health_ratio` when the clip exposes one.
        if let Some(bar) = avm1_get_obj(&mut activation, mc, "healthBarMC")
            .or_else(|| avm1_get_obj(&mut activation, mc, "mc_healthBar"))
        {
            let pct = (health_ratio.clamp(0.0, 1.0)) * 100.0;
            let _ = bar.set(k_xs, Avm1Value::Number(pct), &mut activation);
        }
    }
    true
}

/// Destroy one floating Scaleform nameplate inside `bwaui_nameplates.gfx`.
pub fn destroy_nameplate(context: &mut UpdateContext<'_>, id: u64) -> bool {
    let Some(base_clip) = context.stage.root_clip() else {
        return false;
    };
    let mut activation = Avm1Activation::from_nothing(
        context,
        Avm1ActivationIdentifier::root("[DestroyNameplate]"),
        base_clip,
    );
    let Some(root_obj) = base_clip.object1_or_undef().as_object(&mut activation) else {
        return false;
    };
    let Some(registry) = nameplate_registry(&mut activation, root_obj) else {
        return false;
    };
    let id_k = AvmString::new_utf8(activation.gc(), id.to_string());
    let Some(np) = registry
        .get(id_k, &mut activation)
        .ok()
        .and_then(|v| v.as_object(&mut activation))
    else {
        return false;
    };
    let clear_k = AvmString::new_utf8(activation.gc(), "clear");
    let _ = np.call_method(
        clear_k,
        &[],
        &mut activation,
        crate::avm1::ExecutionReason::Special,
    );
    // `NameplateLoader.destroyNameplate` only puts the plate to sleep: its
    // clip stays on the stage, drawn where it last stood. Take it off.
    if let Some(mc) = avm1_get_obj(&mut activation, np, "m_movieClip") {
        let vis_k = AvmString::new_utf8(activation.gc(), "_visible");
        let _ = mc.set(vis_k, Avm1Value::Bool(false), &mut activation);
        let remove_k = AvmString::new_utf8(activation.gc(), "removeMovieClip");
        let _ = mc.call_method(
            remove_k,
            &[],
            &mut activation,
            crate::avm1::ExecutionReason::Special,
        );
    }
    let destroy_k = AvmString::new_utf8(activation.gc(), "destroyNameplate");
    let destroyed_on_root = root_obj
        .get(destroy_k, &mut activation)
        .ok()
        .and_then(|v| v.as_object(&mut activation))
        .is_some();
    if destroyed_on_root {
        let _ = root_obj.call_method(
            destroy_k,
            &[Avm1Value::Object(np)],
            &mut activation,
            crate::avm1::ExecutionReason::Special,
        );
    } else if let Some(loader) = avm1_object_at_path(&mut activation, "as.Loader.NameplateLoader") {
        let get_k = AvmString::new_utf8(activation.gc(), "getNameplateLoader");
        if let Ok(inst_val) = loader.call_method(
            get_k,
            &[],
            &mut activation,
            crate::avm1::ExecutionReason::Special,
        ) && let Some(inst) = inst_val.as_object(&mut activation)
        {
            let _ = inst.call_method(
                destroy_k,
                &[Avm1Value::Object(np)],
                &mut activation,
                crate::avm1::ExecutionReason::Special,
            );
        }
    }
    let _ = registry.delete(&mut activation, id_k);
    true
}

/// Clear all active floating nameplates inside `bwaui_nameplates.gfx`.
pub fn clear_nameplates(context: &mut UpdateContext<'_>) -> bool {
    let Some(base_clip) = context.stage.root_clip() else {
        return false;
    };
    let mut activation = Avm1Activation::from_nothing(
        context,
        Avm1ActivationIdentifier::root("[ClearNameplates]"),
        base_clip,
    );
    let Some(root_obj) = base_clip.object1_or_undef().as_object(&mut activation) else {
        return false;
    };
    let clear_k = AvmString::new_utf8(activation.gc(), "clear");
    if root_obj
        .get(clear_k, &mut activation)
        .ok()
        .and_then(|v| v.as_object(&mut activation))
        .is_some()
    {
        let _ = root_obj.call_method(
            clear_k,
            &[],
            &mut activation,
            crate::avm1::ExecutionReason::Special,
        );
    } else if let Some(loader) = avm1_object_at_path(&mut activation, "as.Loader.NameplateLoader") {
        let get_k = AvmString::new_utf8(activation.gc(), "getNameplateLoader");
        if let Ok(inst_val) = loader.call_method(
            get_k,
            &[],
            &mut activation,
            crate::avm1::ExecutionReason::Special,
        ) && let Some(inst) = inst_val.as_object(&mut activation)
        {
            let _ = inst.call_method(
                clear_k,
                &[],
                &mut activation,
                crate::avm1::ExecutionReason::Special,
            );
        }
    }
    let reg_k = AvmString::new_utf8(activation.gc(), "__openhero_nameplates");
    let obj_proto = activation.prototypes().object;
    let fresh = Avm1Object::new(&activation.context.strings, Some(obj_proto));
    let _ = root_obj.set(reg_k, Avm1Value::Object(fresh), &mut activation);
    true
}

/// Read the movie's `_isDragging` flag, if defined on `_root`.
pub fn movie_is_dragging(context: &mut UpdateContext<'_>) -> bool {
    let Some(base_clip) = context.stage.root_clip() else {
        return false;
    };
    let mut activation = Avm1Activation::from_nothing(
        context,
        Avm1ActivationIdentifier::root("[IsDragging]"),
        base_clip,
    );
    let Some(root_obj) = base_clip.object1_or_undef().as_object(&mut activation) else {
        return false;
    };
    avm1_get_bool(&mut activation, root_obj, "_isDragging")
}

/// Native AVM1 callback attached to `PanelWindow` / `PanelSmallWindow`
/// `closeWindow` events so the Rust host resets its open-window toggle flag
/// immediately when the player clicks a window's X button.
fn panel_window_on_close<'gc>(
    activation: &mut Avm1Activation<'_, 'gc>,
    this: Avm1Object<'gc>,
    _args: &[Avm1Value<'gc>],
) -> Result<Avm1Value<'gc>, Avm1Error<'gc>> {
    let key_k = AvmString::new_utf8(activation.gc(), "_ohWindowKey");
    if let Ok(Avm1Value::String(k)) = this.get(key_k, activation)
        && let Some(ext) = avm1_object_at_path(activation, "flash.external.ExternalInterface")
    {
        let call_k = AvmString::new_utf8(activation.gc(), "call");
        let cmd_k = AvmString::new_utf8(activation.gc(), "cmdOpenHeroPanelClosed");
        let _ = ext.call_method(
            call_k,
            &[Avm1Value::String(cmd_k), Avm1Value::String(k)],
            activation,
            crate::avm1::ExecutionReason::Special,
        );
    }
    Ok(Avm1Value::Undefined)
}

/// Reveal any loaded `PanelWindow` (`CharacterSheet`, `Inventory`, `LogWindow`,
/// `AbilitiesWindow`) whose `windowContainer.window` stayed at `alpha == 0`
/// waiting for `onWindowConfigForm`.
/// Returns how many windows this call just filled, so the host can time the
/// wait from asking for a panel to seeing its content.
pub fn reveal_loaded_panel_windows(context: &mut UpdateContext<'_>) -> usize {
    use crate::display_object::{
        BoundsMode, DisplayObject, TDisplayObject, TDisplayObjectContainer,
    };
    fn walk<'gc>(
        ctx: &mut UpdateContext<'gc>,
        d: DisplayObject<'gc>,
        depth: usize,
        bars: &mut Vec<Avm1Object<'gc>>,
        groups: &mut Vec<Avm1Object<'gc>>,
        swtor_windows: &mut Vec<Avm1Object<'gc>>,
    ) {
        if depth > 0 && !d.visible() {
            return;
        }
        if let Some(name) = d.name() {
            let s = name.to_utf8_lossy();
            if s == "window" && depth >= 4 {
                if d.alpha() < 0.01 {
                    let b = d.world_bounds(BoundsMode::Engine);
                    let w = b.x_max.to_pixels() - b.x_min.to_pixels();
                    let h = b.y_max.to_pixels() - b.y_min.to_pixels();
                    if w > 10.0 && h > 10.0 && w < 4000.0 && h < 4000.0 {
                        d.set_alpha(1.0);
                    }
                }
                if let Avm1Value::Object(win_obj) = d.object1_or_undef() {
                    swtor_windows.push(win_obj);
                }
            }
            if depth >= 5
                && let Avm1Value::Object(obj) = d.object1_or_undef()
            {
                if s == "btnBar" {
                    bars.push(obj);
                } else if s == "panelGroup" {
                    groups.push(obj);
                }
            }
        }
        if depth < 18
            && let Some(c) = d.as_container()
        {
            for ch in c.iter_render_list() {
                walk(ctx, ch, depth + 1, bars, groups, swtor_windows);
            }
        }
    }
    let stage: DisplayObject<'_> = context.stage.into();
    let mut bars = Vec::new();
    let mut groups = Vec::new();
    let mut swtor_windows = Vec::new();
    walk(
        context,
        stage,
        0,
        &mut bars,
        &mut groups,
        &mut swtor_windows,
    );
    if bars.is_empty() && groups.is_empty() && swtor_windows.is_empty() {
        return 0;
    }
    let Some(base_clip) = context.stage.root_clip() else {
        return 0;
    };
    let mut filled = 0usize;
    let mut activation = Avm1Activation::from_nothing(
        context,
        Avm1ActivationIdentifier::root("[ActivatePanelBars]"),
        base_clip,
    );
    // PanelSmallWindow (standalone Inventory / Abilities) lives in
    // `as.Loader.MainHudLoader.m_mainHudInstance._newWindows`. If `onShown`
    // ran `invalidateData()` before `window.initialized` became true (or before
    // `SWTORWindow` installed its `panelSources` property), `window._panelSources`
    // stays empty. Re-invoke `invalidateData()` once `window.initialized` is true.
    let init_key = AvmString::new_utf8(activation.gc(), "initialized");
    let win_flag_key = AvmString::new_utf8(activation.gc(), "_ohPanelSourcesApplied");
    let win_src_key = AvmString::new_utf8(activation.gc(), "_panelSources");
    let win_base_key = AvmString::new_utf8(activation.gc(), "_panelBaseSource");
    let win_set_src_key = AvmString::new_utf8(activation.gc(), "panelSources");
    let pg_key = AvmString::new_utf8(activation.gc(), "panelGroup");
    let content_key = AvmString::new_utf8(activation.gc(), "content");
    let btn_close_key = AvmString::new_utf8(activation.gc(), "btnClose");
    let hit_key = AvmString::new_utf8(activation.gc(), "hit");
    let close_wired_key = AvmString::new_utf8(activation.gc(), "_ohCloseWired");
    let add_ev_key = AvmString::new_utf8(activation.gc(), "addEventListener");
    let click_val = Avm1Value::String(AvmString::new_utf8(activation.gc(), "click"));
    let on_click_close_val =
        Avm1Value::String(AvmString::new_utf8(activation.gc(), "onClickBtnClose"));
    // Ensure `window.panelGroup`, `window.btnClose`, and `window.hit` are bound
    // from `window.content` on `bwaui_panel_window.swf` / `bwaui_panel_small_window.swf`
    // if `SWTORWindow.configUI` ran before `content`'s children finished loading.
    for win in &swtor_windows {
        let Some(c) = win
            .get(content_key, &mut activation)
            .ok()
            .and_then(|v| v.as_object(&mut activation))
        else {
            continue;
        };
        let has_pg = win
            .get(pg_key, &mut activation)
            .ok()
            .and_then(|v| v.as_object(&mut activation))
            .is_some();
        if !has_pg
            && let Ok(pg_val) = c.get(pg_key, &mut activation)
            && pg_val.as_object(&mut activation).is_some()
        {
            let _ = win.set(pg_key, pg_val, &mut activation);
        }
        if !matches!(
            c.get(close_wired_key, &mut activation),
            Ok(Avm1Value::Bool(true))
        ) && let Ok(btn_val) = c.get(btn_close_key, &mut activation)
            && let Some(btn_obj) = btn_val.as_object(&mut activation)
        {
            let _ = win.set(btn_close_key, btn_val, &mut activation);
            let _ = btn_obj.call_method(
                add_ev_key,
                &[click_val, Avm1Value::Object(*win), on_click_close_val],
                &mut activation,
                crate::avm1::ExecutionReason::Special,
            );
            let _ = c.set(close_wired_key, Avm1Value::Bool(true), &mut activation);
        }
        let has_hit = win
            .get(hit_key, &mut activation)
            .ok()
            .and_then(|v| v.as_object(&mut activation))
            .is_some();
        if !has_hit
            && let Ok(hit_val) = c.get(hit_key, &mut activation)
            && hit_val.as_object(&mut activation).is_some()
        {
            let _ = win.set(hit_key, hit_val, &mut activation);
        }
    }
    // Also wire WorldMap's close button / `closeWindow` event (WorldMap is not
    // in `_newWindows`, so its `window.btnClose` -> `closeWindow` needs explicit
    // wiring onto `WorldMap.m_instance.onCloseButtonReleased`).
    if let Some(wm) =
        avm1_object_at_path(&mut activation, "as.UI.Window.WorldMap.WorldMap.m_instance")
    {
        let win_key = AvmString::new_utf8(activation.gc(), "window");
        let wm_wired_key = AvmString::new_utf8(activation.gc(), "_ohWmCloseWired");
        let close_win_val = Avm1Value::String(AvmString::new_utf8(activation.gc(), "closeWindow"));
        let on_close_rel_val = Avm1Value::String(AvmString::new_utf8(
            activation.gc(),
            "onCloseButtonReleased",
        ));
        if let Some(win) = wm
            .get(win_key, &mut activation)
            .ok()
            .and_then(|v| v.as_object(&mut activation))
            && !matches!(
                win.get(wm_wired_key, &mut activation),
                Ok(Avm1Value::Bool(true))
            )
        {
            if let Ok(btn_val) = win.get(btn_close_key, &mut activation)
                && let Some(btn_obj) = btn_val.as_object(&mut activation)
            {
                let _ = btn_obj.call_method(
                    add_ev_key,
                    &[click_val, Avm1Value::Object(wm), on_close_rel_val],
                    &mut activation,
                    crate::avm1::ExecutionReason::Special,
                );
            }
            let _ = win.call_method(
                add_ev_key,
                &[close_win_val, Avm1Value::Object(wm), on_close_rel_val],
                &mut activation,
                crate::avm1::ExecutionReason::Special,
            );
            let _ = win.set(wm_wired_key, Avm1Value::Bool(true), &mut activation);
        }
    }
    if let Some(new_windows) = avm1_object_at_path(
        &mut activation,
        "as.Loader.MainHudLoader.m_mainHudInstance._newWindows",
    ) {
        let inv_key = AvmString::new_utf8(activation.gc(), "invalidateData");
        let loaded_key = AvmString::new_utf8(activation.gc(), "m_loaded");
        let win_key = AvmString::new_utf8(activation.gc(), "window");
        let drag_area_key = AvmString::new_utf8(activation.gc(), "m_dragAreaMC");
        let drag_wired_key = AvmString::new_utf8(activation.gc(), "_ohDragWired");
        let update_drag_key = AvmString::new_utf8(activation.gc(), "updateDrag");
        let close_win_val = Avm1Value::String(AvmString::new_utf8(activation.gc(), "closeWindow"));
        let on_close_rel_val = Avm1Value::String(AvmString::new_utf8(
            activation.gc(),
            "onCloseButtonReleased",
        ));
        let win_key_prop = AvmString::new_utf8(activation.gc(), "_ohWindowKey");
        let notify_prop = AvmString::new_utf8(activation.gc(), "_ohNotifyClosed");
        let notify_val = Avm1Value::String(notify_prop);
        let mut notify_fn_cache: Option<Avm1Object<'_>> = None;
        let mut wm_cache: Option<Option<Avm1Object<'_>>> = None;
        let centered_key = AvmString::new_utf8(activation.gc(), "_ohCentered");
        let size_key = AvmString::new_utf8(activation.gc(), "m_dynamic_window_size");
        let x_key = AvmString::new_utf8(activation.gc(), "x");
        let y_key = AvmString::new_utf8(activation.gc(), "y");
        let layout_key = AvmString::new_utf8(activation.gc(), "layoutWindow");
        let keys = new_windows.get_keys(&mut activation, false);
        let custom_win_key = AvmString::new_utf8(activation.gc(), "__ohCustomWindow");
        for k in keys {
            if let Some(w) = new_windows
                .get(k, &mut activation)
                .ok()
                .and_then(|v| v.as_object(&mut activation))
            {
                // FA-32: never mutate anchors or properties of custom injected windows.
                if matches!(
                    w.get(custom_win_key, &mut activation),
                    Ok(Avm1Value::Bool(true))
                ) {
                    continue;
                }
                // Always ensure `w.m_dragAreaMC` is wired to `window.content.hit`
                // and `window` close events reach `w.onCloseButtonReleased`.
                if let Some(win) = w
                    .get(win_key, &mut activation)
                    .ok()
                    .and_then(|v| v.as_object(&mut activation))
                    && let Some(c) = win
                        .get(content_key, &mut activation)
                        .ok()
                        .and_then(|v| v.as_object(&mut activation))
                    && !matches!(
                        c.get(drag_wired_key, &mut activation),
                        Ok(Avm1Value::Bool(true))
                    )
                    && let Ok(hit_val) = c.get(hit_key, &mut activation)
                    && hit_val.as_object(&mut activation).is_some()
                {
                    let _ = w.set(drag_area_key, hit_val, &mut activation);
                    let _ = w.call_method(
                        update_drag_key,
                        &[],
                        &mut activation,
                        crate::avm1::ExecutionReason::Special,
                    );
                    // PanelWindow / PanelSmallWindow default to `ANCHOR_TYPE_FULL` (4),
                    // which WindowManagerFullAnchor pins to (0, 0) even when
                    // `m_isMoveable` is true. Switching to `ANCHOR_TYPE_EDGE` (2)
                    // with `m_useGlobalScale = false` and TOP_LEFT alignment lets
                    // WindowLayout + WindowManagerEdgeAnchor drag them smoothly
                    // while keeping their native 100% scale and on-screen origin.
                    if let Some(edge_val) = avm1_object_at_path(
                        &mut activation,
                        "as.UI.Window.WindowManager.WindowManagerAnchorTypes",
                    )
                    .and_then(|t| {
                        let k = AvmString::new_utf8(activation.gc(), "ANCHOR_TYPE_EDGE");
                        t.get(k, &mut activation).ok()
                    }) {
                        let use_gs_k = AvmString::new_utf8(activation.gc(), "m_useGlobalScale");
                        let _ = w.set(use_gs_k, Avm1Value::Bool(false), &mut activation);
                        let set_at = AvmString::new_utf8(activation.gc(), "setAnchorType");
                        let _ = w.call_method(
                            set_at,
                            &[edge_val],
                            &mut activation,
                            crate::avm1::ExecutionReason::Special,
                        );
                        // Centred on screen, as the game opens these windows:
                        // a window pinned near the top-left corner sits under
                        // the player's and companion's frames, which hide its
                        // first tab (the log's MISSIONS, the sheet's GEAR).
                        let centered = avm1_object_at_path(
                            &mut activation,
                            "as.UI.Window.WindowManager.WindowManager",
                        )
                        .and_then(|m| {
                            let k = AvmString::new_utf8(activation.gc(), "ALIGN_CENTERED");
                            m.get(k, &mut activation).ok()
                        })
                        .filter(|v| !matches!(v, Avm1Value::Undefined));
                        let (align, offset) = match centered {
                            Some(c) => (c, (0.0, 0.0)),
                            None => (Avm1Value::Number(1.0), (80.0, 60.0)),
                        };
                        let set_align = AvmString::new_utf8(activation.gc(), "setAnchorAlignment");
                        let _ = w.call_method(
                            set_align,
                            &[align],
                            &mut activation,
                            crate::avm1::ExecutionReason::Special,
                        );
                        let set_off = AvmString::new_utf8(activation.gc(), "setAnchorOffset");
                        let _ = w.call_method(
                            set_off,
                            &[Avm1Value::Number(offset.0), Avm1Value::Number(offset.1)],
                            &mut activation,
                            crate::avm1::ExecutionReason::Special,
                        );
                    }
                    let _ = win.call_method(
                        add_ev_key,
                        &[close_win_val, Avm1Value::Object(w), on_close_rel_val],
                        &mut activation,
                        crate::avm1::ExecutionReason::Special,
                    );
                    let notify_fn = *notify_fn_cache.get_or_insert_with(|| {
                        let fn_key = AvmString::new_utf8(activation.gc(), "Function");
                        let fn_proto = activation.resolve_prototype([fn_key]);
                        crate::avm1::FunctionObject::native(panel_window_on_close).build(
                            activation.strings(),
                            fn_proto,
                            None,
                        )
                    });
                    let _ = w.set(win_key_prop, Avm1Value::String(k), &mut activation);
                    let _ = w.set(notify_prop, Avm1Value::Object(notify_fn), &mut activation);
                    let _ = win.call_method(
                        add_ev_key,
                        &[close_win_val, Avm1Value::Object(w), notify_val],
                        &mut activation,
                        crate::avm1::ExecutionReason::Special,
                    );
                    let _ = c.set(drag_wired_key, Avm1Value::Bool(true), &mut activation);
                    filled += 1;
                }
                // Centring needs the window's size, which it only has once its
                // panels have loaded: hand it to the window manager then and
                // lay the window out again, once.
                if !matches!(
                    w.get(centered_key, &mut activation),
                    Ok(Avm1Value::Bool(true))
                ) && let Some(win) = w
                    .get(win_key, &mut activation)
                    .ok()
                    .and_then(|v| v.as_object(&mut activation))
                    && matches!(
                        win.get(content_key, &mut activation)
                            .ok()
                            .and_then(|v| v.as_object(&mut activation))
                            .map(|c| c.get(drag_wired_key, &mut activation)),
                        Some(Ok(Avm1Value::Bool(true)))
                    )
                    && let Some(d) = win.as_display_object()
                    && let Ok(Avm1Value::Object(size)) = w.get(size_key, &mut activation)
                    && let Some(wm) = *wm_cache.get_or_insert_with(|| {
                        avm1_object_at_path(
                            &mut activation,
                            "as.UI.Window.WindowManager.WindowManager",
                        )
                        .and_then(|cls| {
                            let get_wm = AvmString::new_utf8(activation.gc(), "getWindowManager");
                            cls.call_method(
                                get_wm,
                                &[],
                                &mut activation,
                                crate::avm1::ExecutionReason::Special,
                            )
                            .ok()
                        })
                        .and_then(|v| v.coerce_to_object(&mut activation).ok().flatten())
                    })
                {
                    let (width, height) = (d.width(), d.height());
                    if width > 200.0 && height > 150.0 {
                        let _ = size.set(x_key, Avm1Value::Number(width), &mut activation);
                        let _ = size.set(y_key, Avm1Value::Number(height), &mut activation);
                        let _ = wm.call_method(
                            layout_key,
                            &[Avm1Value::Object(w)],
                            &mut activation,
                            crate::avm1::ExecutionReason::Special,
                        );
                        let _ = w.set(centered_key, Avm1Value::Bool(true), &mut activation);
                    }
                }
                if matches!(
                    w.get(win_flag_key, &mut activation),
                    Ok(Avm1Value::Bool(true))
                ) {
                    continue;
                }
                if !matches!(
                    w.get(loaded_key, &mut activation),
                    Ok(Avm1Value::Bool(true))
                ) {
                    continue;
                }
                let Ok(w_src @ Avm1Value::String(s)) = w.get(win_src_key, &mut activation) else {
                    continue;
                };
                if s.is_empty() {
                    continue;
                }
                if let Some(win) = w
                    .get(win_key, &mut activation)
                    .ok()
                    .and_then(|v| v.as_object(&mut activation))
                    && matches!(
                        win.get(init_key, &mut activation),
                        Ok(Avm1Value::Bool(true))
                    )
                {
                    let has_pg = win
                        .get(pg_key, &mut activation)
                        .ok()
                        .and_then(|v| v.as_object(&mut activation))
                        .is_some();
                    if !has_pg
                        && let Some(c) = win
                            .get(content_key, &mut activation)
                            .ok()
                            .and_then(|v| v.as_object(&mut activation))
                        && let Ok(pg_val) = c.get(pg_key, &mut activation)
                        && pg_val.as_object(&mut activation).is_some()
                    {
                        let _ = win.set(pg_key, pg_val, &mut activation);
                    }
                    let _ = w.set(win_flag_key, Avm1Value::Bool(true), &mut activation);
                    let _ = w.call_method(
                        inv_key,
                        &[],
                        &mut activation,
                        crate::avm1::ExecutionReason::Special,
                    );
                    let title_key = AvmString::new_utf8(activation.gc(), "_title");
                    let set_title_key = AvmString::new_utf8(activation.gc(), "setTitle");
                    if let Ok(title_val @ Avm1Value::String(ts)) = w.get(title_key, &mut activation)
                        && !ts.is_empty()
                    {
                        let _ = w.call_method(
                            set_title_key,
                            &[title_val],
                            &mut activation,
                            crate::avm1::ExecutionReason::Special,
                        );
                    }
                    if let Some(pg) = win
                        .get(pg_key, &mut activation)
                        .ok()
                        .and_then(|v| v.as_object(&mut activation))
                    {
                        let pg_empty = !matches!(
                            pg.get(win_src_key, &mut activation),
                            Ok(Avm1Value::String(ps)) if !ps.is_empty()
                        );
                        if pg_empty {
                            let _ = pg.set(win_set_src_key, w_src, &mut activation);
                        }
                    }
                }
            }
        }
    }
    for win in swtor_windows {
        if matches!(
            win.get(win_flag_key, &mut activation),
            Ok(Avm1Value::Bool(true))
        ) {
            continue;
        }
        if !matches!(
            win.get(init_key, &mut activation),
            Ok(Avm1Value::Bool(true))
        ) {
            continue;
        }
        let has_base = matches!(
            win.get(win_base_key, &mut activation),
            Ok(Avm1Value::String(s)) if !s.is_empty()
        );
        if has_base {
            let _ = win.set(win_flag_key, Avm1Value::Bool(true), &mut activation);
            continue;
        }
        if let Ok(src @ Avm1Value::String(s)) = win.get(win_src_key, &mut activation)
            && !s.is_empty()
        {
            let _ = win.set(win_flag_key, Avm1Value::Bool(true), &mut activation);
            let _ = win.set(win_set_src_key, src, &mut activation);
        }
    }
    let flag_key = AvmString::new_utf8(activation.gc(), "_ohAutoSelected");
    let rend_key = AvmString::new_utf8(activation.gc(), "renderers");
    let len_key = AvmString::new_utf8(activation.gc(), "length");
    let sel_key = AvmString::new_utf8(activation.gc(), "selectedIndex");
    let raw_sel_key = AvmString::new_utf8(activation.gc(), "_selectedIndex");
    for bar in bars {
        if matches!(
            bar.get(flag_key, &mut activation),
            Ok(Avm1Value::Bool(true))
        ) {
            continue;
        }
        if let Ok(Avm1Value::Object(rends)) = bar.get(rend_key, &mut activation)
            && let Ok(len_val) = rends.get(len_key, &mut activation)
            && let Ok(len) = len_val.coerce_to_i32(&mut activation)
            && len > 0
        {
            let _ = bar.set(flag_key, Avm1Value::Bool(true), &mut activation);
            let _ = bar.set(raw_sel_key, Avm1Value::Number(-1.0), &mut activation);
            let _ = bar.set(sel_key, Avm1Value::Number(0.0), &mut activation);
        }
    }
    // Single-source PanelSmallWindow (standalone Inventory / Abilities) has a
    // hidden btnBar and loads via `panelGroup.rebuildPanelSources()` once
    // `panelGroup.container` exists.
    let cur_key = AvmString::new_utf8(activation.gc(), "currentRenderer");
    let src_key = AvmString::new_utf8(activation.gc(), "_panelSources");
    let cont_key = AvmString::new_utf8(activation.gc(), "container");
    let show_bar_key = AvmString::new_utf8(activation.gc(), "_showBtnBar");
    let rebuild_key = AvmString::new_utf8(activation.gc(), "rebuildPanelSources");
    for pg in groups {
        if matches!(pg.get(flag_key, &mut activation), Ok(Avm1Value::Bool(true))) {
            continue;
        }
        if !matches!(pg.get(init_key, &mut activation), Ok(Avm1Value::Bool(true))) {
            continue;
        }
        if pg
            .get(cur_key, &mut activation)
            .ok()
            .and_then(|v| v.as_object(&mut activation))
            .is_some()
        {
            let _ = pg.set(flag_key, Avm1Value::Bool(true), &mut activation);
            continue;
        }
        if matches!(
            pg.get(show_bar_key, &mut activation),
            Ok(Avm1Value::Bool(true))
        ) {
            continue;
        }
        if pg
            .get(cont_key, &mut activation)
            .ok()
            .and_then(|v| v.as_object(&mut activation))
            .is_none()
        {
            continue;
        }
        let has_sources = match pg.get(src_key, &mut activation) {
            Ok(Avm1Value::String(s)) => !s.is_empty(),
            Ok(Avm1Value::Object(_)) => true,
            _ => false,
        };
        if has_sources {
            let _ = pg.set(flag_key, Avm1Value::Bool(true), &mut activation);
            let _ = pg.call_method(
                rebuild_key,
                &[],
                &mut activation,
                crate::avm1::ExecutionReason::Special,
            );
        }
    }
    filled
}

/// Set `as.UI.Managers.GUIProfileManager.GUIProfileManager.m_currentProfileName`
/// so `EditLayoutWindow` displays the active profile name instead of `undefined`.
pub fn set_current_gui_profile_name(context: &mut UpdateContext<'_>, name: &str) {
    let Some(base_clip) = context.stage.root_clip() else {
        return;
    };
    let mut activation = Avm1Activation::from_nothing(
        context,
        Avm1ActivationIdentifier::root("[SetGuiProfileName]"),
        base_clip,
    );
    if let Some(mgr) = avm1_object_at_path(
        &mut activation,
        "as.UI.Managers.GUIProfileManager.GUIProfileManager",
    ) {
        let key = AvmString::new_utf8(activation.gc(), "m_currentProfileName");
        let val = Avm1Value::String(AvmString::new_utf8(activation.gc(), name));
        let _ = mgr.set(key, val, &mut activation);
    }
}

/// Show or hide `ConversationResponse`'s root movie clip so the reply wheel is
/// only visible while choices are active.
pub fn set_conversation_response_visible(context: &mut UpdateContext<'_>, visible: bool) {
    let Some(base_clip) = context.stage.root_clip() else {
        return;
    };
    let mut activation = Avm1Activation::from_nothing(
        context,
        Avm1ActivationIdentifier::root("[ConversationResponseVisible]"),
        base_clip,
    );
    let Some(cls) = avm1_object_at_path(
        &mut activation,
        "as.UI.Window.Conversation.ConversationResponse",
    ) else {
        return;
    };
    let inst_k = AvmString::new_utf8(activation.gc(), "m_conversationResponse");
    if let Ok(inst_v) = cls.get(inst_k, &mut activation)
        && let Some(inst) = inst_v.coerce_to_object(&mut activation).ok().flatten()
    {
        let mc_k = AvmString::new_utf8(activation.gc(), "m_movieClip");
        if let Ok(mc_v) = inst.get(mc_k, &mut activation)
            && let Some(mc) = mc_v.coerce_to_object(&mut activation).ok().flatten()
            && let Some(d) = mc.as_display_object()
        {
            d.set_visible(activation.context, visible);
        }
    }
}

/// Hides the reply wheel a `count`-reply set does not use (2 or 3), as the
/// wheel hides itself when its own button is released: a reply picked
/// another way (a key, a script) never releases it, so the last wheel
/// would stay up under the next one.
pub fn hide_unused_conversation_wheel(context: &mut UpdateContext<'_>, count: usize) {
    let Some(base_clip) = context.stage.root_clip() else {
        return;
    };
    let mut activation = Avm1Activation::from_nothing(
        context,
        Avm1ActivationIdentifier::root("[ConversationResponseWheel]"),
        base_clip,
    );
    let Some(cls) = avm1_object_at_path(
        &mut activation,
        "as.UI.Window.Conversation.ConversationResponse",
    ) else {
        return;
    };
    let inst_k = AvmString::new_utf8(activation.gc(), "m_conversationResponse");
    let Some(inst) = cls
        .get(inst_k, &mut activation)
        .ok()
        .and_then(|v| v.coerce_to_object(&mut activation).ok().flatten())
    else {
        return;
    };
    let unused = if count >= 3 {
        "m_twoChoice"
    } else {
        "m_threeChoice"
    };
    let wheel_k = AvmString::new_utf8(activation.gc(), unused);
    if let Some(wheel) = inst
        .get(wheel_k, &mut activation)
        .ok()
        .and_then(|v| v.coerce_to_object(&mut activation).ok().flatten())
    {
        let visible_k = AvmString::new_utf8(activation.gc(), "visible");
        let _ = wheel.set(visible_k, Avm1Value::Bool(false), &mut activation);
    }
}

pub struct MenubarEntrySpec {
    pub id: String,
    pub label: String,
    pub is_custom: bool,
    pub const_name: Option<String>,
}

pub struct MenubarCategorySpec {
    pub field: String,
    pub handler: String,
    pub enabled: bool,
    pub entries: Vec<MenubarEntrySpec>,
}

fn menubar_on_change<'gc>(
    activation: &mut Avm1Activation<'_, 'gc>,
    _this: Avm1Object<'gc>,
    args: &[Avm1Value<'gc>],
) -> Result<Avm1Value<'gc>, Avm1Error<'gc>> {
    let Some(opt_val) = args.first() else {
        return Ok(Avm1Value::Undefined);
    };
    let Some(opt) = opt_val.coerce_to_object(activation).ok().flatten() else {
        return Ok(Avm1Value::Undefined);
    };

    // Prefer our explicit `__openhero_item_id` tag set by `apply_avm1_menubar`
    // so both custom OpenHero entries and built-in panels that OpenHero drives
    // (Character Sheet, Inventory, Abilities, Disciplines, Mission Log, World
    // Map, Interface Editor) use the exact same toggle + panel-sync path as
    // their keyboard shortcuts.
    let item_id_key = AvmString::new_utf8(activation.gc(), "__openhero_item_id");
    let item_id = opt
        .get(item_id_key, activation)
        .ok()
        .and_then(|v| match v {
            Avm1Value::String(s) => Some(s.to_utf8_lossy().into_owned()),
            _ => None,
        })
        .unwrap_or_default();

    let get_type = AvmString::new_utf8(activation.gc(), "getOptionType");
    let opt_type = opt.call_method(
        get_type,
        &[],
        activation,
        crate::avm1::ExecutionReason::Special,
    )?;
    let type_str = opt_type
        .coerce_to_string(activation)
        .map(|s| s.to_utf8_lossy().into_owned())
        .unwrap_or_default();

    let host_id = if item_id.starts_with("openhero_")
        || matches!(
            item_id.as_str(),
            "character_sheet"
                | "inventory"
                | "abilities"
                | "disciplines"
                | "mission_log"
                | "world_map"
                | "interface_editor"
                | "preferences"
                | "ship"
                | "crew_skills"
                | "logout"
        ) {
        Some(item_id.as_str())
    } else if type_str.starts_with("openhero_") {
        Some(type_str.as_str())
    } else {
        None
    };

    if let Some(id) = host_id {
        if let Some(ext) = avm1_object_at_path(activation, "flash.external.ExternalInterface") {
            let call_k = AvmString::new_utf8(activation.gc(), "call");
            let cmd_k = AvmString::new_utf8(activation.gc(), "cmdOpenHeroMenubarSelect");
            let id_k = AvmString::new_utf8(activation.gc(), id);
            let _ = ext.call_method(
                call_k,
                &[Avm1Value::String(cmd_k), Avm1Value::String(id_k)],
                activation,
                crate::avm1::ExecutionReason::Special,
            );
        }
        // Mirror SWTOR's built-in on*PulldownSelect handlers by clearing the
        // currently-displayed pulldown so hovering the same tab re-opens it.
        if let Some(menubar_cls) = avm1_object_at_path(activation, "as.Menubar") {
            let get_mb = AvmString::new_utf8(activation.gc(), "getMenubar");
            if let Ok(mb_val) = menubar_cls.call_method(
                get_mb,
                &[],
                activation,
                crate::avm1::ExecutionReason::Special,
            ) && let Ok(Some(mb)) = mb_val.coerce_to_object(activation)
            {
                let set_cur = AvmString::new_utf8(activation.gc(), "setCurrentPulldown");
                let _ = mb.call_method(
                    set_cur,
                    &[Avm1Value::Number(0.0)],
                    activation,
                    crate::avm1::ExecutionReason::Special,
                );
            }
        }
        return Ok(Avm1Value::Undefined);
    }

    let orig_key = AvmString::new_utf8(activation.gc(), "__openhero_orig_handler");
    if let Ok(handler_val) = opt.get(orig_key, activation)
        && let Ok(handler_str) = handler_val.coerce_to_string(activation)
    {
        let handler_name = handler_str.to_utf8_lossy().into_owned();
        if !handler_name.is_empty()
            && let Some(menubar_cls) = avm1_object_at_path(activation, "as.Menubar")
        {
            let get_mb = AvmString::new_utf8(activation.gc(), "getMenubar");
            if let Ok(mb_val) = menubar_cls.call_method(
                get_mb,
                &[],
                activation,
                crate::avm1::ExecutionReason::Special,
            ) && let Ok(Some(mb)) = mb_val.coerce_to_object(activation)
            {
                let h_key = AvmString::new_utf8(activation.gc(), &handler_name);
                let _ = mb.call_method(
                    h_key,
                    &[*opt_val],
                    activation,
                    crate::avm1::ExecutionReason::Special,
                );
            }
        }
    }
    Ok(Avm1Value::Undefined)
}

/// Set on the item list of each dropdown [`apply_avm1_menubar`] fills. The
/// movie throws the lists away when it fills the dropdowns itself, so a list
/// without it is the movie's own.
const MENUBAR_LIST_MARK: &str = "__openhero_list";

/// Whether the item list of `menubar`'s Options dropdown is the movie's own.
/// The movie fills every dropdown at once, so this one stands for all.
/// `None` when it has no list.
fn menubar_list_is_the_movies<'gc>(
    activation: &mut Avm1Activation<'_, 'gc>,
    menubar: Avm1Object<'gc>,
) -> Option<bool> {
    // The dropdown and its list go by the same name.
    let key = AvmString::new_utf8(activation.gc(), "m_pulldownOptions");
    let dropdown = menubar.get(key, activation).ok()?.as_object(activation)?;
    let list = dropdown.get(key, activation).ok()?.as_object(activation)?;
    let mark = AvmString::new_utf8(activation.gc(), MENUBAR_LIST_MARK);
    let marked = list
        .get(mark, activation)
        .is_ok_and(|v| v.as_bool(activation.swf_version()));
    Some(!marked)
}

/// Whether the movie has filled the menubar's dropdowns with its own items.
/// It does so each time the menubar comes back after a conversation, the
/// galaxy map or another screen that hides it.
pub fn avm1_menubar_was_refilled(context: &mut UpdateContext<'_>) -> bool {
    let Some(base_clip) = context.stage.root_clip() else {
        return false;
    };
    let mut activation = Avm1Activation::from_nothing(
        context,
        Avm1ActivationIdentifier::root("[MenubarRefilled]"),
        base_clip,
    );
    let Some(menubar) = avm1_object_at_path(&mut activation, "as.Menubar.m_menubar") else {
        return false;
    };
    let loaded = AvmString::new_utf8(activation.gc(), "m_loaded");
    menubar
        .get(loaded, &mut activation)
        .is_ok_and(|v| v.as_bool(activation.swf_version()))
        && menubar_list_is_the_movies(&mut activation, menubar) == Some(true)
}

/// Applies `categories` to `as.Menubar`: hides/shows each pulldown icon,
/// rebuilds each dropdown's `m_pulldownOptions`, and re-runs `doLayout()`.
pub fn apply_avm1_menubar(
    context: &mut UpdateContext<'_>,
    categories: &[MenubarCategorySpec],
) -> bool {
    let Some(base_clip) = context.stage.root_clip() else {
        return false;
    };
    let mut activation = Avm1Activation::from_nothing(
        context,
        Avm1ActivationIdentifier::root("[ApplyMenubar]"),
        base_clip,
    );
    let Some(menubar_cls) = avm1_object_at_path(&mut activation, "as.Menubar") else {
        return false;
    };
    let get_mb = AvmString::new_utf8(activation.gc(), "getMenubar");
    let Ok(mb_val) = menubar_cls.call_method(
        get_mb,
        &[],
        &mut activation,
        crate::avm1::ExecutionReason::Special,
    ) else {
        return false;
    };
    let Some(mb) = mb_val.coerce_to_object(&mut activation).ok().flatten() else {
        return false;
    };
    let loaded_key = AvmString::new_utf8(activation.gc(), "m_loaded");
    if !mb
        .get(loaded_key, &mut activation)
        .is_ok_and(|v| v.as_bool(activation.swf_version()))
    {
        return false;
    }

    // Keep the movie's own MenuBarPulldownOption objects, read anew each time
    // the movie has filled the dropdowns: it makes new ones then.
    let snap_key = AvmString::new_utf8(activation.gc(), "__openhero_orig_options");
    let refilled = menubar_list_is_the_movies(&mut activation, mb) == Some(true);
    let snap_obj = match mb.get(snap_key, &mut activation) {
        Ok(Avm1Value::Object(o)) if !refilled => o,
        _ => {
            let obj_proto = activation.prototypes().object;
            let obj = Avm1Object::new(&activation.strings(), Some(obj_proto));
            let _ = mb.set(snap_key, Avm1Value::Object(obj), &mut activation);
            let opts_key = AvmString::new_utf8(activation.gc(), "m_pulldownOptions");
            let get_type = AvmString::new_utf8(activation.gc(), "getOptionType");
            let orig_h_key = AvmString::new_utf8(activation.gc(), "__openhero_orig_handler");
            for cat in categories {
                let f_key = AvmString::new_utf8(activation.gc(), &cat.field);
                let Ok(pd_val) = mb.get(f_key, &mut activation) else {
                    continue;
                };
                let Some(pd) = pd_val.coerce_to_object(&mut activation).ok().flatten() else {
                    continue;
                };
                let Ok(arr_val) = pd.get(opts_key, &mut activation) else {
                    continue;
                };
                let Some(arr) = arr_val.coerce_to_object(&mut activation).ok().flatten() else {
                    continue;
                };
                let len = arr.length(&mut activation).unwrap_or(0);
                for idx in 0..len {
                    let elem = arr.get_element(&mut activation, idx);
                    if let Ok(Some(opt)) = elem.coerce_to_object(&mut activation)
                        && let Ok(t_val) = opt.call_method(
                            get_type,
                            &[],
                            &mut activation,
                            crate::avm1::ExecutionReason::Special,
                        )
                        && let Ok(t_str) = t_val.coerce_to_string(&mut activation)
                    {
                        let h_str = AvmString::new_utf8(activation.gc(), &cat.handler);
                        let _ = opt.set(orig_h_key, Avm1Value::String(h_str), &mut activation);
                        let _ = obj.set(t_str, elem, &mut activation);
                    }
                }
            }
            obj
        }
    };

    let consts = avm1_object_at_path(&mut activation, "as.UI.Window.MenuBar.MenuBarConstants");
    let opt_cls = avm1_object_at_path(
        &mut activation,
        "as.UI.Window.MenuBar.MenuBarPulldownOption",
    );
    let style_menu =
        avm1_object_at_path(&mut activation, "as.UI.Component.PullDown.PulldownOption")
            .and_then(|o| {
                let k = AvmString::new_utf8(activation.gc(), "STYLE_MENU");
                o.get(k, &mut activation).ok()
            })
            .unwrap_or(Avm1Value::Number(0.0));

    let fn_key = AvmString::new_utf8(activation.gc(), "Function");
    let fn_proto = activation.resolve_prototype([fn_key]);
    let on_change_fn = crate::avm1::FunctionObject::native(menubar_on_change).build(
        activation.strings(),
        fn_proto,
        None,
    );

    let mut active_pds: Vec<Avm1Value<'_>> = Vec::new();

    // Lazily inject any custom pulldown categories (such as `m_pulldownDebug`
    // or custom menu categories) onto `as.Menubar` with dynamically allocated
    // category IDs starting at 99 (FA-33).
    let by_cat_opt = mb
        .get(
            AvmString::new_utf8(activation.gc(), "m_pulldownsByCategory"),
            &mut activation,
        )
        .ok()
        .and_then(|v| v.coerce_to_object(&mut activation).ok().flatten());
    let mut next_custom_cat_id: u32 = 99;
    for cat in categories {
        let cat_k = AvmString::new_utf8(activation.gc(), &cat.field);
        let has_pd = mb
            .get(cat_k, &mut activation)
            .ok()
            .and_then(|v| v.coerce_to_object(&mut activation).ok().flatten())
            .is_some();
        if has_pd {
            continue;
        }
        // Only dynamically synthesize pulldowns for non-vanilla custom fields
        // (such as `m_pulldownDebug` or `m_pulldownCustom*`).
        if cat.field != "m_pulldownDebug" && !cat.field.starts_with("m_pulldownCustom") {
            continue;
        }
        if let Some(pd_cls) =
            avm1_object_at_path(&mut activation, "as.UI.Component.PullDown.MenuBarPulldown")
            && let Ok(opt_val) = mb.get(
                AvmString::new_utf8(activation.gc(), "m_pulldownOptions"),
                &mut activation,
            )
            && let Ok(Some(opt_pd)) = opt_val.coerce_to_object(&mut activation)
        {
            let style = avm1_object_at_path(&mut activation, "as.UI.Component.PullDown.Pulldown")
                .and_then(|o| {
                    let k = AvmString::new_utf8(activation.gc(), "PULLDOWN_STYLE_TOPBAR");
                    o.get(k, &mut activation).ok()
                })
                .unwrap_or(Avm1Value::Number(0.0));
            // Allocate a unique category ID (preserving 99 for `m_pulldownDebug`
            // when available, and incrementing past any occupied IDs).
            if let Some(by_cat) = by_cat_opt {
                while by_cat
                    .get(
                        AvmString::new_utf8(activation.gc(), next_custom_cat_id.to_string()),
                        &mut activation,
                    )
                    .ok()
                    .and_then(|v| v.coerce_to_object(&mut activation).ok().flatten())
                    .is_some()
                {
                    next_custom_cat_id += 1;
                }
            }
            let assigned_id = next_custom_cat_id;
            next_custom_cat_id += 1;
            let cat_type = Avm1Value::Number(f64::from(assigned_id));
            if let Ok(custom_val) = pd_cls.construct(&mut activation, &[style, cat_type, mb_val])
                && let Ok(Some(custom_pd)) = custom_val.coerce_to_object(&mut activation)
            {
                let roll_over_k = AvmString::new_utf8(activation.gc(), "m_onRollOverCallback");
                let roll_out_k = AvmString::new_utf8(activation.gc(), "m_onRollOutCallback");
                if let Ok(cb) = mb.get(
                    AvmString::new_utf8(activation.gc(), "onPulldownHoverCallback"),
                    &mut activation,
                ) {
                    let _ = custom_pd.set(roll_over_k, cb, &mut activation);
                }
                if let Ok(cb) = mb.get(
                    AvmString::new_utf8(activation.gc(), "onPulldownHoverOutCallback"),
                    &mut activation,
                ) {
                    let _ = custom_pd.set(roll_out_k, cb, &mut activation);
                }
                for prop in [
                    "m_pulldownWindowXOffset",
                    "m_pulldownWindowYOffset",
                    "m_optionVerticalOffset",
                ] {
                    let k = AvmString::new_utf8(activation.gc(), prop);
                    if let Ok(v) = opt_pd.get(k, &mut activation) {
                        let _ = custom_pd.set(k, v, &mut activation);
                    }
                }
                if let Ok(w) = opt_pd.get(
                    AvmString::new_utf8(activation.gc(), "m_width"),
                    &mut activation,
                ) {
                    let set_w = AvmString::new_utf8(activation.gc(), "setWidth");
                    let _ = custom_pd.call_method(
                        set_w,
                        &[w],
                        &mut activation,
                        crate::avm1::ExecutionReason::Special,
                    );
                }
                if let Ok(bg_w) = opt_pd.get(
                    AvmString::new_utf8(activation.gc(), "m_bgWidth"),
                    &mut activation,
                ) {
                    let set_bg_w = AvmString::new_utf8(activation.gc(), "setBackgroundWidth");
                    let _ = custom_pd.call_method(
                        set_bg_w,
                        &[bg_w],
                        &mut activation,
                        crate::avm1::ExecutionReason::Special,
                    );
                }
                let title_font = opt_pd
                    .get(
                        AvmString::new_utf8(activation.gc(), "m_pulldownTitleFont"),
                        &mut activation,
                    )
                    .unwrap_or(Avm1Value::Undefined);
                let title_text = if cat.field == "m_pulldownDebug" {
                    "DEBUG".to_string()
                } else {
                    cat.field
                        .strip_prefix("m_pulldownCustom")
                        .unwrap_or(&cat.field)
                        .trim_start_matches('_')
                        .to_ascii_uppercase()
                };
                let title_str = AvmString::new_utf8(activation.gc(), title_text);
                let set_title = AvmString::new_utf8(activation.gc(), "setPulldownTitle");
                let _ = custom_pd.call_method(
                    set_title,
                    &[Avm1Value::String(title_str), title_font],
                    &mut activation,
                    crate::avm1::ExecutionReason::Special,
                );
                // Duplicate `mc_optionPulldown` on `mb.m_movieClip` so the new
                // tab gets a real MovieClip with an icon and hover hotspot.
                if let Ok(mb_mc_val) = mb.get(
                    AvmString::new_utf8(activation.gc(), "m_movieClip"),
                    &mut activation,
                ) && let Ok(Some(mb_mc)) = mb_mc_val.coerce_to_object(&mut activation)
                    && let Ok(opt_mc_val) = mb_mc.get(
                        AvmString::new_utf8(activation.gc(), "mc_optionPulldown"),
                        &mut activation,
                    )
                    && let Ok(Some(opt_mc)) = opt_mc_val.coerce_to_object(&mut activation)
                {
                    let depth = mb_mc
                        .call_method(
                            AvmString::new_utf8(activation.gc(), "getNextHighestDepth"),
                            &[],
                            &mut activation,
                            crate::avm1::ExecutionReason::Special,
                        )
                        .unwrap_or(Avm1Value::Number(100.0));
                    let dup_clip_name = if cat.field == "m_pulldownDebug" {
                        "mc_debugPulldown".to_string()
                    } else {
                        format!("mc_{}", cat.field)
                    };
                    let dup_name = AvmString::new_utf8(activation.gc(), dup_clip_name);
                    let dup_val = opt_mc
                        .call_method(
                            AvmString::new_utf8(activation.gc(), "duplicateMovieClip"),
                            &[Avm1Value::String(dup_name), depth],
                            &mut activation,
                            crate::avm1::ExecutionReason::Special,
                        )
                        .ok()
                        .filter(|v| v.as_object(&mut activation).is_some())
                        .or_else(|| mb_mc.get(dup_name, &mut activation).ok());
                    if let Some(mc_val) = dup_val {
                        let _ = custom_pd.call_method(
                            AvmString::new_utf8(activation.gc(), "initializeUsingMovieClip"),
                            &[mc_val, Avm1Value::Bool(true)],
                            &mut activation,
                            crate::avm1::ExecutionReason::Special,
                        );
                    }
                }
                let awake_k = AvmString::new_utf8(activation.gc(), "awake");
                let _ = custom_pd.call_method(
                    awake_k,
                    &[],
                    &mut activation,
                    crate::avm1::ExecutionReason::Special,
                );
                if let Some(by_cat) = by_cat_opt {
                    let id_k = AvmString::new_utf8(activation.gc(), assigned_id.to_string());
                    let _ = by_cat.set(id_k, custom_val, &mut activation);
                }
                let _ = mb.set(cat_k, custom_val, &mut activation);
            }
        }
    }
    let hide_k = AvmString::new_utf8(activation.gc(), "hidePulldown");
    let cleanup_k = AvmString::new_utf8(activation.gc(), "cleanupPulldownOptions");
    let set_vis_k = AvmString::new_utf8(activation.gc(), "setVisible");
    let on_change_k = AvmString::new_utf8(activation.gc(), "onChange");
    let opts_k = AvmString::new_utf8(activation.gc(), "m_pulldownOptions");
    let add_opt_k = AvmString::new_utf8(activation.gc(), "addUniquePulldownOption");
    let item_id_k = AvmString::new_utf8(activation.gc(), "__openhero_item_id");

    for cat in categories {
        let f_key = AvmString::new_utf8(activation.gc(), &cat.field);
        let Ok(pd_val) = mb.get(f_key, &mut activation) else {
            continue;
        };
        let Some(pd) = pd_val.coerce_to_object(&mut activation).ok().flatten() else {
            continue;
        };
        let _ = pd.call_method(
            hide_k,
            &[],
            &mut activation,
            crate::avm1::ExecutionReason::Special,
        );
        let _ = pd.call_method(
            cleanup_k,
            &[],
            &mut activation,
            crate::avm1::ExecutionReason::Special,
        );
        let _ = pd.call_method(
            set_vis_k,
            &[Avm1Value::Bool(cat.enabled)],
            &mut activation,
            crate::avm1::ExecutionReason::Special,
        );
        let _ = pd.set(
            on_change_k,
            Avm1Value::Object(on_change_fn),
            &mut activation,
        );

        let empty_arr: Avm1Object<'_> =
            Avm1ArrayBuilder::new(&mut activation).with(Vec::new()).into();
        let mark_k = AvmString::new_utf8(activation.gc(), MENUBAR_LIST_MARK);
        let _ = empty_arr.set(mark_k, Avm1Value::Bool(true), &mut activation);
        let _ = pd.set(opts_k, Avm1Value::Object(empty_arr), &mut activation);

        if !cat.enabled {
            continue;
        }
        active_pds.push(pd_val);

        for entry in &cat.entries {
            let opt_val = if !entry.is_custom {
                let mut found_opt = None;
                if let (Some(cn), Some(c_obj)) = (&entry.const_name, consts) {
                    let c_key = AvmString::new_utf8(activation.gc(), cn);
                    if let Ok(t_val) = c_obj.get(c_key, &mut activation)
                        && let Ok(t_str) = t_val.coerce_to_string(&mut activation)
                        && let Ok(found) = snap_obj.get(t_str, &mut activation)
                        && matches!(found, Avm1Value::Object(_))
                    {
                        found_opt = Some(found);
                    }
                }
                found_opt
            } else if let Some(cls) = opt_cls {
                let frame_name = match entry.id.as_str() {
                    "openhero_creator" => "character",
                    "openhero_test_area" => "mapWorld",
                    _ => "settings",
                };
                let frame_k = AvmString::new_utf8(activation.gc(), frame_name);
                let label_k = AvmString::new_utf8(activation.gc(), &entry.label);
                let id_k = AvmString::new_utf8(activation.gc(), &entry.id);
                let tip_k = AvmString::new_utf8(activation.gc(), "");
                cls.construct(
                    &mut activation,
                    &[
                        Avm1Value::String(frame_k),
                        Avm1Value::String(label_k),
                        Avm1Value::String(id_k),
                        style_menu,
                        Avm1Value::String(tip_k),
                    ],
                )
                .ok()
            } else {
                None
            };
            if let Some(val) = opt_val {
                if let Some(opt_obj) = val.as_object(&mut activation) {
                    let id_str = AvmString::new_utf8(activation.gc(), &entry.id);
                    let _ = opt_obj.set(item_id_k, Avm1Value::String(id_str), &mut activation);
                }
                let _ = pd.call_method(
                    add_opt_k,
                    &[val],
                    &mut activation,
                    crate::avm1::ExecutionReason::Special,
                );
            }
        }
        // Do not call `setupPulldownOptions()` here: all pulldowns share one
        // `PulldownWindowWithTitle` container, so calling `setupPulldownOptions`
        // for every category would make every category's options visible on top
        // of each other. `displayPulldown()` calls `setupPulldownOptions()`
        // lazily for whichever single tab the player hovers.
    }

    let active_count = active_pds.len();
    let pds_arr = Avm1ArrayBuilder::new(&mut activation).with(active_pds);
    let pds_k = AvmString::new_utf8(activation.gc(), "m_pulldowns");
    let _ = mb.set(pds_k, Avm1Value::Object(pds_arr.into()), &mut activation);
    // `as.Menubar.doLayout` shifts every button up by -5 px whenever
    // `m_buttonsPerRow == m_pulldowns.length + 1`, and wraps onto a second row
    // if `m_pulldowns.length > m_buttonsPerRow`. Keep horizontal bars sized to
    // the active count (never 1 and never `active_count + 1`).
    let bpr_k = AvmString::new_utf8(activation.gc(), "m_buttonsPerRow");
    let cur_bpr = mb
        .get(bpr_k, &mut activation)
        .ok()
        .and_then(|v| v.coerce_to_f64(&mut activation).ok())
        .unwrap_or(6.0);
    if (cur_bpr - 1.0).abs() > 0.01 {
        let cols = if active_count <= 1 {
            3.0
        } else {
            active_count as f64
        };
        let _ = mb.set(bpr_k, Avm1Value::Number(cols), &mut activation);
    }
    let layout_k = AvmString::new_utf8(activation.gc(), "doLayout");
    let _ = mb.call_method(
        layout_k,
        &[],
        &mut activation,
        crate::avm1::ExecutionReason::Special,
    );
    true
}

/// Enable or disable SWTOR's movable secondary windows via
/// `LayoutManager.getLayoutManager().setWindowsMovable(movable)`.
pub fn set_avm1_windows_movable(context: &mut UpdateContext<'_>, movable: bool) {
    let Some(base_clip) = context.stage.root_clip() else {
        return;
    };
    let mut activation = Avm1Activation::from_nothing(
        context,
        Avm1ActivationIdentifier::root("[SetWindowsMovable]"),
        base_clip,
    );
    if let Some(cls) =
        avm1_object_at_path(&mut activation, "as.UI.Window.LayoutManager.LayoutManager")
    {
        let get_k = AvmString::new_utf8(activation.gc(), "getLayoutManager");
        if let Ok(lm_val) = cls.call_method(
            get_k,
            &[],
            &mut activation,
            crate::avm1::ExecutionReason::Special,
        ) && let Some(lm) = lm_val.as_object(&mut activation)
        {
            let set_k = AvmString::new_utf8(activation.gc(), "setWindowsMovable");
            let _ = lm.call_method(
                set_k,
                &[Avm1Value::Bool(movable)],
                &mut activation,
                crate::avm1::ExecutionReason::Special,
            );
        }
    }
}

/// Hide empty party member and party target frames when the player is solo.
pub fn hide_avm1_empty_party_frames(context: &mut UpdateContext<'_>) {
    use crate::display_object::{TDisplayObject, TDisplayObjectContainer};
    let Some(base_clip) = context.stage.root_clip() else {
        return;
    };
    // First ask CharacterDataManager cleanly.
    {
        let mut activation = Avm1Activation::from_nothing(
            context,
            Avm1ActivationIdentifier::root("[HideEmptyParty]"),
            base_clip,
        );
        if let Some(cls) =
            avm1_object_at_path(&mut activation, "as.UI.Managers.CharacterDataManager")
        {
            let get_k = AvmString::new_utf8(activation.gc(), "getCharacterDataManager");
            if let Ok(cdm_val) = cls.call_method(
                get_k,
                &[],
                &mut activation,
                crate::avm1::ExecutionReason::Special,
            ) && let Some(cdm) = cdm_val.as_object(&mut activation)
            {
                let vis_k = AvmString::new_utf8(activation.gc(), "setPartyVisible");
                let _ = cdm.call_method(
                    vis_k,
                    &[Avm1Value::Bool(false)],
                    &mut activation,
                    crate::avm1::ExecutionReason::Special,
                );
                let comp_k = AvmString::new_utf8(activation.gc(), "setPartyComposition");
                let empty_arr = Avm1ArrayBuilder::new(&mut activation).with(Vec::new());
                let _ = cdm.call_method(
                    comp_k,
                    &[Avm1Value::Number(0.0), Avm1Value::Object(empty_arr.into())],
                    &mut activation,
                    crate::avm1::ExecutionReason::Special,
                );
            }
        }
    }
    // Also hide any stray top-level PartyMember* / PartyTarget* clips directly
    // on `_level0` that were spawned before party data arrived.
    if let Some(c) = base_clip.as_container() {
        for ch in c.iter_render_list() {
            if let Some(name) = ch.name() {
                let s = name.to_utf8_lossy();
                if s.starts_with("PartyMember") || s.starts_with("PartyTarget") {
                    ch.set_visible(context, false);
                }
            }
        }
    }
}

/// Read `name` on the object at `path`. A movie clip reference comes back as
/// its target path, which is how AVM1 finds the clip again.
pub fn get_avm1_path(context: &mut UpdateContext<'_>, path: &str, name: &str) -> Option<String> {
    let base_clip = context.stage.root_clip()?;
    let mut activation = Avm1Activation::from_nothing(
        context,
        Avm1ActivationIdentifier::root("[HostGetVariable]"),
        base_clip,
    );
    let object = avm1_object_at_path(&mut activation, path)?;
    let key = AvmString::new_utf8(activation.gc(), name);
    let value = object.get(key, &mut activation).ok()?;
    Some(match value {
        Avm1Value::MovieClip(_) => format!(
            "movieclip ref -> {}",
            value
                .as_object(&mut activation)
                .map(|o| format!(
                    "resolves ({:?})",
                    o.as_display_object().map(|d| d.path().to_string())
                ))
                .unwrap_or_else(|| "DANGLING".into())
        ),
        other => format!("{other:?}"),
    })
}

/// A picture the host hands a movie: `width` by `height` pixels of RGBA8,
/// row by row from the top, with alpha not premultiplied. Uses `Arc<[u8]>` for
/// zero-copy sharing (AS-03). (OpenHero patch.)
#[derive(Clone)]
pub struct HostImage {
    pub width: u32,
    pub height: u32,
    pub rgba: std::sync::Arc<[u8]>,
}

/// Per-Player text translator hook type (FA-14).
pub type TextTranslator = std::sync::Arc<dyn Fn(&str) -> Option<String> + Send + Sync>;

/// Per-Player `img://` image provider hook type (FA-14 / AS-03).
pub type ImageProvider = std::sync::Arc<dyn Fn(&str) -> Option<HostImage> + Send + Sync>;

/// Process-wide fallback image source (kept for backwards compatibility; prefer
/// `PlayerBuilder::with_image_provider` / `Player::set_image_provider`).
pub static IMAGE_PROVIDER: std::sync::OnceLock<
    Box<dyn Fn(&str) -> Option<HostImage> + Send + Sync>,
> = std::sync::OnceLock::new();

fn validate_host_image(image: HostImage) -> Option<HostImage> {
    if image.width > 0
        && image.height > 0
        && image.rgba.len() == (image.width as usize).saturating_mul(image.height as usize).saturating_mul(4)
    {
        Some(image)
    } else {
        None
    }
}

/// Ask the installed image source for `name`, when one is installed and
/// the name is an `img://` address.
pub fn host_image(name: &str) -> Option<HostImage> {
    if !name.starts_with("img://") {
        return None;
    }
    let provider = IMAGE_PROVIDER.get()?;
    provider(name).and_then(validate_host_image)
}

/// Ask the per-Player image provider first, falling back to `IMAGE_PROVIDER` (FA-14 / AS-03).
pub fn host_image_with(context: &UpdateContext<'_>, name: &str) -> Option<HostImage> {
    if !name.starts_with("img://") {
        return None;
    }
    if let Some(provider) = context.external_interface.image_provider() {
        return provider(name).and_then(validate_host_image);
    }
    host_image(name)
}

/// Process-wide fallback text translator (kept for backwards compatibility; prefer
/// `PlayerBuilder::with_text_translator` / `Player::set_text_translator`).
pub static TEXT_TRANSLATOR: std::sync::OnceLock<Box<dyn Fn(&str) -> Option<String> + Send + Sync>> =
    std::sync::OnceLock::new();

/// Run the installed global translator over `text`, when one is installed.
pub fn translate_text(text: &crate::string::WStr) -> Option<crate::string::WString> {
    let translator = TEXT_TRANSLATOR.get()?;
    let utf8 = text.to_utf8_lossy();
    translator(&utf8).map(|t| crate::string::WString::from_utf8(&t))
}

/// Run the per-Player text translator first, falling back to `TEXT_TRANSLATOR` (FA-14).
pub fn translate_text_with(
    context: &UpdateContext<'_>,
    text: &crate::string::WStr,
) -> Option<crate::string::WString> {
    if let Some(translator) = context.external_interface.text_translator() {
        let utf8 = text.to_utf8_lossy();
        return translator(&utf8).map(|t| crate::string::WString::from_utf8(&t));
    }
    translate_text(text)
}

/// Wire a non-`_newWindows` panel window's drag handle (`m_dragAreaMC`) and
/// close button (`btnClose` / `closeWindow`) without mutating anchors on clips
/// tagged with `__ohCustomWindow == true` (FA-32).
pub fn register_panel_window(context: &mut UpdateContext<'_>, window_path: &str) -> bool {
    let Some(base_clip) = context.stage.root_clip() else {
        return false;
    };
    let mut activation = Avm1Activation::from_nothing(
        context,
        Avm1ActivationIdentifier::root("[RegisterPanelWindow]"),
        base_clip,
    );
    let Some(w) = avm1_object_at_path(&mut activation, window_path) else {
        return false;
    };
    let win_key = AvmString::new_utf8(activation.gc(), "window");
    let content_key = AvmString::new_utf8(activation.gc(), "content");
    let hit_key = AvmString::new_utf8(activation.gc(), "hit");
    let btn_close_key = AvmString::new_utf8(activation.gc(), "btnClose");
    let drag_area_key = AvmString::new_utf8(activation.gc(), "m_dragAreaMC");
    let update_drag_key = AvmString::new_utf8(activation.gc(), "updateDrag");
    let add_ev_key = AvmString::new_utf8(activation.gc(), "addEventListener");
    let click_val = Avm1Value::String(AvmString::new_utf8(activation.gc(), "click"));
    let on_click_close_val =
        Avm1Value::String(AvmString::new_utf8(activation.gc(), "onClickBtnClose"));
    let close_win_val = Avm1Value::String(AvmString::new_utf8(activation.gc(), "closeWindow"));
    let on_close_rel_val = Avm1Value::String(AvmString::new_utf8(
        activation.gc(),
        "onCloseButtonReleased",
    ));
    let win = w
        .get(win_key, &mut activation)
        .ok()
        .and_then(|v| v.as_object(&mut activation))
        .unwrap_or(w);
    let content = win
        .get(content_key, &mut activation)
        .ok()
        .and_then(|v| v.as_object(&mut activation))
        .unwrap_or(win);

    if let Ok(hit_val) = content.get(hit_key, &mut activation)
        && hit_val.as_object(&mut activation).is_some()
    {
        let _ = w.set(drag_area_key, hit_val, &mut activation);
        let _ = w.call_method(
            update_drag_key,
            &[],
            &mut activation,
            crate::avm1::ExecutionReason::Special,
        );
    }
    if let Ok(btn_val) = content.get(btn_close_key, &mut activation)
        && let Some(btn_obj) = btn_val.as_object(&mut activation)
    {
        let _ = win.set(btn_close_key, btn_val, &mut activation);
        let _ = btn_obj.call_method(
            add_ev_key,
            &[click_val, Avm1Value::Object(win), on_click_close_val],
            &mut activation,
            crate::avm1::ExecutionReason::Special,
        );
    }
    let _ = win.call_method(
        add_ev_key,
        &[close_win_val, Avm1Value::Object(w), on_close_rel_val],
        &mut activation,
        crate::avm1::ExecutionReason::Special,
    );
    true
}

fn contains_ascii_ci(haystack: &str, needle: &str) -> bool {
    let n = needle.as_bytes();
    if n.is_empty() {
        return true;
    }
    haystack
        .as_bytes()
        .windows(n.len())
        .any(|w| w.eq_ignore_ascii_case(n))
}

/// Returns whether `dobj` appears to be a `Button` or `SWTORButtonBar` tab header
/// text field so `fix_stretched_edit_texts` leaves unrelated labels untouched (FA-43).
fn is_button_or_tab_header<'gc>(dobj: crate::display_object::DisplayObject<'gc>) -> bool {
    if let Some(name) = dobj.name() {
        let s = name.to_utf8_lossy();
        if s.eq_ignore_ascii_case("textfield")
            || contains_ascii_ci(&s, "tab")
            || contains_ascii_ci(&s, "btn")
        {
            return true;
        }
    }
    let mut cur = dobj.parent();
    for _ in 0..4 {
        let Some(p) = cur else {
            break;
        };
        if let Some(name) = p.name() {
            let s = name.to_utf8_lossy();
            if contains_ascii_ci(&s, "btn")
                || contains_ascii_ci(&s, "button")
                || contains_ascii_ci(&s, "tab")
                || contains_ascii_ci(&s, "bar")
                || contains_ascii_ci(&s, "panelgroup")
                || contains_ascii_ci(&s, "header")
            {
                return true;
            }
        }
        cur = p.parent();
    }
    false
}

/// Counter-scale any visible `EditText` whose parent button or tab clip has
/// been stretched non-uniformly along X (common in Scaleform `Button` /
/// `SWTORButtonBar` tab headers when a frame change replaces `textField` or
/// `Constraints.update` lags behind `_width` changes). Preserves the exact
/// on-screen text box width while restoring a 1:1 glyph aspect ratio.
/// Skips clips under `__ohCustomWindow == true`, tags already-fixed `EditText`s,
/// restricts repairs to `Button`/`SWTORButtonBar` tab headers, and iterates
/// `iter_render_list()` directly without collecting (FA-43 / AV-02).
pub fn fix_stretched_edit_texts<'gc>(context: &mut UpdateContext<'gc>) {
    use crate::display_object::TDisplayObjectContainer as _;
    let Some(base_clip) = context.stage.root_clip() else {
        return;
    };
    let mut activation = Avm1Activation::from_nothing(
        context,
        Avm1ActivationIdentifier::root("[FixStretchedEditTexts]"),
        base_clip,
    );
    let custom_win_key = AvmString::new_utf8(activation.gc(), "__ohCustomWindow");

    fn walk<'gc>(
        dobj: crate::display_object::DisplayObject<'gc>,
        activation: &mut Avm1Activation<'_, 'gc>,
        custom_win_key: AvmString<'gc>,
    ) {
        if !dobj.visible() {
            return;
        }
        // FA-43: skip entire subtrees rooted at `__ohCustomWindow == true`.
        if let Some(obj) = dobj.object1()
            && matches!(
                obj.get_local_stored(custom_win_key, activation),
                Some(Avm1Value::Bool(true))
            )
        {
            return;
        }
        if let Some(et) = dobj.as_edit_text() {
            if et.stretched_fix_applied() {
                return;
            }
            let m = dobj.local_to_global_matrix();
            if m.b.abs() < 0.01 && m.c.abs() < 0.01 && m.a > 0.02 && m.d > 0.02 {
                let ratio = f64::from(m.a) / f64::from(m.d);
                let is_stretched = (ratio - 1.0).abs() > 0.02 && (0.08..=12.0).contains(&ratio);
                if !is_stretched && et.text_fit_checked() {
                    return;
                }
                if !is_button_or_tab_header(dobj) {
                    if !is_stretched {
                        et.set_text_fit_checked(true);
                    }
                    return;
                }
                let align = et.new_text_format().align;
                let bounds = et.self_bounds(crate::display_object::BoundsMode::Script);
                let local_w = bounds.width().to_pixels();
                let x_min = bounds.x_min.to_pixels();
                if is_stretched {
                    let old_scale_x = dobj.scale_x().unit();
                    if old_scale_x > 0.01 && local_w > 1.0 {
                        let new_scale_x = old_scale_x / ratio;
                        dobj.set_scale_x(crate::types::Percent::from_unit(new_scale_x));
                        let pad = 8.0;
                        // The glyphs keep their own width at 1:1, so the box
                        // must still hold the whole line: a box sized to the
                        // text under the old squeeze (SWTOR's tab labels,
                        // `_width = textWidth + 5`) would cut its last
                        // letters. (OpenHero patch.)
                        let (measured_w, _) = et.measure_text(activation.context);
                        let needed = if et.is_multiline() || et.is_word_wrap() {
                            0.0
                        } else {
                            measured_w.to_pixels() + 5.0
                        };
                        let new_w = (local_w * ratio + pad).max(needed);
                        let extra = new_w - local_w * ratio;
                        let old_x = dobj.x().to_pixels();
                        let x_shift = if x_min.abs() > 1.0 {
                            x_min * old_scale_x * (1.0 - 1.0 / ratio)
                        } else {
                            0.0
                        };
                        let align_shift = match align {
                            Some(swf::TextAlign::Center) => -(extra * 0.5) * new_scale_x,
                            Some(swf::TextAlign::Right) => -extra * new_scale_x,
                            _ => 0.0,
                        };
                        dobj.set_x(swf::Twips::from_pixels(old_x + x_shift + align_shift));
                        et.set_width(activation.context, new_w);
                        et.set_stretched_fix_applied(true);
                        et.set_text_fit_checked(true);
                    }
                } else {
                    et.set_text_fit_checked(true);
                    if !et.is_editable()
                        && !et.is_multiline()
                        && !et.is_word_wrap()
                        && local_w > 10.0
                        && et.text_length() >= 6
                    {
                        let (measured_w, _) = et.measure_text(activation.context);
                        let text_w = measured_w.to_pixels();
                        if text_w > local_w + 1.0 && text_w <= local_w + 64.0 {
                            let grow = (text_w - local_w) + 6.0;
                            let old_x = dobj.x().to_pixels();
                            let scale_x = dobj.scale_x().unit();
                            let align_shift = match align {
                                Some(swf::TextAlign::Center) => -(grow * 0.5) * scale_x,
                                Some(swf::TextAlign::Right) => -grow * scale_x,
                                _ => 0.0,
                            };
                            if align_shift.abs() > 0.01 {
                                dobj.set_x(swf::Twips::from_pixels(old_x + align_shift));
                            }
                            et.set_width(activation.context, local_w + grow);
                            et.set_stretched_fix_applied(true);
                        }
                    }
                }
            }
            return;
        }
        if let Some(container) = dobj.as_container() {
            // AV-02: iterate `iter_render_list()` directly without allocating a `Vec`.
            for child in container.iter_render_list() {
                walk(child, activation, custom_win_key);
            }
        }
    }
    let root: crate::display_object::DisplayObject<'gc> = activation.context.stage.into();
    walk(root, &mut activation, custom_win_key);
}

fn call_openhero_game_options_button<'gc>(
    activation: &mut Avm1Activation<'_, 'gc>,
    id: &str,
) -> Avm1Value<'gc> {
    if let Some(ext) = avm1_object_at_path(activation, "flash.external.ExternalInterface") {
        let call_k = AvmString::new_utf8(activation.gc(), "call");
        if id == "save" || id == "load" {
            let cmd_k = AvmString::new_utf8(activation.gc(), "cmdOpenHeroSaveMenu");
            let mode_k = AvmString::new_utf8(activation.gc(), id);
            let _ = ext.call_method(
                call_k,
                &[Avm1Value::String(cmd_k), Avm1Value::String(mode_k)],
                activation,
                crate::avm1::ExecutionReason::Special,
            );
        } else {
            let cmd_k = AvmString::new_utf8(activation.gc(), "cmdOpenHeroCustomEvent");
            let menu_k = AvmString::new_utf8(activation.gc(), "game_options");
            let widget_k = AvmString::new_utf8(activation.gc(), id);
            let kind_k = AvmString::new_utf8(activation.gc(), "click");
            let _ = ext.call_method(
                call_k,
                &[
                    Avm1Value::String(cmd_k),
                    Avm1Value::String(menu_k),
                    Avm1Value::String(widget_k),
                    Avm1Value::String(kind_k),
                    Avm1Value::Null,
                ],
                activation,
                crate::avm1::ExecutionReason::Special,
            );
        }
    }
    Avm1Value::Undefined
}

fn game_options_button_on_release<'gc>(
    activation: &mut Avm1Activation<'_, 'gc>,
    this: Avm1Object<'gc>,
    _args: &[Avm1Value<'gc>],
) -> Result<Avm1Value<'gc>, Avm1Error<'gc>> {
    let id_k = AvmString::new_utf8(activation.gc(), "__ohBtnId");
    let id = this
        .get(id_k, activation)
        .ok()
        .and_then(|v| v.coerce_to_string(activation).ok())
        .map(|s| s.to_utf8_lossy().into_owned())
        .unwrap_or_default();
    Ok(call_openhero_game_options_button(activation, &id))
}

fn game_options_save_on_release<'gc>(
    activation: &mut Avm1Activation<'_, 'gc>,
    _this: Avm1Object<'gc>,
    _args: &[Avm1Value<'gc>],
) -> Result<Avm1Value<'gc>, Avm1Error<'gc>> {
    Ok(call_openhero_game_options_button(activation, "save"))
}

fn game_options_load_on_release<'gc>(
    activation: &mut Avm1Activation<'_, 'gc>,
    _this: Avm1Object<'gc>,
    _args: &[Avm1Value<'gc>],
) -> Result<Avm1Value<'gc>, Avm1Error<'gc>> {
    Ok(call_openhero_game_options_button(activation, "load"))
}

/// Injects `SAVE GAME` and `LOAD GAME` buttons into SWTOR's Escape (`GameOptions`) menu.
/// Kept as a thin wrapper around [`inject_game_options_buttons`] for backward compatibility.
pub fn inject_game_options_save_buttons(context: &mut UpdateContext<'_>) -> bool {
    inject_game_options_buttons(
        context,
        &[
            ("save".to_string(), "SAVE GAME".to_string()),
            ("load".to_string(), "LOAD GAME".to_string()),
        ],
    )
}

/// Injects a dynamic list of `(id, label)` buttons into SWTOR's Escape
/// (`GameOptions`) menu, hides `CANCEL` and resizes the window background and
/// layout to fit (`FA-33` / `AV-01`). The corner X and the Escape key close
/// the window the way Cancel did.
pub fn inject_game_options_buttons(
    context: &mut UpdateContext<'_>,
    buttons: &[(String, String)],
) -> bool {
    let all_buttons = buttons;
    // `logout` is the movie's own button: it gets the label and no copy.
    let logout_label = all_buttons
        .iter()
        .find(|(id, _)| id == "logout")
        .map(|(_, label)| label.as_str());
    let own: Vec<(String, String)> = all_buttons
        .iter()
        .filter(|(id, _)| id != "logout")
        .cloned()
        .collect();
    let buttons = own.as_slice();
    let Some(base_clip) = context.stage.root_clip() else {
        return false;
    };
    let mut activation = Avm1Activation::from_nothing(
        context,
        Avm1ActivationIdentifier::root("[InjectGameOptionsButtons]"),
        base_clip,
    );
    let Some(go_cls) =
        avm1_object_at_path(&mut activation, "as.UI.Window.GameOptionsWindow.GameOptions")
    else {
        return false;
    };
    let Ok(go_val) = go_cls.get(
        AvmString::new_utf8(activation.gc(), "m_gameOptions"),
        &mut activation,
    ) else {
        return false;
    };
    let Some(go) = go_val.coerce_to_object(&mut activation).ok().flatten() else {
        return false;
    };
    let loaded_k = AvmString::new_utf8(activation.gc(), "m_loaded");
    if !go
        .get(loaded_k, &mut activation)
        .is_ok_and(|v| v.as_bool(activation.swf_version()))
    {
        return false;
    }
    let Ok(mc_val) = go.get(
        AvmString::new_utf8(activation.gc(), "m_movieClip"),
        &mut activation,
    ) else {
        return false;
    };
    let Some(mc) = mc_val.coerce_to_object(&mut activation).ok().flatten() else {
        return false;
    };
    let injected_k = AvmString::new_utf8(activation.gc(), "__openhero_btns_sig");
    let sig: String = all_buttons
        .iter()
        .map(|(id, label)| format!("{id}:{label}"))
        .collect::<Vec<_>>()
        .join("|");
    let already_injected = mc
        .get(injected_k, &mut activation)
        .ok()
        .and_then(|v| v.coerce_to_string(&mut activation).ok())
        .is_some_and(|s| s.to_utf8_lossy() == sig);

    let Ok(cancel_mc_val) = mc.get(
        AvmString::new_utf8(activation.gc(), "mc_cancelBtn"),
        &mut activation,
    ) else {
        return false;
    };
    let Some(cancel_mc) = cancel_mc_val
        .coerce_to_object(&mut activation)
        .ok()
        .flatten()
    else {
        return false;
    };
    // The movie lays its own buttons out again when it loads, with Quit Game
    // near the top: below the first added button means this order still
    // stands.
    if let Some((first, _)) = buttons.first()
        && already_injected
    {
        let mut clip_y = |clip: &str| {
            mc.get(AvmString::new_utf8(activation.gc(), clip), &mut activation)
                .ok()
                .and_then(|v| v.coerce_to_object(&mut activation).ok().flatten())
                .and_then(|o| {
                    o.get(AvmString::new_utf8(activation.gc(), "_y"), &mut activation)
                        .ok()
                })
                .and_then(|v| v.coerce_to_f64(&mut activation).ok())
                .filter(|n| n.is_finite())
        };
        if let Some(quit) = clip_y("mc_quitBtn")
            && let Some(added) = clip_y(&format!("mc_oh_{first}Btn"))
            && quit > added
        {
            return false;
        }
    }

    // Remove/hide any previously injected `mc_oh_*Btn` clips that are no longer
    // in `buttons`.
    let prev_ids_k = AvmString::new_utf8(activation.gc(), "__openhero_btn_ids");
    let prev_ids_str = mc
        .get(prev_ids_k, &mut activation)
        .ok()
        .and_then(|v| v.coerce_to_string(&mut activation).ok())
        .map(|s| s.to_utf8_lossy().into_owned())
        .filter(|s| !s.is_empty())
        .or_else(|| {
            mc.get(injected_k, &mut activation)
                .ok()
                .and_then(|v| v.coerce_to_string(&mut activation).ok())
                .map(|s| {
                    s.to_utf8_lossy()
                        .split('|')
                        .filter_map(|entry| entry.split_once(':').map(|(id, _)| id))
                        .collect::<Vec<_>>()
                        .join("|")
                })
        })
        .unwrap_or_default();
    if !prev_ids_str.is_empty() {
        for old_id in prev_ids_str.split('|').filter(|s| !s.is_empty()) {
            if buttons.iter().any(|(id, _)| id == old_id) {
                continue;
            }
            let old_field = format!("m_oh_{old_id}Btn");
            let old_field_k = AvmString::new_utf8(activation.gc(), &old_field);
            if let Ok(old_btn_val) = go.get(old_field_k, &mut activation)
                && let Ok(Some(old_btn)) = old_btn_val.coerce_to_object(&mut activation)
            {
                let _ = old_btn.call_method(
                    AvmString::new_utf8(activation.gc(), "sleep"),
                    &[],
                    &mut activation,
                    crate::avm1::ExecutionReason::Special,
                );
            }
            let _ = go.delete(&mut activation, old_field_k);

            let old_mc_name = format!("mc_oh_{old_id}Btn");
            let old_mc_k = AvmString::new_utf8(activation.gc(), &old_mc_name);
            if let Ok(old_mc_val) = mc.get(old_mc_k, &mut activation)
                && let Some(old_mc) = old_mc_val.as_object(&mut activation)
            {
                let _ = old_mc.set(
                    AvmString::new_utf8(activation.gc(), "_visible"),
                    Avm1Value::Bool(false),
                    &mut activation,
                );
                let _ = old_mc.call_method(
                    AvmString::new_utf8(activation.gc(), "removeMovieClip"),
                    &[],
                    &mut activation,
                    crate::avm1::ExecutionReason::Special,
                );
            }
        }
    }

    if buttons.is_empty() && prev_ids_str.is_empty() {
        return false;
    }

    let Ok(cancel_btn_val) = go.get(
        AvmString::new_utf8(activation.gc(), "m_cancelBtn"),
        &mut activation,
    ) else {
        return false;
    };
    let Some(cancel_btn) = cancel_btn_val
        .coerce_to_object(&mut activation)
        .ok()
        .flatten()
    else {
        return false;
    };
    let Some(btn_cls) = avm1_object_at_path(&mut activation, "as.UI.Component.ButtonWithText")
    else {
        return false;
    };

    let style_blue = btn_cls
        .get(
            AvmString::new_utf8(activation.gc(), "STYLE_BLUE_BUTTON"),
            &mut activation,
        )
        .unwrap_or(Avm1Value::Number(0.0));
    let btn_width = go
        .get(
            AvmString::new_utf8(activation.gc(), "m_btnWidth"),
            &mut activation,
        )
        .ok()
        .and_then(|v| v.coerce_to_f64(&mut activation).ok())
        .filter(|n| n.is_finite())
        .unwrap_or(130.0);
    let side_buffer = go_cls
        .get(
            AvmString::new_utf8(activation.gc(), "SIDE_BUFFER"),
            &mut activation,
        )
        .ok()
        .and_then(|v| v.coerce_to_f64(&mut activation).ok())
        .filter(|n| n.is_finite())
        .unwrap_or(20.0);
    let bottom_buffer = go_cls
        .get(
            AvmString::new_utf8(activation.gc(), "BOTTOM_BUFFER"),
            &mut activation,
        )
        .ok()
        .and_then(|v| v.coerce_to_f64(&mut activation).ok())
        .filter(|n| n.is_finite())
        .unwrap_or(16.0);

    let fn_key = AvmString::new_utf8(activation.gc(), "Function");
    let fn_proto = activation.resolve_prototype([fn_key]);
    let release_fn = crate::avm1::FunctionObject::native(game_options_button_on_release).build(
        activation.strings(),
        fn_proto,
        None,
    );
    let save_fn = crate::avm1::FunctionObject::native(game_options_save_on_release).build(
        activation.strings(),
        fn_proto,
        None,
    );
    let load_fn = crate::avm1::FunctionObject::native(game_options_load_on_release).build(
        activation.strings(),
        fn_proto,
        None,
    );
    let delegate_cls = avm1_object_at_path(&mut activation, "mx.utils.Delegate");
    fn bind_release_fn<'gc>(
        act: &mut Avm1Activation<'_, 'gc>,
        btn: Avm1Object<'gc>,
        id: &str,
        save_fn: Avm1Object<'gc>,
        load_fn: Avm1Object<'gc>,
        release_fn: Avm1Object<'gc>,
        delegate_cls: Option<Avm1Object<'gc>>,
    ) -> Avm1Value<'gc> {
        match id {
            "save" => Avm1Value::Object(save_fn),
            "load" => Avm1Value::Object(load_fn),
            _ => {
                if let Some(d_cls) = delegate_cls
                    && let Ok(bound) = d_cls.call_method(
                        AvmString::new_utf8(act.gc(), "create"),
                        &[Avm1Value::Object(btn), Avm1Value::Object(release_fn)],
                        act,
                        crate::avm1::ExecutionReason::Special,
                    )
                    && bound.as_object(act).is_some()
                {
                    bound
                } else {
                    Avm1Value::Object(release_fn)
                }
            }
        }
    }

    let mut created_btns: Vec<Avm1Object<'_>> = Vec::with_capacity(buttons.len() + 1);
    for (id, label) in buttons {
        let mc_name = format!("mc_oh_{id}Btn");
        let field_name = format!("m_oh_{id}Btn");
        let existing_btn = go
            .get(
                AvmString::new_utf8(activation.gc(), &field_name),
                &mut activation,
            )
            .ok()
            .and_then(|v| v.coerce_to_object(&mut activation).ok().flatten());
        let existing_mc = mc
            .get(
                AvmString::new_utf8(activation.gc(), &mc_name),
                &mut activation,
            )
            .ok()
            .and_then(|v| v.as_object(&mut activation));

        if let Some(btn) = existing_btn
            && let Some(btn_mc) = existing_mc
        {
            let _ = btn_mc.set(
                AvmString::new_utf8(activation.gc(), "_visible"),
                Avm1Value::Bool(true),
                &mut activation,
            );
            let _ = btn_mc.set(
                AvmString::new_utf8(activation.gc(), "__ohBtnId"),
                Avm1Value::String(AvmString::new_utf8(activation.gc(), id)),
                &mut activation,
            );
            let _ = btn.set(
                AvmString::new_utf8(activation.gc(), "__ohBtnId"),
                Avm1Value::String(AvmString::new_utf8(activation.gc(), id)),
                &mut activation,
            );
            let bound_rel = bind_release_fn(
                &mut activation,
                btn,
                id,
                save_fn,
                load_fn,
                release_fn,
                delegate_cls,
            );
            let _ = btn.set(
                AvmString::new_utf8(activation.gc(), "onRelease"),
                bound_rel,
                &mut activation,
            );
            let _ = btn.call_method(
                AvmString::new_utf8(activation.gc(), "setText"),
                &[Avm1Value::String(AvmString::new_utf8(
                    activation.gc(),
                    label,
                ))],
                &mut activation,
                crate::avm1::ExecutionReason::Special,
            );
            let _ = btn.call_method(
                AvmString::new_utf8(activation.gc(), "awake"),
                &[],
                &mut activation,
                crate::avm1::ExecutionReason::Special,
            );
            created_btns.push(btn);
            continue;
        }

        let depth = mc
            .call_method(
                AvmString::new_utf8(activation.gc(), "getNextHighestDepth"),
                &[],
                &mut activation,
                crate::avm1::ExecutionReason::Special,
            )
            .unwrap_or(Avm1Value::Number(100.0));
        let dup_name = AvmString::new_utf8(activation.gc(), &mc_name);
        let dup_val = cancel_mc
            .call_method(
                AvmString::new_utf8(activation.gc(), "duplicateMovieClip"),
                &[Avm1Value::String(dup_name), depth],
                &mut activation,
                crate::avm1::ExecutionReason::Special,
            )
            .ok()
            .filter(|v| v.as_object(&mut activation).is_some())
            .or_else(|| mc.get(dup_name, &mut activation).ok());
        let Some(dup_val) = dup_val.filter(|v| v.as_object(&mut activation).is_some()) else {
            return false;
        };

        let Ok(btn_val) = btn_cls.construct(&mut activation, &[]) else {
            return false;
        };
        let Some(btn) = btn_val.coerce_to_object(&mut activation).ok().flatten() else {
            return false;
        };
        let _ = btn.set(
            AvmString::new_utf8(activation.gc(), "m_context"),
            go_val,
            &mut activation,
        );
        if let Some(dup_mc) = dup_val.as_object(&mut activation) {
            let _ = dup_mc.set(
                AvmString::new_utf8(activation.gc(), "__ohBtnId"),
                Avm1Value::String(AvmString::new_utf8(activation.gc(), id)),
                &mut activation,
            );
        }
        let _ = btn.set(
            AvmString::new_utf8(activation.gc(), "__ohBtnId"),
            Avm1Value::String(AvmString::new_utf8(activation.gc(), id)),
            &mut activation,
        );
        let bound_rel = bind_release_fn(
            &mut activation,
            btn,
            id,
            save_fn,
            load_fn,
            release_fn,
            delegate_cls,
        );
        let _ = btn.set(
            AvmString::new_utf8(activation.gc(), "onRelease"),
            bound_rel,
            &mut activation,
        );
        let _ = btn.call_method(
            AvmString::new_utf8(activation.gc(), "setText"),
            &[Avm1Value::String(AvmString::new_utf8(
                activation.gc(),
                label,
            ))],
            &mut activation,
            crate::avm1::ExecutionReason::Special,
        );
        let _ = btn.call_method(
            AvmString::new_utf8(activation.gc(), "setStyle"),
            &[style_blue],
            &mut activation,
            crate::avm1::ExecutionReason::Special,
        );
        let _ = btn.call_method(
            AvmString::new_utf8(activation.gc(), "setMinimumWidth"),
            &[Avm1Value::Number(btn_width)],
            &mut activation,
            crate::avm1::ExecutionReason::Special,
        );
        let _ = btn.call_method(
            AvmString::new_utf8(activation.gc(), "initializeUsingMovieClip"),
            &[dup_val, Avm1Value::Bool(true)],
            &mut activation,
            crate::avm1::ExecutionReason::Special,
        );
        let _ = btn.call_method(
            AvmString::new_utf8(activation.gc(), "awake"),
            &[],
            &mut activation,
            crate::avm1::ExecutionReason::Special,
        );
        let _ = go.set(
            AvmString::new_utf8(activation.gc(), &field_name),
            btn_val,
            &mut activation,
        );
        created_btns.push(btn);
    }

    fn movie_button<'gc>(
        act: &mut Avm1Activation<'_, 'gc>,
        go: Avm1Object<'gc>,
        field: &str,
    ) -> Option<Avm1Object<'gc>> {
        go.get(AvmString::new_utf8(act.gc(), field), act)
            .ok()
            .and_then(|v| v.coerce_to_object(act).ok().flatten())
    }

    // The menu from top to bottom: what the movie shows only at times, its
    // plain buttons, the added ones, and last the two that leave.
    let mut stack: Vec<Avm1Object<'_>> = Vec::with_capacity(created_btns.len() + 9);
    for field in ["m_exitSkirmishBtn", "m_enableDisableTutorialBtn"] {
        if let Some(btn) = movie_button(&mut activation, go, field)
            && btn
                .get(
                    AvmString::new_utf8(activation.gc(), "visibleFlag"),
                    &mut activation,
                )
                .is_ok_and(|v| v.as_bool(activation.swf_version()))
        {
            stack.push(btn);
        }
    }
    for field in ["m_latestBtn", "m_tutorialBtn", "m_prefBtn", "m_editLayoutBtn"] {
        stack.extend(movie_button(&mut activation, go, field));
    }
    stack.extend(created_btns);
    // Hidden through the component, so it stays hidden when the menu opens
    // again. Its clip is still what the added buttons are copied from.
    let _ = cancel_btn.call_method(
        AvmString::new_utf8(activation.gc(), "setVisible"),
        &[Avm1Value::Bool(false)],
        &mut activation,
        crate::avm1::ExecutionReason::Special,
    );
    let logout_btn = movie_button(&mut activation, go, "m_logoutBtn");
    stack.extend(logout_btn);
    stack.extend(movie_button(&mut activation, go, "m_quitBtn"));

    // A longer label than any of the movie's widens the whole menu.
    let mut btn_width = btn_width;
    if let (Some(btn), Some(label)) = (logout_btn, logout_label) {
        let text = AvmString::new_utf8(activation.gc(), label);
        let _ = btn.call_method(
            AvmString::new_utf8(activation.gc(), "setText"),
            &[Avm1Value::String(text)],
            &mut activation,
            crate::avm1::ExecutionReason::Special,
        );
        let wanted = btn
            .call_method(
                AvmString::new_utf8(activation.gc(), "getWidth"),
                &[],
                &mut activation,
                crate::avm1::ExecutionReason::Special,
            )
            .ok()
            .and_then(|v| v.coerce_to_f64(&mut activation).ok())
            .filter(|n| n.is_finite())
            .unwrap_or(0.0)
            .ceil();
        if wanted > btn_width {
            btn_width = wanted;
            let _ = go.set(
                AvmString::new_utf8(activation.gc(), "m_btnWidth"),
                Avm1Value::Number(wanted),
                &mut activation,
            );
            for btn in &stack {
                let _ = btn.call_method(
                    AvmString::new_utf8(activation.gc(), "setMinimumWidth"),
                    &[Avm1Value::Number(wanted)],
                    &mut activation,
                    crate::avm1::ExecutionReason::Special,
                );
            }
        }
    }

    // `GameOptions.DEFAULT_Y`, the first button's place.
    const FIRST_BUTTON_Y: f64 = 42.0;
    let r2 = btn_width + side_buffer;
    let r4 = (r2 - btn_width) * 0.5;
    let mut y = FIRST_BUTTON_Y;
    for btn in stack {
        let _ = btn.call_method(
            AvmString::new_utf8(activation.gc(), "setXPosition"),
            &[Avm1Value::Number(r4)],
            &mut activation,
            crate::avm1::ExecutionReason::Special,
        );
        let _ = btn.call_method(
            AvmString::new_utf8(activation.gc(), "setYPosition"),
            &[Avm1Value::Number(y)],
            &mut activation,
            crate::avm1::ExecutionReason::Special,
        );
        let h = btn
            .call_method(
                AvmString::new_utf8(activation.gc(), "getHeight"),
                &[],
                &mut activation,
                crate::avm1::ExecutionReason::Special,
            )
            .ok()
            .and_then(|v| v.coerce_to_f64(&mut activation).ok())
            .filter(|n| n.is_finite())
            .unwrap_or(0.0);
        y += h;
    }

    let r5 = bottom_buffer + y;
    if let Ok(bg_val) = go.get(
        AvmString::new_utf8(activation.gc(), "m_backgroundMC"),
        &mut activation,
    ) && let Ok(Some(bg)) = bg_val.coerce_to_object(&mut activation)
    {
        let _ = bg.set(
            AvmString::new_utf8(activation.gc(), "_width"),
            Avm1Value::Number(r2),
            &mut activation,
        );
        let _ = bg.set(
            AvmString::new_utf8(activation.gc(), "_height"),
            Avm1Value::Number(r5),
            &mut activation,
        );
    }
    if let Ok(dyn_val) = go.get(
        AvmString::new_utf8(activation.gc(), "m_dynamic_window_size"),
        &mut activation,
    ) && let Ok(Some(dyn_sz)) = dyn_val.coerce_to_object(&mut activation)
    {
        let _ = dyn_sz.set(
            AvmString::new_utf8(activation.gc(), "x"),
            Avm1Value::Number(r2),
            &mut activation,
        );
        let _ = dyn_sz.set(
            AvmString::new_utf8(activation.gc(), "y"),
            Avm1Value::Number(r5),
            &mut activation,
        );
    }
    if let Some(wm_cls) = avm1_object_at_path(&mut activation, "as.UI.Window.WindowManager.WindowManager")
        && let Ok(wm_val) = wm_cls.call_method(
            AvmString::new_utf8(activation.gc(), "getWindowManager"),
            &[],
            &mut activation,
            crate::avm1::ExecutionReason::Special,
        )
        && let Ok(Some(wm)) = wm_val.coerce_to_object(&mut activation)
    {
        let _ = wm.call_method(
            AvmString::new_utf8(activation.gc(), "layoutWindow"),
            &[go_val],
            &mut activation,
            crate::avm1::ExecutionReason::Special,
        );
    }

    if buttons.is_empty() {
        let _ = mc.delete(&mut activation, injected_k);
        let _ = mc.delete(&mut activation, prev_ids_k);
    } else {
        let _ = mc.set(
            injected_k,
            Avm1Value::String(AvmString::new_utf8(activation.gc(), &sig)),
            &mut activation,
        );
        let ids_str: String = buttons
            .iter()
            .map(|(id, _)| id.as_str())
            .collect::<Vec<_>>()
            .join("|");
        let _ = mc.set(
            prev_ids_k,
            Avm1Value::String(AvmString::new_utf8(activation.gc(), &ids_str)),
            &mut activation,
        );
    }
    true
}
