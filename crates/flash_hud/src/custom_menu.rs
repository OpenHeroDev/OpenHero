//! Declarative custom Flash menu specifications, patches, and events.
//!
//! Custom menus are authored in Rust (or parsed from `.menu.txt` / mod scripts)
//! as [`MenuSpec`] trees, converted into [`ruffle_core::external::Value`]
//! structures for AVM1 `MenuBuilder` inside Ruffle, and updated incrementally
//! via [`MenuPatch`] diffs.

use std::collections::{BTreeMap, HashSet};
use std::fmt;

use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::Value;

/// Anchor type constant matching `WindowManagerAnchorTypes.ANCHOR_TYPE_EDGE` (`2`).
pub const ANCHOR_TYPE_EDGE: u8 = 2;

/// Maximum number of queued [`CustomMenuEvent`] items retained on `Bridge`.
pub const MAX_CUSTOM_MENU_EVENTS: usize = 1024;

/// Top-level declarative specification for a custom Flash window.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MenuSpec {
    pub id: String,
    pub title: String,
    pub chrome: WindowChrome,
    pub size: [f32; 2],
    pub anchor: MenuAnchor,
    pub draggable: bool,
    pub modal: bool,
    pub close_on_escape: bool,
    pub cache_static_chrome: bool,
    pub children: Vec<WidgetSpec>,
}

/// Native game window chrome shell used by a custom menu.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum WindowChrome {
    /// `bwaui_standard_window.swf` -> `StandardWindowFrame`.
    StandardFrame,
    /// `bwaui_lib_containers.swf` -> `window`.
    ModernWindow,
    /// `bwaui_lib_containers.swf` -> `window_small`.
    ModernSmallWindow,
    /// `window_small` without its dark content box, for a panel drawn over it.
    DockedPanel,
    /// `bwaui_dialog.swf` template shell.
    DialogShell(DialogKind),
    /// `bwaui_panel_small_window_blank.swf` -> `window`.
    BlankPanel,
    /// Empty container with an invisible hit-catcher shape.
    Borderless,
}

impl WindowChrome {
    fn as_str(self) -> &'static str {
        match self {
            Self::StandardFrame => "StandardFrame",
            Self::ModernWindow => "ModernWindow",
            Self::ModernSmallWindow => "ModernSmallWindow",
            Self::DockedPanel => "DockedPanel",
            Self::DialogShell(_) => "DialogShell",
            Self::BlankPanel => "BlankPanel",
            Self::Borderless => "Borderless",
        }
    }
}

/// Dialog template variants in `bwaui_dialog.swf`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum DialogKind {
    DefaultDialog,
    ErrorDialog,
    InputDialog,
    DualInputDialog,
    TextAreaDialog,
    CheckboxDialog,
    ListDialog,
    ButtonListDialog,
}

impl DialogKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::DefaultDialog => "Default",
            Self::ErrorDialog => "Error",
            Self::InputDialog => "Input",
            Self::DualInputDialog => "DualInput",
            Self::TextAreaDialog => "TextArea",
            Self::CheckboxDialog => "Checkbox",
            Self::ListDialog => "List",
            Self::ButtonListDialog => "ButtonList",
        }
    }
}

/// 9-position compass anchor matching `GUIProfileManager` (`1..=9`) plus pixel offsets.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct MenuAnchor {
    pub alignment: u8,
    pub x: f32,
    pub y: f32,
    pub anchor_type: u8,
}

impl MenuAnchor {
    pub const fn new(alignment: u8, x: f32, y: f32) -> Self {
        Self {
            alignment,
            x,
            y,
            anchor_type: ANCHOR_TYPE_EDGE,
        }
    }

    pub const fn centered(x: f32, y: f32) -> Self {
        Self::new(9, x, y)
    }

    pub const fn top_left(x: f32, y: f32) -> Self {
        Self::new(1, x, y)
    }

    pub fn to_external_value(&self) -> Value {
        let mut map = BTreeMap::new();
        map.insert("align".into(), Value::Number(f64::from(self.alignment)));
        map.insert("offset_x".into(), Value::Number(f64::from(self.x)));
        map.insert("offset_y".into(), Value::Number(f64::from(self.y)));
        map.insert(
            "anchor_type".into(),
            Value::Number(f64::from(self.anchor_type)),
        );
        Value::Object(map)
    }
}

impl Default for MenuAnchor {
    fn default() -> Self {
        Self::centered(0.0, 0.0)
    }
}

