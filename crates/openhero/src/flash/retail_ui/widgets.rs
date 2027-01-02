//! Whole controls in SWTOR's look.
//!
//! Each function spawns one control and returns it, so that the caller can add
//! its own markers and its `MenuTarget`. The caller's [`Node`] decides the
//! place and the size. Nodes inside a control carry a [`RetailPiece`], so a
//! window that changes its nodes in place can find them.
//!
//! The control's state is its [`RetailControl`]. Without a `pointer` in it the
//! control gets a `Button`, and with it Bevy's `Interaction`.

use bevy::prelude::*;
use bevy::text::LetterSpacing;

use super::super::kit::Paint;
use super::super::ui_theme::{self, ButtonKind};
use super::dress::{
    RetailControl, RetailFollows, RetailGlow, RetailLabel, RetailPart, RetailPiece, RetailScroll,
    RetailSlider,
};
use super::parts::{
    GLOW_TAB_SELECTED, HEADING, Look, Part, Quality, SIZE_BODY, SIZE_HEADING, SIZE_SMALL,
    SIZE_TITLE, TEXT, VALUE, label_colour,
};

type Parent<'a> = ChildSpawnerCommands<'a>;

/// The scale and the fonts of a window.
#[derive(Debug, Clone, Default)]
pub(crate) struct Style {
    /// Logical pixels for each design pixel.
    pub(crate) scale: f32,
    pub(crate) font: Option<Handle<Font>>,
    pub(crate) bold: Option<Handle<Font>>,
}

impl From<&Paint> for Style {
    fn from(paint: &Paint) -> Self {
        Self::new(paint.scale, paint.font.clone(), paint.bold.clone())
    }
}

impl Style {
    pub(crate) fn new(scale: f32, font: Option<Handle<Font>>, bold: Option<Handle<Font>>) -> Self {
        Self { scale, font, bold }
    }

    /// Design pixels as a length.
    pub(crate) fn px(&self, pixels: f32) -> Val {
        Val::Px(pixels * self.scale)
    }

    /// A part at this style's scale.
    pub(crate) fn part(&self, part: Part) -> RetailPart {
        RetailPart::new(part, self.scale)
    }

    fn text(&self, text: &str, size: f32, colour: Color, bold: bool) -> impl Bundle + use<> {
        let font = if bold { &self.bold } else { &self.font };
        (
            Text::new(text),
            ui_theme::text_font(font.as_ref().or(self.font.as_ref()), size * self.scale),
            TextColor(colour),
            TextLayout::no_wrap(),
        )
    }

    /// A node of a part's natural size.
    fn natural(&self, part: Part) -> Node {
        let size = part.natural_size() * self.scale;
        Node {
            width: Val::Px(size.x),
            height: Val::Px(size.y),
            flex_shrink: 0.0,
            ..default()
        }
    }
}

/// Put what is inside a node in its middle, unless the caller chose otherwise.
fn centred(mut node: Node) -> Node {
    if node.justify_content == JustifyContent::Default {
        node.justify_content = JustifyContent::Center;
    }
    across(node)
}

/// The same from top to bottom only.
fn across(mut node: Node) -> Node {
    if node.align_items == AlignItems::Default {
        node.align_items = AlignItems::Center;
    }
    node
}

fn room_at_the_sides(mut node: Node, left: Val, right: Val) -> Node {
    if node.padding == UiRect::default() {
        node.padding.left = left;
        node.padding.right = right;
    }
    node
}

/// Spawn a node with a part and a state.
fn control<'a>(
    to: &'a mut Parent,
    style: &Style,
    node: Node,
    part: Part,
    fallback: Color,
    control: RetailControl,
) -> EntityCommands<'a> {
    let watches = control.pointer.is_none();
    let mut made = to.spawn((node, style.part(part), BackgroundColor(fallback), control));
    if watches {
        made.insert(Button);
    }
    made
}

/// The plain background of a button while it has no art.
fn button_fallback(part: Part, disabled: bool) -> Color {
    let kind = match part {
        Part::ButtonRed => ButtonKind::Danger,
        Part::ButtonGold => ButtonKind::Gold,
        Part::ButtonNotched | Part::ButtonNotchedBig | Part::ButtonGreen => ButtonKind::Primary,
        _ => ButtonKind::Secondary,
    };
    ui_theme::button_colors(kind, !disabled).0
}

