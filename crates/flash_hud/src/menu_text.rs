//! Plain-text `.menu.txt` parser for declarative custom Flash menus.
//!
//! Addon packages declare `ui_menus = ["ui/dps_meter.menu.txt"]` in `addon.txt`.
//! Each `.menu.txt` file describes a [`MenuSpec`] tree with native SWTOR
//! chrome, [`WidgetSpec`] children, `loc:<id>:<table>` localization keys, and
//! `img://` asset references.

use crate::custom_menu::{
    BarSkin, ButtonSkin, DialogKind, DividerStyle, GridColumn, LabelStyle, ListRow, MenuAnchor,
    MenuSpec, Rect, WidgetSpec, WindowChrome,
};
use std::fmt;

/// Error returned when a `.menu.txt` file cannot be parsed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MenuTextError {
    /// 1-based line number, or 0 for whole-file validation errors.
    pub line: usize,
    pub message: String,
}

impl fmt::Display for MenuTextError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.line == 0 {
            write!(f, "{}", self.message)
        } else {
            write!(f, "line {}: {}", self.line, self.message)
        }
    }
}

impl std::error::Error for MenuTextError {}

fn err(line: usize, message: impl Into<String>) -> MenuTextError {
    MenuTextError {
        line,
        message: message.into(),
    }
}

/// Parses a `.menu.txt` definition into a [`MenuSpec`].
///
/// Any `loc:<id>:<table>` tokens are left intact so Ruffle's `TEXT_TRANSLATOR`
/// resolves them against the game string tables at render time.
pub fn parse_menu_text(text: &str) -> Result<MenuSpec, MenuTextError> {
    parse_menu_text_with_loc(text, |_, _| None)
}

/// Parses a `.menu.txt` definition into a [`MenuSpec`], resolving any
/// `loc:<id>[:<table>][:u|:l]` tokens through `resolve_loc` first.
///
/// If `resolve_loc` returns `None` for a key, the original `loc:...` token is
/// preserved so Ruffle's `TEXT_TRANSLATOR` can still resolve it against base
/// game `.stb` tables.
pub fn parse_menu_text_with_loc<F>(
    text: &str,
    mut resolve_loc: F,
) -> Result<MenuSpec, MenuTextError>
where
    F: FnMut(&str, u32) -> Option<String>,
{
    let lines: Vec<&str> = text.lines().collect();
    let mut cursor = 0usize;

    let mut id = String::new();
    let mut title = String::new();
    let mut chrome = WindowChrome::ModernWindow;
    let mut dialog_kind: Option<DialogKind> = None;
    let mut width: Option<f32> = None;
    let mut height: Option<f32> = None;
    let mut anchor = MenuAnchor::centered(0.0, 0.0);
    let mut draggable = true;
    let mut modal = false;
    let mut close_on_escape = true;
    let mut cache_static_chrome = true;
    let mut children = Vec::new();

    while cursor < lines.len() {
        let line_no = cursor + 1;
        let line = strip_comment(lines[cursor]).trim();
        cursor += 1;
        if line.is_empty() {
            continue;
        }

        if let Some(header) = line.strip_suffix('{') {
            let widget = parse_widget_block(
                header.trim(),
                line_no,
                &lines,
                &mut cursor,
                &mut resolve_loc,
            )?;
            children.push(widget);
            continue;
        }

        let (key, val) = split_key_value(line);
        if val.is_empty() {
            return Err(err(line_no, format!("`{key}` requires a value")));
        }
        match key {
            "id" | "menu" => id = unquote(val),
            "title" => title = resolve_loc_tokens(&unquote(val), &mut resolve_loc),
            "chrome" => chrome = parse_chrome(val, line_no)?,
            "dialog_kind" => dialog_kind = Some(parse_dialog_kind(val, line_no)?),
            "size" => {
                let nums = parse_f32_list(val, 2, line_no, "size")?;
                width = Some(nums[0]);
                height = Some(nums[1]);
            }
            "width" => width = Some(parse_f32(val, line_no, "width")?),
            "height" => height = Some(parse_f32(val, line_no, "height")?),
            "anchor" => anchor = parse_anchor(val, line_no)?,
            "draggable" => draggable = parse_bool(val, line_no, "draggable")?,
            "modal" => modal = parse_bool(val, line_no, "modal")?,
            "close_on_escape" => {
                close_on_escape = parse_bool(val, line_no, "close_on_escape")?;
            }
            "cache_static_chrome" => {
                cache_static_chrome = parse_bool(val, line_no, "cache_static_chrome")?;
            }
            other => {
                return Err(err(line_no, format!("unknown menu property `{other}`")));
            }
        }
    }

    if id.is_empty() {
        return Err(err(0, "menu is missing an `id`"));
    }
    let w = width.ok_or_else(|| err(0, "menu is missing `size` or `width`"))?;
    let h = height.ok_or_else(|| err(0, "menu is missing `size` or `height`"))?;
    if w <= 0.0 || h <= 0.0 {
        return Err(err(0, "menu `size` width and height must be positive"));
    }
    if let Some(dk) = dialog_kind {
        chrome = WindowChrome::DialogShell(dk);
    }
    if title.is_empty() {
        title = id.clone();
    }

    let spec = MenuSpec {
        id,
        title,
        chrome,
        size: [w, h],
        anchor,
        draggable,
        modal,
        close_on_escape,
        cache_static_chrome,
        children,
    };
    spec.validate().map_err(|e| err(0, e.to_string()))?;
    Ok(spec)
}