/// Logical stage rectangle in pixels relative to the parent container.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Rect {
    pub const fn new(x: f32, y: f32, w: f32, h: f32) -> Self {
        Self { x, y, w, h }
    }

    pub fn to_external_value(&self) -> Value {
        let mut map = BTreeMap::new();
        map.insert("x".into(), Value::Number(f64::from(self.x)));
        map.insert("y".into(), Value::Number(f64::from(self.y)));
        map.insert("w".into(), Value::Number(f64::from(self.w)));
        map.insert("h".into(), Value::Number(f64::from(self.h)));
        Value::Object(map)
    }
}

/// Typography preset for [`WidgetSpec::Label`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum LabelStyle {
    Header,
    HeaderSmall,
    #[default]
    Body,
    BodySmall,
    Money,
}

impl LabelStyle {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Header => "Header",
            Self::HeaderSmall => "HeaderSmall",
            Self::Body => "Body",
            Self::BodySmall => "BodySmall",
            Self::Money => "Money",
        }
    }
}

/// Visual skin preset for [`WidgetSpec::Button`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum ButtonSkin {
    NotchedPrimary,
    #[default]
    NotchedDefault,
    NotchedGold,
    Standard,
    Accept,
    Decline,
    Delete,
    Green,
    Red,
    Small,
}

impl ButtonSkin {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::NotchedPrimary => "NotchedPrimary",
            Self::NotchedDefault => "NotchedDefault",
            Self::NotchedGold => "NotchedGold",
            Self::Standard => "Standard",
            Self::Accept => "Accept",
            Self::Decline => "Decline",
            Self::Delete => "Delete",
            Self::Green => "Green",
            Self::Red => "Red",
            Self::Small => "Small",
        }
    }
}

/// Visual skin preset for [`WidgetSpec::ProgressBar`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum BarSkin {
    #[default]
    Hueable,
    Health,
    Cast,
    Xp,
    Green,
    Gold,
}

impl BarSkin {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Hueable => "Hueable",
            Self::Health => "Health",
            Self::Cast => "Cast",
            Self::Xp => "Xp",
            Self::Green => "Green",
            Self::Gold => "Gold",
        }
    }
}

/// Visual style preset for [`WidgetSpec::Divider`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum DividerStyle {
    Solid,
    Dashed,
    Fade,
    #[default]
    FadeBoth,
    Bracket,
    Double,
}

impl DividerStyle {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Solid => "Solid",
            Self::Dashed => "Dashed",
            Self::Fade => "Fade",
            Self::FadeBoth => "FadeBoth",
            Self::Bracket => "Bracket",
            Self::Double => "Double",
        }
    }
}

/// Row entry for [`WidgetSpec::ScrollingList`] and [`MenuPatch::SetRows`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ListRow {
    pub id: String,
    pub label: String,
    #[serde(default)]
    pub sublabel: String,
    #[serde(default)]
    pub icon: String,
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default)]
    pub checked: bool,
}

const fn default_true() -> bool {
    true
}

impl ListRow {
    pub fn new(id: impl Into<String>, label: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            sublabel: String::new(),
            icon: String::new(),
            enabled: true,
            checked: false,
        }
    }

    pub fn to_external_value(&self) -> Value {
        let mut map = BTreeMap::new();
        map.insert("id".into(), Value::String(self.id.clone()));
        map.insert("label".into(), Value::String(self.label.clone()));
        map.insert("sublabel".into(), Value::String(self.sublabel.clone()));
        map.insert("icon".into(), Value::String(self.icon.clone()));
        map.insert("enabled".into(), Value::Bool(self.enabled));
        map.insert("checked".into(), Value::Bool(self.checked));
        Value::Object(map)
    }
}

/// Column definition for [`WidgetSpec::GridView`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GridColumn {
    pub key: String,
    pub title: String,
    pub width: f32,
}

impl GridColumn {
    pub fn to_external_value(&self) -> Value {
        let mut map = BTreeMap::new();
        map.insert("key".into(), Value::String(self.key.clone()));
        map.insert("title".into(), Value::String(self.title.clone()));
        map.insert("width".into(), Value::Number(f64::from(self.width)));
        Value::Object(map)
    }
}