/// A button with a text. `part` is one of the `Button` parts. The text becomes
/// upper case, as on SWTOR's buttons.
pub(crate) fn button<'a>(
    to: &'a mut Parent,
    style: &Style,
    node: Node,
    part: Part,
    text: &str,
    state: RetailControl,
) -> EntityCommands<'a> {
    let colour = label_colour(Some(part), state.face(None), false);
    let fallback = button_fallback(part, state.disabled);
    let label = style.text(&text.to_uppercase(), SIZE_BODY, colour, false);
    let spacing = LetterSpacing::Px(0.8 * style.scale);
    let mut made = control(to, style, centred(node), part, fallback, state);
    made.with_child((label, spacing, RetailLabel, RetailPiece::Text));
    made
}

/// A square button with a glyph from [`super::GLYPHS`].
pub(crate) fn icon_button<'a>(
    to: &'a mut Parent,
    style: &Style,
    node: Node,
    glyph: &'static str,
    state: RetailControl,
) -> EntityCommands<'a> {
    let part = Part::ButtonIcon;
    let fallback = button_fallback(part, state.disabled);
    let picture = (
        style.natural(Part::Glyph(glyph)),
        style.part(Part::Glyph(glyph)),
    );
    let mut made = control(to, style, centred(node), part, fallback, state);
    made.with_child(picture);
    made
}

/// The close button of a window. `part` is [`Part::FrameClose`] or
/// [`Part::FrameCloseOld`].
pub(crate) fn close_button<'a>(
    to: &'a mut Parent,
    style: &Style,
    node: Node,
    part: Part,
    state: RetailControl,
) -> EntityCommands<'a> {
    control(to, style, node, part, ui_theme::PILL_BG, state)
}

/// A tab. `part` is one of the `Tab` parts.
pub(crate) fn tab<'a>(
    to: &'a mut Parent,
    style: &Style,
    node: Node,
    part: Part,
    text: &str,
    state: RetailControl,
) -> EntityCommands<'a> {
    let colour = label_colour(Some(part), state.face(None), false);
    let fallback = ui_theme::pill_colors(state.selected).0;
    let glows = part != Part::TabSub;
    let bold = part == Part::TabBottom || (glows && state.selected);
    let light = (part == Part::TabBottom).then(|| {
        (
            Node {
                position_type: PositionType::Absolute,
                left: Val::Px(0.0),
                top: Val::Px(0.0),
                right: Val::Px(0.0),
                bottom: Val::Px(0.0),
                ..default()
            },
            style.part(Part::TabBottomLight),
            RetailControl {
                pointer: Some(state.face(None).pointer),
                sound: Default::default(),
                ..state.clone()
            },
            RetailFollows,
        )
    });
    let mut made = control(to, style, centred(node), part, fallback, state);
    made.with_children(|tab| {
        if let Some(light) = light {
            tab.spawn(light);
        }
        // The glow lies behind the text, so both share a node.
        tab.spawn(Node::default()).with_children(|stack| {
            if glows {
                glow(stack, style, text, bold);
            }
            stack.spawn((
                style.text(text, SIZE_BODY, colour, bold),
                RetailLabel,
                RetailPiece::Text,
            ));
        });
    });
    made
}

/// The glow around the letters of a selected tab. SWTOR blurs the text by 1.5
/// pixels and makes that six times as strong, which gives an even rim. Copies of
/// the text around its place look much the same. They are a little clear, so that
/// the rim stays soft.
fn glow(to: &mut Parent, style: &Style, text: &str, bold: bool) {
    const REACH: f32 = 1.2;
    to.spawn((
        Node {
            position_type: PositionType::Absolute,
            ..default()
        },
        RetailGlow,
        Visibility::Hidden,
    ))
    .with_children(|rim| {
        for step in 0..8 {
            let at = Vec2::from_angle(step as f32 * std::f32::consts::FRAC_PI_4) * REACH;
            rim.spawn((
                style.text(text, SIZE_BODY, GLOW_TAB_SELECTED.with_alpha(0.55), bold),
                Node {
                    position_type: PositionType::Absolute,
                    left: style.px(at.x),
                    top: style.px(at.y),
                    ..default()
                },
            ));
        }
    });
}