/// Replaces `loc:<id>[:<table>][:u|:l]` tokens using `lookup`, preserving any
/// token that `lookup` returns `None` for.
pub fn resolve_loc_tokens(
    text: &str,
    lookup: &mut impl FnMut(&str, u32) -> Option<String>,
) -> String {
    if !text.contains("loc:") {
        return text.to_string();
    }
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find("loc:") {
        out.push_str(&rest[..at]);
        let tail = &rest[at + 4..];
        let digits = tail.bytes().take_while(u8::is_ascii_digit).count();
        let after = &tail[digits..];
        if digits > 0
            && let Ok(id) = tail[..digits].parse::<u32>()
        {
            let (table, consumed_table) = if let Some(after_colon) = after.strip_prefix(':') {
                let name_len = after_colon
                    .bytes()
                    .take_while(|b| b.is_ascii_alphanumeric() || *b == b'_' || *b == b'.')
                    .count();
                let candidate = &after_colon[..name_len];
                if candidate.is_empty() || candidate == "u" || candidate == "l" {
                    ("scaleform", 0)
                } else {
                    (candidate, 1 + name_len)
                }
            } else {
                ("scaleform", 0)
            };
            if let Some(found) = lookup(table, id) {
                let mut consumed = consumed_table;
                let after_table = &after[consumed..];
                if let Some(rest_u) = after_table.strip_prefix(":u")
                    && !rest_u
                        .bytes()
                        .next()
                        .is_some_and(|b| b.is_ascii_alphanumeric() || b == b'_')
                {
                    out.push_str(&found.to_uppercase());
                    consumed += 2;
                } else if let Some(rest_l) = after_table.strip_prefix(":l")
                    && !rest_l
                        .bytes()
                        .next()
                        .is_some_and(|b| b.is_ascii_alphanumeric() || b == b'_')
                {
                    out.push_str(&found.to_lowercase());
                    consumed += 2;
                } else {
                    out.push_str(&found);
                }
                rest = &after[consumed..];
                continue;
            }
        }
        out.push_str("loc:");
        rest = tail;
    }
    out.push_str(rest);
    out
}

/// Normalizes an `img://` asset reference for `GameData` / `IMAGE_PROVIDER`.
///
/// Accepts `img://gfx/icons/foo.dds`, `img:///resources/gfx/icons/foo.dds`, or
/// bare `gfx/icons/foo.dds` (normalizing slashes and adding `img://` if absent).
/// Rejects empty paths or path-traversal segments (`..`).
pub fn normalize_img_url(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim().replace('\\', "/");
    let body = trimmed.strip_prefix("img://").unwrap_or(&trimmed);
    let body = body.trim_start_matches('/');
    if body.is_empty() {
        return Err("empty `img://` asset path".to_string());
    }
    if body.split('/').any(|seg| seg == "..") {
        return Err(format!("`img://` path `{raw}` must not contain `..`"));
    }
    Ok(format!("img://{body}"))
}

fn strip_comment(raw: &str) -> &str {
    let mut in_double = false;
    let mut in_single = false;
    let mut escaped = false;
    for (idx, ch) in raw.char_indices() {
        if escaped {
            escaped = false;
            continue;
        }
        match ch {
            '\\' if in_double || in_single => escaped = true,
            '"' if !in_single => in_double = !in_double,
            '\'' if !in_double => in_single = !in_single,
            '#' if !in_double && !in_single => return &raw[..idx],
            _ => {}
        }
    }
    raw
}

fn split_key_value(line: &str) -> (&str, &str) {
    if let Some((k, v)) = line.split_once('=')
        && !k.trim().contains(char::is_whitespace)
    {
        return (k.trim(), v.trim());
    }
    let (k, v) = line
        .split_once(char::is_whitespace)
        .map_or((line, ""), |(k, v)| (k, v.trim()));
    let v = v.strip_prefix('=').map_or(v, str::trim);
    (k, v)
}

fn unquote(raw: &str) -> String {
    let trimmed = raw.trim();
    if (trimmed.starts_with('"') && trimmed.ends_with('"') && trimmed.len() >= 2)
        || (trimmed.starts_with('\'') && trimmed.ends_with('\'') && trimmed.len() >= 2)
    {
        let inner = &trimmed[1..trimmed.len() - 1];
        let mut out = String::with_capacity(inner.len());
        let mut chars = inner.chars();
        while let Some(ch) = chars.next() {
            if ch == '\\' {
                match chars.next() {
                    Some('n') => out.push('\n'),
                    Some('t') => out.push('\t'),
                    Some('"') => out.push('"'),
                    Some('\'') => out.push('\''),
                    Some('\\') => out.push('\\'),
                    Some(other) => {
                        out.push('\\');
                        out.push(other);
                    }
                    None => out.push('\\'),
                }
            } else {
                out.push(ch);
            }
        }
        out
    } else {
        trimmed.to_string()
    }
}