/// Declarative widget node inside a [`MenuSpec`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum WidgetSpec {
    Label {
        id: String,
        rect: Rect,
        text: String,
        style: LabelStyle,
    },
    Button {
        id: String,
        rect: Rect,
        label: String,
        skin: ButtonSkin,
        sound: Option<String>,
    },
    Checkbox {
        id: String,
        rect: Rect,
        label: String,
        checked: bool,
    },
    RadioGroup {
        id: String,
        rect: Rect,
        options: Vec<String>,
        selected: usize,
    },
    Slider {
        id: String,
        rect: Rect,
        min: f64,
        max: f64,
        step: f64,
        value: f64,
    },
    Dropdown {
        id: String,
        rect: Rect,
        items: Vec<String>,
        selected: usize,
    },
    TextInput {
        id: String,
        rect: Rect,
        text: String,
        placeholder: String,
        max_chars: u32,
    },
    SearchBar {
        id: String,
        rect: Rect,
        query: String,
    },
    TabBar {
        id: String,
        rect: Rect,
        tabs: Vec<String>,
        active: usize,
    },
    ScrollingList {
        id: String,
        rect: Rect,
        rows: Vec<ListRow>,
        item_renderer: String,
    },
    GridView {
        id: String,
        rect: Rect,
        columns: Vec<GridColumn>,
        rows: Vec<Vec<String>>,
    },
    ProgressBar {
        id: String,
        rect: Rect,
        skin: BarSkin,
        fraction: f32,
        tint_rgb: Option<u32>,
    },
    IconSlot {
        id: String,
        rect: Rect,
        image_url: String,
        quality: u8,
        count: u32,
        #[serde(default)]
        clickable: bool,
        #[serde(default)]
        label: String,
        #[serde(default)]
        selected: bool,
        #[serde(default)]
        alpha: Option<f32>,
    },
    Divider {
        id: String,
        rect: Rect,
        style: DividerStyle,
    },
    Container {
        id: String,
        rect: Rect,
        visible: bool,
        #[serde(default)]
        wheel_events: bool,
        children: Vec<WidgetSpec>,
    },
    Viewport {
        id: String,
        rect: Rect,
        image_url: String,
    },
    ColorSwatch {
        id: String,
        rect: Rect,
        rgb: u32,
        #[serde(default)]
        selected: bool,
        #[serde(default)]
        clickable: bool,
    },
    ColorGrid {
        id: String,
        rect: Rect,
        cols: u32,
        rows: u32,
        #[serde(default)]
        colors: Vec<u32>,
        #[serde(default)]
        selected: Option<i32>,
    },
}

impl WidgetSpec {
    pub fn id(&self) -> &str {
        match self {
            Self::Label { id, .. }
            | Self::Button { id, .. }
            | Self::Checkbox { id, .. }
            | Self::RadioGroup { id, .. }
            | Self::Slider { id, .. }
            | Self::Dropdown { id, .. }
            | Self::TextInput { id, .. }
            | Self::SearchBar { id, .. }
            | Self::TabBar { id, .. }
            | Self::ScrollingList { id, .. }
            | Self::GridView { id, .. }
            | Self::ProgressBar { id, .. }
            | Self::IconSlot { id, .. }
            | Self::Divider { id, .. }
            | Self::Container { id, .. }
            | Self::Viewport { id, .. }
            | Self::ColorSwatch { id, .. }
            | Self::ColorGrid { id, .. } => id,
        }
    }

    pub fn rect(&self) -> Rect {
        match self {
            Self::Label { rect, .. }
            | Self::Button { rect, .. }
            | Self::Checkbox { rect, .. }
            | Self::RadioGroup { rect, .. }
            | Self::Slider { rect, .. }
            | Self::Dropdown { rect, .. }
            | Self::TextInput { rect, .. }
            | Self::SearchBar { rect, .. }
            | Self::TabBar { rect, .. }
            | Self::ScrollingList { rect, .. }
            | Self::GridView { rect, .. }
            | Self::ProgressBar { rect, .. }
            | Self::IconSlot { rect, .. }
            | Self::Divider { rect, .. }
            | Self::Container { rect, .. }
            | Self::Viewport { rect, .. }
            | Self::ColorSwatch { rect, .. }
            | Self::ColorGrid { rect, .. } => *rect,
        }
    }