/// The mark of a [`Part::Checkbox`], for the node of the box. It shows while the
/// box is selected and has its art. It is a plain square in the place and the
/// colours of SWTOR's.
pub(crate) fn check_mark(to: &mut Parent, style: &Style, disabled: bool) {
    /// The mark's left and upper edge in the box, its width and its height.
    const PLACE: [f32; 4] = [6.25, 5.5, 11.5, 11.0];
    let light = if disabled { 0.35 } else { 1.0 };
    let tone = |red: u8, green: u8, blue: u8| Color::srgb_u8(red, green, blue).with_alpha(light);
    to.spawn((
        Node {
            position_type: PositionType::Absolute,
            left: style.px(PLACE[0]),
            top: style.px(PLACE[1]),
            width: style.px(PLACE[2]),
            height: style.px(PLACE[3]),
            border_radius: BorderRadius::all(style.px(1.5)),
            ..default()
        },
        BackgroundGradient::from(LinearGradient::to_bottom(vec![
            ColorStop::percent(tone(0xF2, 0xE4, 0xD0), 0.0),
            ColorStop::percent(tone(0xD6, 0xAF, 0x62), 50.0),
            ColorStop::percent(tone(0xBA, 0x82, 0x0C), 100.0),
        ])),
        RetailGlow,
        Visibility::Hidden,
    ));
}

/// A box with a text beside it. The whole row takes the pointer.
fn choice<'a>(
    to: &'a mut Parent,
    style: &Style,
    node: Node,
    part: Part,
    text: &str,
    state: RetailControl,
) -> EntityCommands<'a> {
    let face = state.face(None);
    let fallback = if state.selected {
        ui_theme::BORDER_GOLD
    } else {
        ui_theme::INPUT_BG
    };
    let watches = state.pointer.is_none();
    let follower = RetailControl {
        pointer: Some(face.pointer),
        ..state.clone()
    };
    let mut node = across(node);
    if node.column_gap == Val::ZERO {
        node.column_gap = style.px(5.0);
    }
    let mut made = to.spawn((node, state));
    if watches {
        made.insert(Button);
    }
    made.with_children(|row| {
        let mut made = row.spawn((
            style.natural(part),
            style.part(part),
            BackgroundColor(fallback),
            RetailControl {
                sound: Default::default(),
                ..follower
            },
            RetailFollows,
            RetailPiece::Box,
        ));
        if part == Part::Checkbox {
            made.with_children(|square| check_mark(square, style, face.disabled));
        }
        if !text.is_empty() {
            row.spawn((
                style.text(text, SIZE_BODY, label_colour(None, face, false), false),
                RetailLabel,
                RetailPiece::Text,
            ));
        }
    });
    made
}

/// A checkbox with its text. It is checked while the state is `selected`.
pub(crate) fn checkbox<'a>(
    to: &'a mut Parent,
    style: &Style,
    node: Node,
    text: &str,
    state: RetailControl,
) -> EntityCommands<'a> {
    choice(to, style, node, Part::Checkbox, text, state)
}

/// A radio button with its text. It is chosen while the state is `selected`.
pub(crate) fn radio<'a>(
    to: &'a mut Parent,
    style: &Style,
    node: Node,
    text: &str,
    state: RetailControl,
) -> EntityCommands<'a> {
    choice(to, style, node, Part::Radio, text, state)
}