fn parse_widget_block<F>(
    header: &str,
    header_line: usize,
    lines: &[&str],
    cursor: &mut usize,
    resolve_loc: &mut F,
) -> Result<WidgetSpec, MenuTextError>
where
    F: FnMut(&str, u32) -> Option<String>,
{
    let parts: Vec<&str> = header.split_whitespace().collect();
    let (kind, id) = match parts.as_slice() {
        ["widget", kind, id] => (*kind, unquote(id)),
        [kind, id] => (*kind, unquote(id)),
        _ => {
            return Err(err(
                header_line,
                format!("expected `<WidgetKind> <id> {{`, got `{header} {{`"),
            ));
        }
    };

    let mut rect: Option<Rect> = None;
    let mut text = String::new();
    let mut label = String::new();
    let mut label_style = LabelStyle::Body;
    let mut button_skin = ButtonSkin::NotchedDefault;
    let mut sound: Option<String> = None;
    let mut checked = false;
    let mut options: Vec<String> = Vec::new();
    let mut selected: usize = 0;
    let mut min = 0.0_f64;
    let mut max = 100.0_f64;
    let mut step = 1.0_f64;
    let mut value = 0.0_f64;
    let mut items: Vec<String> = Vec::new();
    let mut placeholder = String::new();
    let mut max_chars: u32 = 128;
    let mut query = String::new();
    let mut tabs: Vec<String> = Vec::new();
    let mut active: usize = 0;
    let mut list_rows: Vec<ListRow> = Vec::new();
    let mut item_renderer = "longListItem".to_string();
    let mut grid_columns: Vec<GridColumn> = Vec::new();
    let mut grid_rows: Vec<Vec<String>> = Vec::new();
    let mut bar_skin = BarSkin::Hueable;
    let mut fraction = 0.0_f32;
    let mut tint_rgb: Option<u32> = None;
    let mut image_url = String::new();
    let mut quality: u8 = 0;
    let mut count: u32 = 1;
    let mut clickable = false;
    let mut selected_flag = false;
    let mut alpha: Option<f32> = None;
    let mut rgb: u32 = 0;
    let mut cols: u32 = 1;
    let mut rows_count: u32 = 1;
    let mut colors: Vec<u32> = Vec::new();
    let mut grid_selected: Option<i32> = None;
    let mut divider_style = DividerStyle::FadeBoth;
    let mut visible = true;
    let mut wheel_events = false;
    let mut children: Vec<WidgetSpec> = Vec::new();
    let mut closed = false;

    while *cursor < lines.len() {
        let line_no = *cursor + 1;
        let line = strip_comment(lines[*cursor]).trim();
        *cursor += 1;
        if line.is_empty() {
            continue;
        }
        if line == "}" {
            closed = true;
            break;
        }
        if let Some(sub_header) = line.strip_suffix('{') {
            if kind != "Container" {
                return Err(err(
                    line_no,
                    format!("only `Container` widgets may contain nested child `{sub_header}`"),
                ));
            }
            let child = parse_widget_block(sub_header.trim(), line_no, lines, cursor, resolve_loc)?;
            children.push(child);
            continue;
        }

        let (key, val) = split_key_value(line);
        if val.is_empty() {
            return Err(err(line_no, format!("`{key}` requires a value")));
        }
        match key {
            "rect" => {
                let nums = parse_f32_list(val, 4, line_no, "rect")?;
                rect = Some(Rect::new(nums[0], nums[1], nums[2], nums[3]));
            }
            "text" => text = resolve_loc_tokens(&unquote(val), resolve_loc),
            "label" => label = resolve_loc_tokens(&unquote(val), resolve_loc),
            "style" => {
                if kind == "Divider" {
                    divider_style = parse_divider_style(val, line_no)?;
                } else {
                    label_style = parse_label_style(val, line_no)?;
                }
            }
            "skin" => {
                if kind == "ProgressBar" {
                    bar_skin = parse_bar_skin(val, line_no)?;
                } else {
                    button_skin = parse_button_skin(val, line_no)?;
                }
            }
            "sound" => sound = Some(unquote(val)),
            "checked" => checked = parse_bool(val, line_no, "checked")?,
            "options" => {
                options = parse_string_array(val, line_no)?
                    .into_iter()
                    .map(|s| resolve_loc_tokens(&s, resolve_loc))
                    .collect();
            }
            "option" => options.push(resolve_loc_tokens(&unquote(val), resolve_loc)),
            "selected" => {
                if kind == "ColorSwatch" || kind == "IconSlot" {
                    selected_flag = parse_bool(val, line_no, "selected")?;
                } else if kind == "ColorGrid" {
                    let trimmed = val.trim();
                    grid_selected = if trimmed == "none" || trimmed == "null" {
                        None
                    } else {
                        Some(trimmed.parse::<i32>().map_err(|_| {
                            err(line_no, format!("invalid index for `selected`: `{val}`"))
                        })?)
                    };
                } else {
                    selected = parse_usize(val, line_no, "selected")?;
                }
            }
            "min" => min = parse_f64(val, line_no, "min")?,
            "max" => max = parse_f64(val, line_no, "max")?,
            "step" => step = parse_f64(val, line_no, "step")?,
            "value" => value = parse_f64(val, line_no, "value")?,
            "items" => {
                items = parse_string_array(val, line_no)?
                    .into_iter()
                    .map(|s| resolve_loc_tokens(&s, resolve_loc))
                    .collect();
            }
            "item" => items.push(resolve_loc_tokens(&unquote(val), resolve_loc)),
            "placeholder" => placeholder = resolve_loc_tokens(&unquote(val), resolve_loc),
            "max_chars" => max_chars = parse_u32(val, line_no, "max_chars")?,
            "query" => query = unquote(val),
            "tabs" => {
                tabs = parse_string_array(val, line_no)?
                    .into_iter()
                    .map(|s| resolve_loc_tokens(&s, resolve_loc))
                    .collect();
            }
            "tab" => tabs.push(resolve_loc_tokens(&unquote(val), resolve_loc)),
            "active" => active = parse_usize(val, line_no, "active")?,
            "item_renderer" => item_renderer = unquote(val),
            "column" => grid_columns.push(parse_grid_column(val, line_no, resolve_loc)?),
            "row" => {
                if kind == "GridView" {
                    let cells = parse_string_array(val, line_no)?
                        .into_iter()
                        .map(|s| resolve_loc_tokens(&s, resolve_loc))
                        .collect();
                    grid_rows.push(cells);
                } else {
                    list_rows.push(parse_list_row(val, line_no, resolve_loc)?);
                }
            }
            "fraction" => fraction = parse_f32(val, line_no, "fraction")?,
            "tint_rgb" => tint_rgb = Some(parse_hex_u32(val, line_no, "tint_rgb")?),
            "image_url" | "image" | "icon" => {
                let raw_img = unquote(val);
                image_url = normalize_img_url(&raw_img).map_err(|m| err(line_no, m))?;
            }
            "quality" => quality = parse_u8(val, line_no, "quality")?,
            "count" => count = parse_u32(val, line_no, "count")?,
            "clickable" => clickable = parse_bool(val, line_no, "clickable")?,
            "alpha" => alpha = Some(parse_f32(val, line_no, "alpha")?),
            "rgb" => rgb = parse_hex_u32(val, line_no, "rgb")?,
            "cols" => cols = parse_u32(val, line_no, "cols")?,
            "rows" => rows_count = parse_u32(val, line_no, "rows")?,
            "colors" => {
                colors = parse_string_array(val, line_no)?
                    .into_iter()
                    .map(|s| parse_hex_u32(&s, line_no, "colors"))
                    .collect::<Result<_, _>>()?;
            }
            "visible" => visible = parse_bool(val, line_no, "visible")?,
            "wheel_events" => wheel_events = parse_bool(val, line_no, "wheel_events")?,
            other => {
                return Err(err(
                    line_no,
                    format!("unknown property `{other}` on `{kind}`"),
                ));
            }
        }
    }

    if !closed {
        return Err(err(
            header_line,
            format!("widget `{id}` is missing closing `}}`"),
        ));
    }

    let rect = rect.ok_or_else(|| err(header_line, format!("widget `{id}` is missing `rect`")))?;

    match kind {
        "Label" => Ok(WidgetSpec::Label {
            id,
            rect,
            text,
            style: label_style,
        }),
        "Button" => Ok(WidgetSpec::Button {
            id,
            rect,
            label,
            skin: button_skin,
            sound,
        }),
        "Checkbox" => Ok(WidgetSpec::Checkbox {
            id,
            rect,
            label,
            checked,
        }),
        "RadioGroup" => Ok(WidgetSpec::RadioGroup {
            id,
            rect,
            options,
            selected,
        }),
        "Slider" => Ok(WidgetSpec::Slider {
            id,
            rect,
            min,
            max,
            step,
            value,
        }),
        "Dropdown" => Ok(WidgetSpec::Dropdown {
            id,
            rect,
            items,
            selected,
        }),
        "TextInput" => Ok(WidgetSpec::TextInput {
            id,
            rect,
            text,
            placeholder,
            max_chars,
        }),
        "SearchBar" => Ok(WidgetSpec::SearchBar { id, rect, query }),
        "TabBar" => Ok(WidgetSpec::TabBar {
            id,
            rect,
            tabs,
            active,
        }),
        "ScrollingList" => Ok(WidgetSpec::ScrollingList {
            id,
            rect,
            rows: list_rows,
            item_renderer,
        }),
        "GridView" => Ok(WidgetSpec::GridView {
            id,
            rect,
            columns: grid_columns,
            rows: grid_rows,
        }),
        "ProgressBar" => Ok(WidgetSpec::ProgressBar {
            id,
            rect,
            skin: bar_skin,
            fraction,
            tint_rgb,
        }),
        "IconSlot" => Ok(WidgetSpec::IconSlot {
            id,
            rect,
            image_url,
            quality,
            count,
            clickable,
            label,
            selected: selected_flag,
            alpha,
        }),
        "Divider" => Ok(WidgetSpec::Divider {
            id,
            rect,
            style: divider_style,
        }),
        "Container" => Ok(WidgetSpec::Container {
            id,
            rect,
            visible,
            wheel_events,
            children,
        }),
        "Viewport" => Ok(WidgetSpec::Viewport {
            id,
            rect,
            image_url,
        }),
        "ColorSwatch" => Ok(WidgetSpec::ColorSwatch {
            id,
            rect,
            rgb,
            selected: selected_flag,
            clickable,
        }),
        "ColorGrid" => Ok(WidgetSpec::ColorGrid {
            id,
            rect,
            cols,
            rows: rows_count,
            colors,
            selected: grid_selected,
        }),
        other => Err(err(header_line, format!("unknown widget kind `{other}`"))),
    }
}