    pub fn to_external_value(&self) -> Value {
        let rect = self.rect();
        let mut map = BTreeMap::new();
        map.insert("id".into(), Value::String(self.id().to_string()));
        map.insert("x".into(), Value::Number(f64::from(rect.x)));
        map.insert("y".into(), Value::Number(f64::from(rect.y)));
        map.insert("width".into(), Value::Number(f64::from(rect.w)));
        map.insert("height".into(), Value::Number(f64::from(rect.h)));
        match self {
            Self::Label { text, style, .. } => {
                map.insert("kind".into(), Value::String("Label".into()));
                map.insert("text".into(), Value::String(text.clone()));
                map.insert("style".into(), Value::String(style.as_str().into()));
            }
            Self::Button {
                label, skin, sound, ..
            } => {
                map.insert("kind".into(), Value::String("Button".into()));
                map.insert("label".into(), Value::String(label.clone()));
                map.insert("skin".into(), Value::String(skin.as_str().into()));
                map.insert(
                    "sound".into(),
                    sound
                        .as_ref()
                        .map_or(Value::Null, |s| Value::String(s.clone())),
                );
            }
            Self::Checkbox { label, checked, .. } => {
                map.insert("kind".into(), Value::String("Checkbox".into()));
                map.insert("label".into(), Value::String(label.clone()));
                map.insert("checked".into(), Value::Bool(*checked));
            }
            Self::RadioGroup {
                options, selected, ..
            } => {
                map.insert("kind".into(), Value::String("RadioGroup".into()));
                map.insert(
                    "options".into(),
                    Value::List(options.iter().cloned().map(Value::String).collect()),
                );
                map.insert("selected".into(), Value::Number(*selected as f64));
            }
            Self::Slider {
                min,
                max,
                step,
                value,
                ..
            } => {
                map.insert("kind".into(), Value::String("Slider".into()));
                map.insert("min".into(), Value::Number(*min));
                map.insert("max".into(), Value::Number(*max));
                map.insert("step".into(), Value::Number(*step));
                map.insert("value".into(), Value::Number(*value));
            }
            Self::Dropdown {
                items, selected, ..
            } => {
                map.insert("kind".into(), Value::String("Dropdown".into()));
                map.insert(
                    "items".into(),
                    Value::List(items.iter().cloned().map(Value::String).collect()),
                );
                map.insert("selected".into(), Value::Number(*selected as f64));
            }
            Self::TextInput {
                text,
                placeholder,
                max_chars,
                ..
            } => {
                map.insert("kind".into(), Value::String("TextInput".into()));
                map.insert("text".into(), Value::String(text.clone()));
                map.insert("placeholder".into(), Value::String(placeholder.clone()));
                map.insert("max_chars".into(), Value::Number(f64::from(*max_chars)));
            }
            Self::SearchBar { query, .. } => {
                map.insert("kind".into(), Value::String("SearchBar".into()));
                map.insert("query".into(), Value::String(query.clone()));
            }
            Self::TabBar { tabs, active, .. } => {
                map.insert("kind".into(), Value::String("TabBar".into()));
                map.insert(
                    "tabs".into(),
                    Value::List(tabs.iter().cloned().map(Value::String).collect()),
                );
                map.insert("active".into(), Value::Number(*active as f64));
            }
            Self::ScrollingList {
                rows,
                item_renderer,
                ..
            } => {
                map.insert("kind".into(), Value::String("ScrollingList".into()));
                map.insert(
                    "rows".into(),
                    Value::List(rows.iter().map(ListRow::to_external_value).collect()),
                );
                map.insert(
                    "item_renderer".into(),
                    Value::String(item_renderer.clone()),
                );
            }
            Self::GridView { columns, rows, .. } => {
                map.insert("kind".into(), Value::String("GridView".into()));
                map.insert(
                    "columns".into(),
                    Value::List(
                        columns
                            .iter()
                            .map(GridColumn::to_external_value)
                            .collect(),
                    ),
                );
                map.insert(
                    "rows".into(),
                    Value::List(
                        rows.iter()
                            .map(|row| {
                                Value::List(row.iter().cloned().map(Value::String).collect())
                            })
                            .collect(),
                    ),
                );
            }
            Self::ProgressBar {
                skin,
                fraction,
                tint_rgb,
                ..
            } => {
                map.insert("kind".into(), Value::String("ProgressBar".into()));
                map.insert("skin".into(), Value::String(skin.as_str().into()));
                map.insert("fraction".into(), Value::Number(f64::from(*fraction)));
                map.insert(
                    "tint_rgb".into(),
                    tint_rgb.map_or(Value::Null, |c| Value::Number(f64::from(c))),
                );
            }
            Self::IconSlot {
                image_url,
                quality,
                count,
                clickable,
                label,
                selected,
                alpha,
                ..
            } => {
                map.insert("kind".into(), Value::String("IconSlot".into()));
                map.insert("image_url".into(), Value::String(image_url.clone()));
                map.insert("quality".into(), Value::Number(f64::from(*quality)));
                map.insert("count".into(), Value::Number(f64::from(*count)));
                map.insert("clickable".into(), Value::Bool(*clickable));
                map.insert("label".into(), Value::String(label.clone()));
                map.insert("selected".into(), Value::Bool(*selected));
                map.insert(
                    "alpha".into(),
                    alpha.map_or(Value::Null, |a| Value::Number(f64::from(a))),
                );
            }
            Self::Divider { style, .. } => {
                map.insert("kind".into(), Value::String("Divider".into()));
                map.insert("style".into(), Value::String(style.as_str().into()));
            }
            Self::Container {
                visible,
                wheel_events,
                children,
                ..
            } => {
                map.insert("kind".into(), Value::String("Container".into()));
                map.insert("visible".into(), Value::Bool(*visible));
                map.insert("wheel_events".into(), Value::Bool(*wheel_events));
                map.insert(
                    "children".into(),
                    Value::List(children.iter().map(Self::to_external_value).collect()),
                );
            }
            Self::Viewport { image_url, .. } => {
                map.insert("kind".into(), Value::String("Viewport".into()));
                map.insert("image_url".into(), Value::String(image_url.clone()));
            }
            Self::ColorSwatch {
                rgb,
                selected,
                clickable,
                ..
            } => {
                map.insert("kind".into(), Value::String("ColorSwatch".into()));
                map.insert("rgb".into(), Value::Number(f64::from(*rgb)));
                map.insert("selected".into(), Value::Bool(*selected));
                map.insert("clickable".into(), Value::Bool(*clickable));
            }
            Self::ColorGrid {
                cols,
                rows,
                colors,
                selected,
                ..
            } => {
                map.insert("kind".into(), Value::String("ColorGrid".into()));
                map.insert("cols".into(), Value::Number(f64::from(*cols)));
                map.insert("rows".into(), Value::Number(f64::from(*rows)));
                map.insert(
                    "colors".into(),
                    Value::List(
                        colors
                            .iter()
                            .map(|c| Value::Number(f64::from(*c)))
                            .collect(),
                    ),
                );
                map.insert(
                    "selected".into(),
                    selected.map_or(Value::Null, |s| Value::Number(f64::from(s))),
                );
            }
        }
        Value::Object(map)
    }
}