/// A slider with an arrow at each end. `value` is from 0 to 1. The arrows are
/// buttons of their own, and the track has an `Interaction` for dragging. Look
/// for their [`RetailPiece`]. Change the [`RetailSlider`] to move the knob.
pub(crate) fn slider<'a>(
    to: &'a mut Parent,
    style: &Style,
    node: Node,
    value: f32,
    state: RetailControl,
) -> EntityCommands<'a> {
    let piece_state = RetailControl {
        disabled: state.disabled,
        ..default()
    };
    let arrow = |part: Part, piece: RetailPiece| {
        (
            style.natural(part),
            style.part(part),
            BackgroundColor(ui_theme::PILL_BG),
            piece_state.clone(),
            Button,
            piece,
        )
    };
    let knob_size = Part::SliderKnob.natural_size() * style.scale;
    let mut made = to.spawn((across(node), RetailSlider(value)));
    made.with_children(|row| {
        row.spawn(arrow(Part::SliderLeft, RetailPiece::Left));
        row.spawn((
            Node {
                flex_grow: 1.0,
                height: style.px(Part::SliderTrack.natural_size().y),
                margin: UiRect::horizontal(style.px(2.0)),
                // The knob's middle moves between the ends of the track.
                padding: UiRect::horizontal(style.px(7.0)),
                align_items: AlignItems::Center,
                ..default()
            },
            style.part(Part::SliderTrack),
            BackgroundColor(ui_theme::INPUT_BG),
            state.clone(),
            Interaction::None,
            RetailPiece::Track,
        ))
        .with_children(|track| {
            track
                .spawn(Node {
                    flex_grow: 1.0,
                    height: Val::Px(knob_size.y),
                    ..default()
                })
                .with_child((
                    Node {
                        position_type: PositionType::Absolute,
                        left: Val::Percent(value.clamp(0.0, 1.0) * 100.0),
                        margin: UiRect::left(Val::Px(-knob_size.x * 0.5)),
                        width: Val::Px(knob_size.x),
                        height: Val::Px(knob_size.y),
                        ..default()
                    },
                    style.part(Part::SliderKnob),
                    BackgroundColor(VALUE),
                    piece_state.clone(),
                    Interaction::None,
                    RetailPiece::Knob,
                ));
        });
        row.spawn(arrow(Part::SliderRight, RetailPiece::Right));
    });
    made
}

/// The closed box of a dropdown with the chosen text. The arrow is part of the
/// art.
pub(crate) fn dropdown<'a>(
    to: &'a mut Parent,
    style: &Style,
    node: Node,
    text: &str,
    state: RetailControl,
) -> EntityCommands<'a> {
    let part = Part::Dropdown;
    let colour = label_colour(Some(part), state.face(None), false);
    let label = style.text(text, SIZE_BODY, colour, false);
    let node = room_at_the_sides(across(node), style.px(10.0), style.px(28.0));
    let mut made = control(to, style, node, part, ui_theme::INPUT_BG, state);
    made.with_child((label, RetailLabel, RetailPiece::Text));
    made
}

/// The open list of a dropdown. Spawn a [`dropdown_row`] for each choice in it.
pub(crate) fn dropdown_list<'a>(
    to: &'a mut Parent,
    style: &Style,
    node: Node,
) -> EntityCommands<'a> {
    to.spawn((
        node,
        style.part(Part::DropdownList),
        BackgroundColor(ui_theme::INPUT_BG),
    ))
}

pub(crate) fn dropdown_row<'a>(
    to: &'a mut Parent,
    style: &Style,
    node: Node,
    text: &str,
    state: RetailControl,
) -> EntityCommands<'a> {
    row(
        to,
        style,
        node,
        Part::DropdownRow,
        12.0,
        SIZE_BODY,
        text,
        state,
    )
}

/// A box for text. It is focused while the state is `selected`. An empty box
/// shows `hint` in a weaker colour.
pub(crate) fn text_input<'a>(
    to: &'a mut Parent,
    style: &Style,
    node: Node,
    text: &str,
    hint: &str,
    state: RetailControl,
) -> EntityCommands<'a> {
    let (shown, colour) = if text.is_empty() {
        (hint, ui_theme::TEXT_MUTED)
    } else {
        (text, TEXT)
    };
    let label = style.text(shown, SIZE_BODY, colour, false);
    let fallback = ui_theme::input_colors(state.selected).0;
    let node = room_at_the_sides(across(node), style.px(10.0), style.px(10.0));
    let mut made = control(to, style, node, Part::TextInput, fallback, state);
    made.with_child((label, RetailPiece::Text));
    made
}

#[allow(clippy::too_many_arguments)]
fn row<'a>(
    to: &'a mut Parent,
    style: &Style,
    node: Node,
    part: Part,
    left: f32,
    size: f32,
    text: &str,
    state: RetailControl,
) -> EntityCommands<'a> {
    let colour = label_colour(Some(part), state.face(None), false);
    let fallback = if state.selected {
        ui_theme::ROW_SELECTED_BG
    } else {
        ui_theme::ROW_BG
    };
    let label = (!text.is_empty()).then(|| style.text(text, size, colour, false));
    let node = room_at_the_sides(across(node), style.px(left), style.px(8.0));
    let mut made = control(to, style, node, part, fallback, state);
    if let Some(label) = label {
        made.with_child((label, RetailLabel, RetailPiece::Text));
    }
    made
}