fn parse_chrome(val: &str, line: usize) -> Result<WindowChrome, MenuTextError> {
    let trimmed = val.trim();
    if let Some(inner) = trimmed
        .strip_prefix("DialogShell(")
        .and_then(|s| s.strip_suffix(')'))
    {
        return Ok(WindowChrome::DialogShell(parse_dialog_kind(inner, line)?));
    }
    match trimmed {
        "StandardFrame" => Ok(WindowChrome::StandardFrame),
        "ModernWindow" => Ok(WindowChrome::ModernWindow),
        "ModernSmallWindow" => Ok(WindowChrome::ModernSmallWindow),
        "DockedPanel" => Ok(WindowChrome::DockedPanel),
        "DialogShell" => Ok(WindowChrome::DialogShell(DialogKind::DefaultDialog)),
        "BlankPanel" => Ok(WindowChrome::BlankPanel),
        "Borderless" => Ok(WindowChrome::Borderless),
        other => Err(err(line, format!("unknown `chrome` value `{other}`"))),
    }
}

fn parse_dialog_kind(val: &str, line: usize) -> Result<DialogKind, MenuTextError> {
    match val.trim() {
        "DefaultDialog" | "Default" => Ok(DialogKind::DefaultDialog),
        "ErrorDialog" | "Error" => Ok(DialogKind::ErrorDialog),
        "InputDialog" | "Input" => Ok(DialogKind::InputDialog),
        "DualInputDialog" | "DualInput" => Ok(DialogKind::DualInputDialog),
        "TextAreaDialog" | "TextArea" => Ok(DialogKind::TextAreaDialog),
        "CheckboxDialog" | "Checkbox" => Ok(DialogKind::CheckboxDialog),
        "ListDialog" | "List" => Ok(DialogKind::ListDialog),
        "ButtonListDialog" | "ButtonList" => Ok(DialogKind::ButtonListDialog),
        other => Err(err(line, format!("unknown `dialog_kind` `{other}`"))),
    }
}