/// Incremental host-to-Flash state update for a mounted custom menu widget.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum MenuPatch {
    SetText {
        widget_id: String,
        text: String,
    },
    SetChecked {
        widget_id: String,
        checked: bool,
    },
    SetValue {
        widget_id: String,
        value: f64,
    },
    SetRows {
        widget_id: String,
        rows: Vec<ListRow>,
    },
    SetVisible {
        widget_id: String,
        visible: bool,
    },
    SetEnabled {
        widget_id: String,
        enabled: bool,
    },
    SetImage {
        widget_id: String,
        image_url: String,
    },
    SetProgress {
        widget_id: String,
        fraction: f32,
        tint_rgb: Option<u32>,
    },
    SetColor {
        widget_id: String,
        rgb: u32,
        #[serde(default)]
        selected: Option<bool>,
    },
    SetColors {
        widget_id: String,
        colors: Vec<u32>,
        #[serde(default)]
        selected: Option<i32>,
    },
    SetTextColor {
        widget_id: String,
        rgb: u32,
    },
    SetAlpha {
        widget_id: String,
        alpha: f32,
    },
    SetSelected {
        widget_id: String,
        selected: bool,
    },
    SetQuality {
        widget_id: String,
        quality: u8,
    },
    SetFocus {
        widget_id: String,
    },
}

impl MenuPatch {
    pub fn widget_id(&self) -> &str {
        match self {
            Self::SetText { widget_id, .. }
            | Self::SetChecked { widget_id, .. }
            | Self::SetValue { widget_id, .. }
            | Self::SetRows { widget_id, .. }
            | Self::SetVisible { widget_id, .. }
            | Self::SetEnabled { widget_id, .. }
            | Self::SetImage { widget_id, .. }
            | Self::SetProgress { widget_id, .. }
            | Self::SetColor { widget_id, .. }
            | Self::SetColors { widget_id, .. }
            | Self::SetTextColor { widget_id, .. }
            | Self::SetAlpha { widget_id, .. }
            | Self::SetSelected { widget_id, .. }
            | Self::SetQuality { widget_id, .. }
            | Self::SetFocus { widget_id } => widget_id,
        }
    }