/// A row of a list. `part` is [`Part::ListRow`], [`Part::ListRowWide`] or
/// [`Part::SaveRow`]. Leave the text empty to fill the row yourself.
pub(crate) fn list_row<'a>(
    to: &'a mut Parent,
    style: &Style,
    node: Node,
    part: Part,
    text: &str,
    state: RetailControl,
) -> EntityCommands<'a> {
    let (left, size) = match part {
        Part::ListRow => (23.5, SIZE_HEADING),
        _ => (12.0, SIZE_BODY),
    };
    row(to, style, node, part, left, size, text, state)
}

/// An upright scroll bar. `thin` is the one of the newer windows. Change the
/// [`RetailScroll`] to move the thumb.
pub(crate) fn scroll_bar<'a>(
    to: &'a mut Parent,
    style: &Style,
    node: Node,
    thin: bool,
    scroll: RetailScroll,
) -> EntityCommands<'a> {
    let (track, thumb) = if thin {
        (Part::ScrollTrackThin, Part::ScrollThumbThin)
    } else {
        (Part::ScrollTrack, Part::ScrollThumb)
    };
    let (top, height) = scroll.thumb();
    let mut made = to.spawn((
        node,
        style.part(track),
        BackgroundColor(ui_theme::INPUT_BG),
        Interaction::None,
        scroll,
    ));
    made.with_child((
        Node {
            position_type: PositionType::Absolute,
            left: style.px(2.0),
            right: style.px(2.0),
            top: Val::Percent(top),
            height: Val::Percent(height),
            ..default()
        },
        style.part(thumb),
        BackgroundColor(ui_theme::BORDER_ACCENT),
        RetailControl::default(),
        // Not a button, which would make a sound under the mouse.
        Interaction::None,
        RetailPiece::Knob,
    ));
    made
}

/// A panel, such as [`Part::ContentFrame`] or [`Part::SubWindow`].
pub(crate) fn panel<'a>(
    to: &'a mut Parent,
    style: &Style,
    node: Node,
    part: Part,
    look: Look,
) -> EntityCommands<'a> {
    to.spawn((
        node,
        style.part(part).with_look(look),
        BackgroundColor(ui_theme::PANEL_BG),
    ))
}

/// A bar with the heading of a section or a column.
pub(crate) fn header<'a>(
    to: &'a mut Parent,
    style: &Style,
    node: Node,
    text: &str,
) -> EntityCommands<'a> {
    let label = style.text(text, SIZE_BODY, TEXT, false);
    let node = room_at_the_sides(across(node), style.px(10.0), style.px(10.0));
    let mut made = to.spawn((
        node,
        style.part(Part::HeaderBar),
        BackgroundColor(ui_theme::PILL_BG),
    ));
    made.with_child((label, RetailPiece::Text));
    made
}

/// A thin line. `part` is [`Part::Divider`], [`Part::DividerFade`],
/// [`Part::DividerVertical`] or [`Part::TooltipRule`]. The node is the line
/// itself, about one design pixel thick.
pub(crate) fn divider<'a>(
    to: &'a mut Parent,
    style: &Style,
    node: Node,
    part: Part,
) -> EntityCommands<'a> {
    to.spawn((
        node,
        style.part(part),
        BackgroundColor(ui_theme::BORDER_SUBTLE),
    ))
}

/// What a slot shows around its icon.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) struct Slot {
    /// A slot of a quickbar.
    pub(crate) quick: bool,
    /// It holds something.
    pub(crate) filled: bool,
    /// The rim for the quality of the item.
    pub(crate) quality: Option<Quality>,
}