fn parse_anchor(val: &str, line: usize) -> Result<MenuAnchor, MenuTextError> {
    let parts: Vec<&str> = val.split_whitespace().collect();
    match parts.as_slice() {
        ["centered"] => Ok(MenuAnchor::centered(0.0, 0.0)),
        ["centered", x, y] => Ok(MenuAnchor::centered(
            parse_f32(x, line, "anchor.x")?,
            parse_f32(y, line, "anchor.y")?,
        )),
        ["top_left"] => Ok(MenuAnchor::top_left(0.0, 0.0)),
        ["top_left", x, y] => Ok(MenuAnchor::top_left(
            parse_f32(x, line, "anchor.x")?,
            parse_f32(y, line, "anchor.y")?,
        )),
        [align, x, y] => Ok(MenuAnchor {
            alignment: parse_u8(align, line, "anchor.alignment")?,
            x: parse_f32(x, line, "anchor.x")?,
            y: parse_f32(y, line, "anchor.y")?,
            anchor_type: 2,
        }),
        [align, x, y, anchor_type] => Ok(MenuAnchor {
            alignment: parse_u8(align, line, "anchor.alignment")?,
            x: parse_f32(x, line, "anchor.x")?,
            y: parse_f32(y, line, "anchor.y")?,
            anchor_type: parse_u8(anchor_type, line, "anchor.anchor_type")?,
        }),
        _ => Err(err(line, format!("invalid `anchor` syntax `{val}`"))),
    }
}

fn parse_label_style(val: &str, line: usize) -> Result<LabelStyle, MenuTextError> {
    match val.trim() {
        "Header" => Ok(LabelStyle::Header),
        "HeaderSmall" => Ok(LabelStyle::HeaderSmall),
        "Body" => Ok(LabelStyle::Body),
        "BodySmall" => Ok(LabelStyle::BodySmall),
        "Money" => Ok(LabelStyle::Money),
        other => Err(err(line, format!("unknown `Label` style `{other}`"))),
    }
}

fn parse_button_skin(val: &str, line: usize) -> Result<ButtonSkin, MenuTextError> {
    match val.trim() {
        "NotchedPrimary" => Ok(ButtonSkin::NotchedPrimary),
        "NotchedDefault" => Ok(ButtonSkin::NotchedDefault),
        "NotchedGold" => Ok(ButtonSkin::NotchedGold),
        "Standard" => Ok(ButtonSkin::Standard),
        "Accept" => Ok(ButtonSkin::Accept),
        "Decline" => Ok(ButtonSkin::Decline),
        "Delete" => Ok(ButtonSkin::Delete),
        "Green" => Ok(ButtonSkin::Green),
        "Red" => Ok(ButtonSkin::Red),
        "Small" => Ok(ButtonSkin::Small),
        other => Err(err(line, format!("unknown `Button` skin `{other}`"))),
    }
}

fn parse_bar_skin(val: &str, line: usize) -> Result<BarSkin, MenuTextError> {
    match val.trim() {
        "Hueable" => Ok(BarSkin::Hueable),
        "Health" => Ok(BarSkin::Health),
        "Cast" => Ok(BarSkin::Cast),
        "Xp" => Ok(BarSkin::Xp),
        "Green" => Ok(BarSkin::Green),
        "Gold" => Ok(BarSkin::Gold),
        other => Err(err(line, format!("unknown `ProgressBar` skin `{other}`"))),
    }
}

fn parse_divider_style(val: &str, line: usize) -> Result<DividerStyle, MenuTextError> {
    match val.trim() {
        "Solid" => Ok(DividerStyle::Solid),
        "Dashed" => Ok(DividerStyle::Dashed),
        "Fade" => Ok(DividerStyle::Fade),
        "FadeBoth" => Ok(DividerStyle::FadeBoth),
        "Bracket" => Ok(DividerStyle::Bracket),
        "Double" => Ok(DividerStyle::Double),
        other => Err(err(line, format!("unknown `Divider` style `{other}`"))),
    }
}

fn parse_string_array(val: &str, line: usize) -> Result<Vec<String>, MenuTextError> {
    let trimmed = val.trim();
    let Some(inner) = trimmed.strip_prefix('[').and_then(|s| s.strip_suffix(']')) else {
        return Err(err(line, "expected `[...]` array"));
    };
    let mut out = Vec::new();
    let mut current = String::new();
    let mut in_quote: Option<char> = None;
    let mut escaped = false;
    for ch in inner.chars() {
        if escaped {
            current.push(ch);
            escaped = false;
            continue;
        }
        match (in_quote, ch) {
            (Some(_), '\\') => {
                current.push(ch);
                escaped = true;
            }
            (Some(q), c) if c == q => {
                current.push(c);
                in_quote = None;
            }
            (Some(_), c) => current.push(c),
            (None, '"') | (None, '\'') => {
                in_quote = Some(ch);
                current.push(ch);
            }
            (None, ',') => {
                let item = current.trim();
                if !item.is_empty() {
                    out.push(unquote(item));
                }
                current.clear();
            }
            (None, c) => current.push(c),
        }
    }
    if in_quote.is_some() {
        return Err(err(line, "unterminated string in array"));
    }
    let tail = current.trim();
    if !tail.is_empty() {
        out.push(unquote(tail));
    }
    Ok(out)
}

