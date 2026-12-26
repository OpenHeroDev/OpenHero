//! The pieces the Bevy windows inside SWTOR's frames are drawn with: text,
//! lines and tooltips, placed in design units.

use bevy::prelude::*;

use super::ui_theme;

pub(super) type Parent<'a> = ChildSpawnerCommands<'a>;

/// Where a text sits against the point it is given.
#[derive(Clone, Copy, PartialEq)]
pub(super) enum Side3 {
    Left,
    Middle,
    Right,
}
pub(super) use Side3::{Left, Middle, Right};

/// A tooltip: its title and the lines under it.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Tip {
    pub title: String,
    pub colour: Color,
    pub lines: Vec<(String, Color)>,
}

impl Tip {
    pub(super) fn plain(title: impl Into<String>, text: impl Into<String>) -> Self {
        let text = text.into();
        Tip {
            title: title.into(),
            colour: ui_theme::TEXT_PRIMARY,
            lines: if text.is_empty() {
                Vec::new()
            } else {
                vec![(text, ui_theme::TEXT_COUNT)]
            },
        }
    }
}

/// Puts a tooltip beside the mouse, on the side with more room.
pub(super) fn place_tip(node: &mut Node, mouse: Vec2, screen: Vec2) {
    const GAP: f32 = 16.0;
    let (left, right) = if mouse.x < screen.x * 0.5 {
        (Val::Px(mouse.x + GAP), Val::Auto)
    } else {
        (Val::Auto, Val::Px(screen.x - mouse.x + GAP))
    };
    let (top, bottom) = if mouse.y < screen.y * 0.5 {
        (Val::Px(mouse.y + GAP), Val::Auto)
    } else {
        (Val::Auto, Val::Px(screen.y - mouse.y + GAP))
    };
    (node.left, node.right, node.top, node.bottom) = (left, right, top, bottom);
}

/// How a window's design units become pixels, its fonts, and widget shader handles.
#[derive(Clone, Default)]
pub(super) struct Paint {
    pub scale: f32,
    /// The design point at the window's left top corner, and what stands over
    /// the body.
    pub left: f32,
    pub top: f32,
    pub font: Option<Handle<Font>>,
    pub bold: Option<Handle<Font>>,
    pub widgets: Option<ui_theme::SwtorWidgetHandles>,
}

impl Paint {
    pub(super) fn px(&self, n: f32) -> Val {
        Val::Px(n * self.scale)
    }

    /// A node at a place of the body.
    pub(super) fn place(&self, x: f32, y: f32, w: f32, h: f32) -> Node {
        Node {
            position_type: PositionType::Absolute,
            left: self.px(x - self.left),
            top: self.px(y + self.top),
            width: self.px(w),
            height: self.px(h),
            ..default()
        }
    }

    /// Text with its middle at height `y`, no wider than `width`.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn write(
        &self,
        to: &mut Parent,
        (x, y, width): (f32, f32, f32),
        side: Side3,
        text: impl Into<String>,
        size: f32,
        tone: Color,
        bold: bool,
    ) {
        let (x, justify) = match side {
            Left => (x, JustifyContent::FlexStart),
            Middle => (x - width * 0.5, JustifyContent::Center),
            Right => (x - width, JustifyContent::FlexEnd),
        };
        to.spawn(Node {
            justify_content: justify,
            align_items: AlignItems::Center,
            overflow: Overflow::clip_x(),
            ..self.place(x, y - 24.0, width, 48.0)
        })
        .with_children(|b| {
            let font = if bold { &self.bold } else { &self.font };
            let px = ui_theme::font_size_clamped(size) * self.scale;
            b.spawn((
                Text::new(text),
                ui_theme::text_font(font.as_ref().or(self.font.as_ref()), px),
                TextColor(tone),
                ui_theme::text_shadow(),
                TextLayout::no_wrap(),
            ));
        });
    }

    pub(super) fn text(
        &self,
        to: &mut Parent,
        x: f32,
        y: f32,
        text: impl Into<String>,
        size: f32,
        tone: Color,
    ) {
        self.write(to, (x, y, 420.0), Left, text, size, tone, false);
    }

    /// A thin line that fades at both ends, with a ring in its middle.
    pub(super) fn rule(&self, to: &mut Parent, x: f32, y: f32, width: f32) {
        self.line(to, x - width * 0.5, y, width);
        to.spawn((
            Node {
                border: UiRect::all(Val::Px(1.0)),
                border_radius: BorderRadius::MAX,
                ..self.place(x - 5.0, y - 5.0, 10.0, 10.0)
            },
            BackgroundColor(ui_theme::PANEL_BG),
            BorderColor::all(ui_theme::TEXT_MUTED),
        ));
    }

    pub(super) fn line(&self, to: &mut Parent, x: f32, y: f32, width: f32) {
        let clear = ui_theme::TEXT_MUTED.with_alpha(0.0);
        to.spawn((
            Node {
                height: Val::Px(1.0),
                ..self.place(x, y, width, 1.0)
            },
            BackgroundGradient::from(LinearGradient::to_right(vec![
                ColorStop::percent(clear, 0.0),
                ColorStop::percent(ui_theme::TEXT_MUTED.with_alpha(0.7), 50.0),
                ColorStop::percent(clear, 100.0),
            ])),
        ));
    }

    pub(super) fn spawn_tip(
        &self,
        commands: &mut Commands,
        mark: impl Bundle,
        tip: &Tip,
        mouse: Vec2,
        screen: Vec2,
    ) -> Entity {
        let mut node = Node {
            position_type: PositionType::Absolute,
            max_width: self.px(330.0),
            flex_direction: FlexDirection::Column,
            row_gap: self.px(4.0),
            padding: UiRect::all(self.px(10.0)),
            border: UiRect::all(Val::Px(1.0)),
            border_radius: ui_theme::radius(ui_theme::RADIUS_MD),
            ..default()
        };
        place_tip(&mut node, mouse, screen);
        commands
            .spawn((
                mark,
                node,
                BackgroundColor(ui_theme::INPUT_BG.with_alpha(0.96)),
                BorderColor::all(ui_theme::BORDER_ACCENT),
                ui_theme::cyan_glow(),
                GlobalZIndex(31),
            ))
            .with_children(|t| {
                t.spawn((
                    Text::new(tip.title.as_str()),
                    ui_theme::text_font(
                        self.font.as_ref(),
                        ui_theme::font_size_clamped(16.0) * self.scale,
                    ),
                    TextColor(tip.colour),
                    ui_theme::text_shadow(),
                ));
                for (line, tone) in &tip.lines {
                    t.spawn((
                        Text::new(line.as_str()),
                        ui_theme::text_font(
                            self.font.as_ref(),
                            ui_theme::font_size_clamped(14.0) * self.scale,
                        ),
                        TextColor(*tone),
                        ui_theme::text_shadow(),
                    ));
                }
            })
            .id()
    }
}