    pub fn to_external_value(&self) -> Value {
        let mut map = BTreeMap::new();
        map.insert("widget_id".into(), Value::String(self.widget_id().into()));
        match self {
            Self::SetText { text, .. } => {
                map.insert("kind".into(), Value::String("SetText".into()));
                map.insert("text".into(), Value::String(text.clone()));
            }
            Self::SetChecked { checked, .. } => {
                map.insert("kind".into(), Value::String("SetChecked".into()));
                map.insert("checked".into(), Value::Bool(*checked));
            }
            Self::SetValue { value, .. } => {
                map.insert("kind".into(), Value::String("SetValue".into()));
                map.insert("value".into(), Value::Number(*value));
            }
            Self::SetRows { rows, .. } => {
                map.insert("kind".into(), Value::String("SetRows".into()));
                map.insert(
                    "rows".into(),
                    Value::List(rows.iter().map(ListRow::to_external_value).collect()),
                );
            }
            Self::SetVisible { visible, .. } => {
                map.insert("kind".into(), Value::String("SetVisible".into()));
                map.insert("visible".into(), Value::Bool(*visible));
            }
            Self::SetEnabled { enabled, .. } => {
                map.insert("kind".into(), Value::String("SetEnabled".into()));
                map.insert("enabled".into(), Value::Bool(*enabled));
            }
            Self::SetImage { image_url, .. } => {
                map.insert("kind".into(), Value::String("SetImage".into()));
                map.insert("image_url".into(), Value::String(image_url.clone()));
            }
            Self::SetProgress {
                fraction, tint_rgb, ..
            } => {
                map.insert("kind".into(), Value::String("SetProgress".into()));
                map.insert("fraction".into(), Value::Number(f64::from(*fraction)));
                map.insert(
                    "tint_rgb".into(),
                    tint_rgb.map_or(Value::Null, |c| Value::Number(f64::from(c))),
                );
            }
            Self::SetColor { rgb, selected, .. } => {
                map.insert("kind".into(), Value::String("SetColor".into()));
                map.insert("rgb".into(), Value::Number(f64::from(*rgb)));
                map.insert(
                    "selected".into(),
                    selected.map_or(Value::Null, Value::Bool),
                );
            }
            Self::SetColors {
                colors, selected, ..
            } => {
                map.insert("kind".into(), Value::String("SetColors".into()));
                map.insert(
                    "colors".into(),
                    Value::List(
                        colors
                            .iter()
                            .map(|c| Value::Number(f64::from(*c)))
                            .collect(),
                    ),
                );
                map.insert(
                    "selected".into(),
                    selected.map_or(Value::Null, |s| Value::Number(f64::from(s))),
                );
            }
            Self::SetTextColor { rgb, .. } => {
                map.insert("kind".into(), Value::String("SetTextColor".into()));
                map.insert("rgb".into(), Value::Number(f64::from(*rgb)));
            }
            Self::SetAlpha { alpha, .. } => {
                map.insert("kind".into(), Value::String("SetAlpha".into()));
                map.insert("alpha".into(), Value::Number(f64::from(*alpha)));
            }
            Self::SetSelected { selected, .. } => {
                map.insert("kind".into(), Value::String("SetSelected".into()));
                map.insert("selected".into(), Value::Bool(*selected));
            }
            Self::SetQuality { quality, .. } => {
                map.insert("kind".into(), Value::String("SetQuality".into()));
                map.insert("quality".into(), Value::Number(f64::from(*quality)));
            }
            Self::SetFocus { .. } => {
                map.insert("kind".into(), Value::String("SetFocus".into()));
            }
        }
        Value::Object(map)
    }
}

/// Convert a slice of [`MenuPatch`] items into a `Value::List` for Ruffle.
pub fn patches_to_external_value(patches: &[MenuPatch]) -> Value {
    Value::List(patches.iter().map(MenuPatch::to_external_value).collect())
}

/// Flash-to-host event emitted via `ExternalInterface.call("cmdOpenHeroCustomEvent", ...)`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CustomMenuEvent {
    pub menu_id: String,
    pub widget_id: String,
    pub kind: CustomMenuEventKind,
    #[serde(with = "serde_value")]
    pub payload: Value,
}

impl CustomMenuEvent {
    /// Parse `ExternalInterface.call("cmdOpenHeroCustomEvent", menu_id, widget_id, kind, payload)`.
    pub fn from_external_args(args: &[Value]) -> Option<Self> {
        let menu_id = match args.first() {
            Some(Value::String(s)) if !s.is_empty() => s.clone(),
            _ => return None,
        };
        let widget_id = match args.get(1) {
            Some(Value::String(s)) => s.clone(),
            _ => String::new(),
        };
        let kind = match args.get(2) {
            Some(Value::String(s)) => CustomMenuEventKind::from_wire(s),
            _ => return None,
        };
        let payload = args.get(3).cloned().unwrap_or(Value::Null);
        Some(Self {
            menu_id,
            widget_id,
            kind,
            payload,
        })
    }
}

/// Normalized event kind for [`CustomMenuEvent`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum CustomMenuEventKind {
    Click,
    Change,
    Submit,
    TabSelect,
    RowSelect,
    RowDoubleClick,
    Close,
    Moved,
    Drag,
    Wheel,
    Release,
    Custom(String),
}