fn parse_kv_fields(val: &str, line: usize) -> Result<Vec<(String, String)>, MenuTextError> {
    let mut fields = Vec::new();
    let mut rest = val.trim();
    while !rest.is_empty() {
        let Some((k, after_eq)) = rest.split_once('=') else {
            return Err(err(line, format!("expected `key=value` near `{rest}`")));
        };
        let key = k.trim().to_string();
        let after_eq = after_eq.trim_start();
        let (raw_val, next_rest) =
            if let Some(q) = after_eq.chars().next().filter(|&c| c == '"' || c == '\'') {
                let mut end = None;
                let mut escaped = false;
                for (idx, ch) in after_eq[1..].char_indices() {
                    if escaped {
                        escaped = false;
                        continue;
                    }
                    if ch == '\\' {
                        escaped = true;
                    } else if ch == q {
                        end = Some(idx + 1);
                        break;
                    }
                }
                let Some(end_idx) = end else {
                    return Err(err(line, format!("unterminated string for `{key}`")));
                };
                (&after_eq[..=end_idx], after_eq[end_idx + 1..].trim_start())
            } else {
                match after_eq.find(char::is_whitespace) {
                    Some(idx) => (&after_eq[..idx], after_eq[idx..].trim_start()),
                    None => (after_eq, ""),
                }
            };
        fields.push((key, unquote(raw_val)));
        rest = next_rest;
    }
    Ok(fields)
}

fn parse_list_row(
    val: &str,
    line: usize,
    resolve_loc: &mut impl FnMut(&str, u32) -> Option<String>,
) -> Result<ListRow, MenuTextError> {
    let trimmed = val.trim();
    let is_quoted = (trimmed.starts_with('"') && trimmed.ends_with('"') && trimmed.len() >= 2)
        || (trimmed.starts_with('\'') && trimmed.ends_with('\'') && trimmed.len() >= 2);
    if is_quoted || !trimmed.contains('=') {
        let label = resolve_loc_tokens(&unquote(trimmed), resolve_loc);
        return Ok(ListRow {
            id: label.clone(),
            label,
            sublabel: String::new(),
            icon: String::new(),
            enabled: true,
            checked: false,
        });
    }
    let mut row = ListRow {
        id: String::new(),
        label: String::new(),
        sublabel: String::new(),
        icon: String::new(),
        enabled: true,
        checked: false,
    };
    for (k, v) in parse_kv_fields(trimmed, line)? {
        match k.as_str() {
            "id" => row.id = v,
            "label" => row.label = resolve_loc_tokens(&v, resolve_loc),
            "sublabel" => row.sublabel = resolve_loc_tokens(&v, resolve_loc),
            "icon" => {
                if !v.is_empty() {
                    row.icon = normalize_img_url(&v).map_err(|m| err(line, m))?;
                }
            }
            "enabled" => row.enabled = parse_bool(&v, line, "row.enabled")?,
            "checked" => row.checked = parse_bool(&v, line, "row.checked")?,
            other => return Err(err(line, format!("unknown `row` field `{other}`"))),
        }
    }
    if row.id.is_empty() {
        row.id = row.label.clone();
    }
    Ok(row)
}

fn parse_grid_column(
    val: &str,
    line: usize,
    resolve_loc: &mut impl FnMut(&str, u32) -> Option<String>,
) -> Result<GridColumn, MenuTextError> {
    let mut col = GridColumn {
        key: String::new(),
        title: String::new(),
        width: 100.0,
    };
    for (k, v) in parse_kv_fields(val, line)? {
        match k.as_str() {
            "key" | "id" => col.key = v,
            "title" => col.title = resolve_loc_tokens(&v, resolve_loc),
            "width" => col.width = parse_f32(&v, line, "column.width")?,
            other => return Err(err(line, format!("unknown `column` field `{other}`"))),
        }
    }
    if col.key.is_empty() {
        return Err(err(line, "`column` requires `key=...`"));
    }
    if col.title.is_empty() {
        col.title = col.key.clone();
    }
    Ok(col)
}

fn parse_f32_list(
    val: &str,
    expected: usize,
    line: usize,
    name: &str,
) -> Result<Vec<f32>, MenuTextError> {
    let nums: Vec<f32> = val
        .split(|c: char| c.is_whitespace() || c == ',')
        .filter(|s| !s.is_empty())
        .map(|s| parse_f32(s, line, name))
        .collect::<Result<_, _>>()?;
    if nums.len() != expected {
        return Err(err(
            line,
            format!("`{name}` expects {expected} numbers, got {}", nums.len()),
        ));
    }
    Ok(nums)
}

fn parse_f32(val: &str, line: usize, name: &str) -> Result<f32, MenuTextError> {
    let parsed = val
        .trim()
        .parse::<f32>()
        .map_err(|_| err(line, format!("invalid float for `{name}`: `{val}`")))?;
    if !parsed.is_finite() {
        return Err(err(line, format!("non-finite float for `{name}`: `{val}`")));
    }
    Ok(parsed)
}

fn parse_f64(val: &str, line: usize, name: &str) -> Result<f64, MenuTextError> {
    let parsed = val
        .trim()
        .parse::<f64>()
        .map_err(|_| err(line, format!("invalid float for `{name}`: `{val}`")))?;
    if !parsed.is_finite() {
        return Err(err(line, format!("non-finite float for `{name}`: `{val}`")));
    }
    Ok(parsed)
}

fn parse_u32(val: &str, line: usize, name: &str) -> Result<u32, MenuTextError> {
    val.trim()
        .parse::<u32>()
        .map_err(|_| err(line, format!("invalid integer for `{name}`: `{val}`")))
}

fn parse_u8(val: &str, line: usize, name: &str) -> Result<u8, MenuTextError> {
    val.trim()
        .parse::<u8>()
        .map_err(|_| err(line, format!("invalid byte integer for `{name}`: `{val}`")))
}

fn parse_usize(val: &str, line: usize, name: &str) -> Result<usize, MenuTextError> {
    val.trim()
        .parse::<usize>()
        .map_err(|_| err(line, format!("invalid index for `{name}`: `{val}`")))
}