/// An item or ability slot. Spawn the icon as a child of it. The sheen, the rim
/// and the glow of a selected slot lie over the icon.
pub(crate) fn slot<'a>(
    to: &'a mut Parent,
    style: &Style,
    node: Node,
    slot: Slot,
    state: RetailControl,
) -> EntityCommands<'a> {
    let part = if slot.quick {
        Part::SlotQuick
    } else {
        Part::SlotEmpty
    };
    let look = if slot.filled {
        Look::Filled
    } else {
        Look::Normal
    };
    // The art of a slot is not cut into cells, so its glow follows the real
    // size of the slot.
    let scale = match node.width {
        Val::Px(width) => width / part.natural_size().x,
        _ => style.scale,
    };
    let follower = RetailControl {
        pointer: Some(state.face(None).pointer),
        sound: Default::default(),
        ..state.clone()
    };
    let over = move |part: Part, look: Look, layer: i32| {
        (
            Node {
                position_type: PositionType::Absolute,
                left: Val::Px(0.0),
                right: Val::Px(0.0),
                top: Val::Px(0.0),
                bottom: Val::Px(0.0),
                ..default()
            },
            RetailPart::new(part, scale).with_look(look),
            ZIndex(layer),
            follower.clone(),
            RetailFollows,
        )
    };
    let mut made = control(to, style, centred(node), part, ui_theme::INPUT_BG, state);
    made.insert(RetailPart::new(part, scale).with_look(look));
    made.with_children(|inside| {
        if let Some(quality) = slot.quality {
            inside.spawn(over(Part::SlotRing, Look::Rarity(quality), 1));
        }
        inside.spawn(over(Part::SlotHover, Look::Normal, 2));
        inside.spawn(over(Part::SlotSelected, Look::Normal, 3));
    });
    made
}

/// The box of a tooltip. Spawn its lines as children.
pub(crate) fn tooltip<'a>(to: &'a mut Parent, style: &Style, node: Node) -> EntityCommands<'a> {
    to.spawn((
        node,
        style.part(Part::Tooltip),
        BackgroundColor(ui_theme::INPUT_BG),
    ))
}

/// A progress bar. `value` is from 0 to 1. The full part is the child with
/// [`RetailPiece::Fill`]. Change its width in percent to move it, and its
/// `display` when the bar becomes empty or stops being empty.
pub(crate) fn progress_bar<'a>(
    to: &'a mut Parent,
    style: &Style,
    mut node: Node,
    value: f32,
) -> EntityCommands<'a> {
    if node.padding == UiRect::default() {
        node.padding = UiRect::all(style.px(1.0));
    }
    let mut made = to.spawn((
        node,
        style.part(Part::BarTrough),
        BackgroundColor(ui_theme::INPUT_BG),
    ));
    made.with_child((
        Node {
            width: Val::Percent(value.clamp(0.0, 1.0) * 100.0),
            height: Val::Percent(100.0),
            // An empty bar would still show the ends of its art.
            display: if value > 0.0 {
                Display::Flex
            } else {
                Display::None
            },
            ..default()
        },
        style.part(Part::BarFill),
        BackgroundColor(ui_theme::BORDER_ACCENT),
        RetailPiece::Fill,
    ));
    made
}

/// A text in the size of SWTOR's body text.
pub(crate) fn label<'a>(
    to: &'a mut Parent,
    style: &Style,
    node: Node,
    text: &str,
    colour: Color,
) -> EntityCommands<'a> {
    to.spawn((node, style.text(text, SIZE_BODY, colour, false)))
}

/// A small text, as in tooltips.
pub(crate) fn small_label<'a>(
    to: &'a mut Parent,
    style: &Style,
    node: Node,
    text: &str,
    colour: Color,
) -> EntityCommands<'a> {
    to.spawn((node, style.text(text, SIZE_SMALL, colour, false)))
}

/// A heading in the amber of the Preferences window.
pub(crate) fn heading<'a>(
    to: &'a mut Parent,
    style: &Style,
    node: Node,
    text: &str,
) -> EntityCommands<'a> {
    to.spawn((node, style.text(text, SIZE_HEADING, HEADING, false)))
}

/// The title of a window. It is black on the bright title bar of a frame.
pub(crate) fn title<'a>(
    to: &'a mut Parent,
    style: &Style,
    node: Node,
    text: &str,
) -> EntityCommands<'a> {
    to.spawn((node, style.text(text, SIZE_TITLE, Color::BLACK, true)))
}