impl CustomMenuEventKind {
    pub fn from_wire(s: &str) -> Self {
        match s {
            "click" => Self::Click,
            "change" => Self::Change,
            "submit" => Self::Submit,
            "tab_select" => Self::TabSelect,
            "row_select" => Self::RowSelect,
            "row_double_click" => Self::RowDoubleClick,
            "close" => Self::Close,
            "moved" => Self::Moved,
            "drag" => Self::Drag,
            "wheel" => Self::Wheel,
            "release" => Self::Release,
            other => Self::Custom(other.to_string()),
        }
    }

    pub fn as_str(&self) -> &str {
        self.as_wire()
    }

    pub fn as_wire(&self) -> &str {
        match self {
            Self::Click => "click",
            Self::Change => "change",
            Self::Submit => "submit",
            Self::TabSelect => "tab_select",
            Self::RowSelect => "row_select",
            Self::RowDoubleClick => "row_double_click",
            Self::Close => "close",
            Self::Moved => "moved",
            Self::Drag => "drag",
            Self::Wheel => "wheel",
            Self::Release => "release",
            Self::Custom(s) => s.as_str(),
        }
    }
}

/// Explicit lifecycle state of a custom menu in `WindowRegistry`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum CustomMenuState {
    Registered,
    Preloaded,
    Mounted,
    Hidden,
    Disposed,
}

/// Validation failure returned by [`MenuSpec::validate`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MenuValidationError {
    pub message: String,
}

impl MenuValidationError {
    fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
        }
    }
}

impl fmt::Display for MenuValidationError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for MenuValidationError {}

impl MenuSpec {
    /// Validate menu identifiers, dimensions, anchor alignment, and widget invariants.
    pub fn validate(&self) -> Result<(), MenuValidationError> {
        if !is_valid_avm1_id(&self.id) {
            return Err(MenuValidationError::new(format!(
                "menu id '{}' must be non-empty ASCII [A-Za-z0-9_-]",
                self.id
            )));
        }
        if !self.size[0].is_finite()
            || !self.size[1].is_finite()
            || self.size[0] <= 0.0
            || self.size[1] <= 0.0
        {
            return Err(MenuValidationError::new(format!(
                "menu '{}' size must be finite and positive",
                self.id
            )));
        }
        if !(1..=9).contains(&self.anchor.alignment) {
            return Err(MenuValidationError::new(format!(
                "menu '{}' anchor alignment {} must be in 1..=9",
                self.id, self.anchor.alignment
            )));
        }
        if !self.anchor.x.is_finite() || !self.anchor.y.is_finite() {
            return Err(MenuValidationError::new(format!(
                "menu '{}' anchor offset must be finite",
                self.id
            )));
        }
        let mut seen_ids = HashSet::new();
        validate_widgets(&self.id, &self.children, &mut seen_ids)?;
        Ok(())
    }

    /// Convert this [`MenuSpec`] into the `Value::Object` expected by Ruffle's `MenuBuilder`.
    pub fn to_external_value(&self) -> Value {
        let mut map = BTreeMap::new();
        map.insert("id".into(), Value::String(self.id.clone()));
        map.insert("title".into(), Value::String(self.title.clone()));
        map.insert("chrome".into(), Value::String(self.chrome.as_str().into()));
        if let WindowChrome::DialogShell(kind) = self.chrome {
            map.insert("dialog_kind".into(), Value::String(kind.as_str().into()));
        }
        map.insert("width".into(), Value::Number(f64::from(self.size[0])));
        map.insert("height".into(), Value::Number(f64::from(self.size[1])));
        map.insert("anchor".into(), self.anchor.to_external_value());
        map.insert("draggable".into(), Value::Bool(self.draggable));
        map.insert("modal".into(), Value::Bool(self.modal));
        map.insert("close_on_escape".into(), Value::Bool(self.close_on_escape));
        map.insert(
            "cache_static_chrome".into(),
            Value::Bool(self.cache_static_chrome),
        );
        map.insert(
            "children".into(),
            Value::List(
                self.children
                    .iter()
                    .map(WidgetSpec::to_external_value)
                    .collect(),
            ),
        );
        Value::Object(map)
    }
}