fn parse_hex_u32(val: &str, line: usize, name: &str) -> Result<u32, MenuTextError> {
    let unquoted = unquote(val);
    let s = unquoted.trim();
    if let Some(hex) = s.strip_prefix("0x").or_else(|| s.strip_prefix("0X")) {
        u32::from_str_radix(hex, 16)
            .map_err(|_| err(line, format!("invalid hex color for `{name}`: `{val}`")))
    } else if let Some(hex) = s.strip_prefix('#') {
        u32::from_str_radix(hex, 16)
            .map_err(|_| err(line, format!("invalid hex color for `{name}`: `{val}`")))
    } else {
        parse_u32(s, line, name)
    }
}

fn parse_bool(val: &str, line: usize, name: &str) -> Result<bool, MenuTextError> {
    match val.trim() {
        "true" => Ok(true),
        "false" => Ok(false),
        other => Err(err(
            line,
            format!("`{name}` must be `true` or `false`, not `{other}`"),
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DPS_METER_MENU: &str = r#"
# Example mod menu: DPS Meter
id dps_meter
title "loc:1001:dps_mod:u"
chrome ModernSmallWindow
size 340 260
anchor top_left 40 120
draggable true
modal false
close_on_escape false
cache_static_chrome true

Label header_lbl {
    rect 16 40 308 24
    text "loc:1002:dps_mod"
    style HeaderSmall
}

ProgressBar bar_player {
    rect 16 70 308 22
    skin Hueable
    fraction 0.85
    tint_rgb 0x3A8CE8
}

ScrollingList dmg_list {
    rect 16 100 308 110
    item_renderer "longListItem"
    row id="1" label="Force Lightning" sublabel="4,210 DPS" icon="img://gfx/icons/abl_si_sorc_lightning.dds" enabled=true checked=false
    row id="2" label="Shock" sublabel="1,890 DPS" icon="gfx/icons/abl_si_shock.dds" enabled=true checked=false
}

Button btn_reset {
    rect 220 218 104 28
    label "RESET"
    skin NotchedDefault
    sound "play_gui_interface_buttonclick"
}
"#;

    const MOD_MANAGER_MENU: &str = r#"
id openhero_mod_manager
title "MOD MANAGER"
chrome ModernWindow
size 680 520
anchor centered 0 0
draggable true
modal false
close_on_escape true
cache_static_chrome true

Dropdown profile_select {
    rect 24 52 240 28
    items ["Vanilla", "Enhanced", "Co-op"]
    selected 1
}

SearchBar mod_search {
    rect 280 52 220 28
    query ""
}

Checkbox only_sim_mods {
    rect 516 56 140 22
    label "Sim mods only"
    checked false
}

Divider top_rule {
    rect 20 88 640 4
    style FadeBoth
}

ScrollingList mod_list {
    rect 24 100 632 344
    item_renderer "longListItem"
    row id="sith-tuning" label="Sith Tuning" sublabel="sim" icon="img://gfx/icons/mod_sim.dds" enabled=true checked=true
}

Button btn_apply {
    rect 416 462 112 32
    label "APPLY"
    skin NotchedPrimary
    sound "play_gui_interface_buttonclick"
}

Button btn_close {
    rect 540 462 112 32
    label "CLOSE"
    skin NotchedDefault
    sound "play_gui_interface_buttonclick"
}
"#;

    #[test]
    fn parses_dps_meter_with_loc_and_img_resolution() {
        let spec = parse_menu_text_with_loc(DPS_METER_MENU, |table, id| match (table, id) {
            ("dps_mod", 1001) => Some("dps meter".to_string()),
            ("dps_mod", 1002) => Some("Current Encounter".to_string()),
            _ => None,
        })
        .expect("dps_meter.menu.txt");

        assert_eq!(spec.id, "dps_meter");
        assert_eq!(spec.title, "DPS METER");
        assert_eq!(spec.chrome, WindowChrome::ModernSmallWindow);
        assert_eq!(spec.size, [340.0, 260.0]);
        assert_eq!(spec.anchor, MenuAnchor::top_left(40.0, 120.0));
        assert!(!spec.close_on_escape);
        assert_eq!(spec.children.len(), 4);

        match &spec.children[0] {
            WidgetSpec::Label {
                id, text, style, ..
            } => {
                assert_eq!(id, "header_lbl");
                assert_eq!(text, "Current Encounter");
                assert_eq!(*style, LabelStyle::HeaderSmall);
            }
            other => panic!("expected Label, got {other:?}"),
        }

        match &spec.children[1] {
            WidgetSpec::ProgressBar {
                skin,
                fraction,
                tint_rgb,
                ..
            } => {
                assert_eq!(*skin, BarSkin::Hueable);
                assert!((*fraction - 0.85).abs() < 1e-5);
                assert_eq!(*tint_rgb, Some(0x3A8CE8));
            }
            other => panic!("expected ProgressBar, got {other:?}"),
        }

        match &spec.children[2] {
            WidgetSpec::ScrollingList { rows, .. } => {
                assert_eq!(rows.len(), 2);
                assert_eq!(rows[0].icon, "img://gfx/icons/abl_si_sorc_lightning.dds");
                assert_eq!(rows[1].icon, "img://gfx/icons/abl_si_shock.dds");
            }
            other => panic!("expected ScrollingList, got {other:?}"),
        }
    }

    #[test]
    fn preserves_unresolved_loc_tokens_for_runtime_translator() {
        let spec = parse_menu_text(DPS_METER_MENU).expect("unresolved loc preserved");
        assert_eq!(spec.title, "loc:1001:dps_mod:u");
    }

    #[test]
    fn parses_mod_manager_menu_text() {
        let spec = parse_menu_text(MOD_MANAGER_MENU).expect("mod_manager.menu.txt");
        assert_eq!(spec.id, "openhero_mod_manager");
        assert_eq!(spec.title, "MOD MANAGER");
        assert_eq!(spec.chrome, WindowChrome::ModernWindow);
        assert_eq!(spec.size, [680.0, 520.0]);
        assert_eq!(spec.children.len(), 7);
        assert!(matches!(
            &spec.children[0],
            WidgetSpec::Dropdown { items, selected, .. } if items.len() == 3 && *selected == 1
        ));
        assert!(matches!(
            &spec.children[3],
            WidgetSpec::Divider {
                style: DividerStyle::FadeBoth,
                ..
            }
        ));
    }

    #[test]
    fn parses_all_widget_variants_including_nested_container() {
        let all = r#"
id kitchen_sink
title "All Widgets"
chrome DialogShell(InputDialog)
size 800 600

RadioGroup faction {
    rect 10 40 200 60
    options ["Republic", "Empire"]
    selected 0
}
Slider opacity {
    rect 10 110 200 24
    min 0.0
    max 1.0
    step 0.05
    value 0.75
}
TextInput name_input {
    rect 10 140 200 26
    text ""
    placeholder "Enter name"
    max_chars 32
}
TabBar main_tabs {
    rect 10 180 300 28
    tabs ["Stats", "Gear"]
    active 1
}
GridView stats_grid {
    rect 10 220 360 120
    column key="stat" title="Stat" width=180
    column key="val" title="Value" width=120
    row ["Mastery", "3,450"]
}
IconSlot relic_slot {
    rect 10 350 48 48
    image_url "img://gfx/icons/relic_01.dds"
    quality 5
    count 2
}
Container nested_box {
    rect 400 40 360 200
    visible false
    Label inner_lbl {
        rect 8 8 200 20
        text "Nested"
        style BodySmall
    }
}
"#;
        let spec = parse_menu_text(all).expect("all widget variants");
        assert_eq!(
            spec.chrome,
            WindowChrome::DialogShell(DialogKind::InputDialog)
        );
        assert_eq!(spec.children.len(), 7);
        match &spec.children[6] {
            WidgetSpec::Container {
                visible, children, ..
            } => {
                assert!(!visible);
                assert_eq!(children.len(), 1);
            }
            other => panic!("expected Container, got {other:?}"),
        }
    }

    #[test]
    fn rejects_invalid_inputs_with_line_numbers() {
        let missing_id = parse_menu_text("size 100 100\n").unwrap_err();
        assert_eq!(missing_id.line, 0);

        let bad_rect =
            parse_menu_text("id x\nsize 100 100\nLabel l {\nrect 1 2 3\n}\n").unwrap_err();
        assert_eq!(bad_rect.line, 4);

        let bad_img = normalize_img_url("img://../secret.dds").unwrap_err();
        assert!(bad_img.contains(".."));

        // Non-finite floats must be rejected.
        let inf_size = parse_menu_text("id x\nsize inf 100\n").unwrap_err();
        assert!(inf_size.message.contains("non-finite"), "{inf_size}");
        let nan_rect =
            parse_menu_text("id x\nsize 100 100\nLabel l {\nrect NaN 0 10 10\n}\n").unwrap_err();
        assert!(nan_rect.message.contains("non-finite"), "{nan_rect}");

        // Quoted row labels containing '=' must parse as bare labels.
        let eq_row = parse_menu_text(
            "id x\nsize 200 200\nScrollingList l {\nrect 0 0 180 100\nrow \"DPS = 4000\"\n}\n",
        )
        .expect("quoted row with '=' should parse as bare label");
        match &eq_row.children[0] {
            WidgetSpec::ScrollingList { rows, .. } => {
                assert_eq!(rows[0].label, "DPS = 4000");
            }
            other => panic!("expected ScrollingList, got {other:?}"),
        }

        // spec.validate() runs at the end of parse_menu_text_with_loc (e.g. duplicate IDs).
        let dup = parse_menu_text(
            "id x\nsize 200 200\nLabel a {\nrect 0 0 50 20\n}\nLabel a {\nrect 0 30 50 20\n}\n",
        )
        .unwrap_err();
        assert!(dup.message.contains("duplicate"), "{dup}");

        // Quoted hex color and `:u`/`:l` word-boundary behavior.
        let quoted_hex = parse_menu_text_with_loc(
            "id x\ntitle \"loc:1:t:units\"\nsize 200 200\nProgressBar p {\nrect 0 0 100 10\ntint_rgb \"0x3A8CE8\"\n}\n",
            |table, id| match (table, id) {
                ("t", 1) => Some("Dmg".to_string()),
                _ => None,
            },
        )
        .expect("quoted hex and :units boundary");
        assert_eq!(quoted_hex.title, "Dmg:units");
        assert!(matches!(
            &quoted_hex.children[0],
            WidgetSpec::ProgressBar {
                tint_rgb: Some(0x3A8CE8),
                ..
            }
        ));

        // New Wardrobe widgets & properties.
        let wardrobe_widgets = parse_menu_text(
            r#"
id w
size 400 300
Viewport vp {
    rect 0 0 200 200
    image_url "img://rtt_csheet_pc"
}
ColorSwatch sw {
    rect 210 0 24 24
    rgb 0xFF00AA
    selected true
    clickable true
}
ColorGrid cg {
    rect 210 30 160 60
    cols 4
    rows 2
    colors ["0x111111", "0x222222"]
    selected 0
}
IconSlot ic {
    rect 210 100 36 36
    image_url "img://gfx/icons/a.dds"
    clickable true
    label "Helm"
    selected true
    alpha 30
}
Container box {
    rect 0 210 200 80
    wheel_events true
}
"#,
        )
        .expect("wardrobe widgets");
        assert_eq!(wardrobe_widgets.children.len(), 5);
    }
}