fn is_valid_avm1_id(id: &str) -> bool {
    !id.is_empty()
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

pub(crate) fn has_path_traversal(path: &str) -> bool {
    path.replace('\\', "/").split('/').any(|seg| seg == "..")
}

fn validate_widgets<'a>(
    menu_id: &str,
    widgets: &'a [WidgetSpec],
    seen_ids: &mut HashSet<&'a str>,
) -> Result<(), MenuValidationError> {
    for widget in widgets {
        let wid = widget.id();
        if !is_valid_avm1_id(wid) {
            return Err(MenuValidationError::new(format!(
                "menu '{menu_id}' widget id '{wid}' must be non-empty ASCII [A-Za-z0-9_-]"
            )));
        }
        if !seen_ids.insert(wid) {
            return Err(MenuValidationError::new(format!(
                "menu '{menu_id}' has duplicate widget id '{wid}'"
            )));
        }
        let rect = widget.rect();
        if !rect.x.is_finite()
            || !rect.y.is_finite()
            || !rect.w.is_finite()
            || !rect.h.is_finite()
            || rect.w < 0.0
            || rect.h < 0.0
        {
            return Err(MenuValidationError::new(format!(
                "menu '{menu_id}' widget '{wid}' has invalid rect"
            )));
        }
        match widget {
            WidgetSpec::Slider {
                min,
                max,
                step,
                value,
                ..
            } => {
                if !min.is_finite()
                    || !max.is_finite()
                    || !step.is_finite()
                    || !value.is_finite()
                    || min > max
                    || *step < 0.0
                {
                    return Err(MenuValidationError::new(format!(
                        "menu '{menu_id}' slider '{wid}' has invalid range"
                    )));
                }
            }
            WidgetSpec::ProgressBar { fraction, .. } => {
                if !fraction.is_finite() {
                    return Err(MenuValidationError::new(format!(
                        "menu '{menu_id}' progress bar '{wid}' fraction must be finite"
                    )));
                }
            }
            WidgetSpec::IconSlot {
                image_url, alpha, ..
            } => {
                if has_path_traversal(image_url) {
                    return Err(MenuValidationError::new(format!(
                        "menu '{menu_id}' icon slot '{wid}' image_url must not contain `..`"
                    )));
                }
                if let Some(a) = alpha
                    && (!a.is_finite() || !(0.0..=100.0).contains(a))
                {
                    return Err(MenuValidationError::new(format!(
                        "menu '{menu_id}' icon slot '{wid}' alpha must be in 0..=100"
                    )));
                }
            }
            WidgetSpec::Viewport { image_url, .. } => {
                if has_path_traversal(image_url) {
                    return Err(MenuValidationError::new(format!(
                        "menu '{menu_id}' viewport '{wid}' image_url must not contain `..`"
                    )));
                }
            }
            WidgetSpec::ScrollingList { rows, .. } => {
                for row in rows {
                    if has_path_traversal(&row.icon) {
                        return Err(MenuValidationError::new(format!(
                            "menu '{menu_id}' list '{wid}' row '{}' icon must not contain `..`",
                            row.id
                        )));
                    }
                }
            }
            WidgetSpec::ColorGrid { cols, rows, .. } => {
                if *cols == 0 || *rows == 0 {
                    return Err(MenuValidationError::new(format!(
                        "menu '{menu_id}' color grid '{wid}' cols and rows must be positive"
                    )));
                }
            }
            WidgetSpec::Container { children, .. } => {
                validate_widgets(menu_id, children, seen_ids)?;
            }
            _ => {}
        }
    }
    Ok(())
}

mod serde_value {
    use super::*;
    use serde::ser::{SerializeMap, SerializeSeq};

    pub fn serialize<S: Serializer>(val: &Value, serializer: S) -> Result<S::Ok, S::Error> {
        match val {
            Value::Undefined | Value::Null => serializer.serialize_unit(),
            Value::Bool(b) => serializer.serialize_bool(*b),
            Value::Number(n) => serializer.serialize_f64(*n),
            Value::String(s) => serializer.serialize_str(s),
            Value::List(items) => {
                let mut seq = serializer.serialize_seq(Some(items.len()))?;
                for item in items {
                    seq.serialize_element(&SerValue(item))?;
                }
                seq.end()
            }
            Value::Object(map) => {
                let mut m = serializer.serialize_map(Some(map.len()))?;
                for (k, v) in map {
                    m.serialize_entry(k, &SerValue(v))?;
                }
                m.end()
            }
        }
    }

    struct SerValue<'a>(&'a Value);

    impl Serialize for SerValue<'_> {
        fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
            serialize(self.0, serializer)
        }
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Value, D::Error> {
        let json = serde_json::Value::deserialize(deserializer)?;
        Ok(from_json(json))
    }

    fn from_json(json: serde_json::Value) -> Value {
        match json {
            serde_json::Value::Null => Value::Null,
            serde_json::Value::Bool(b) => Value::Bool(b),
            serde_json::Value::Number(n) => Value::Number(n.as_f64().unwrap_or(0.0)),
            serde_json::Value::String(s) => Value::String(s),
            serde_json::Value::Array(arr) => {
                Value::List(arr.into_iter().map(from_json).collect())
            }
            serde_json::Value::Object(map) => Value::Object(
                map.into_iter()
                    .map(|(k, v)| (k, from_json(v)))
                    .collect(),
            ),
        }
    }
}
